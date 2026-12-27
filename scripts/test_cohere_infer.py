from contextlib import nullcontext
import hashlib
import io
import tempfile
import unittest
import wave
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import MagicMock, Mock, call, patch

from cohere_asr import download
from cohere_infer import (
    RATE, model_language, select_cuda, subtitle_cues, timestamp, transcribe, transcribe_on_device,
)


def aligned(text, *words, unaligned_words=()):
    return {
        "text": text,
        "chunks": [{"text": word, "timestamp": (start, end)} for word, start, end in words],
        "unaligned_words": unaligned_words,
    }


class CohereInferenceTests(unittest.TestCase):
    def test_resume_verify_and_reuse(self):
        data = b"synthetic"
        digest = hashlib.sha256(data).hexdigest()
        with tempfile.TemporaryDirectory() as directory, patch("cohere_asr.urlopen") as fetch:
            path = Path(directory) / "model"
            part = path.with_name("model.part")
            part.write_bytes(data[:3])
            response = fetch.return_value = io.BytesIO(data[3:])
            response.status = 206
            response.headers = {"Content-Range": "bytes 3-8/9"}
            args = ("https://example.test/test", path, len(data), digest)
            download(*args)
            self.assertEqual(fetch.call_args.args[0].get_header("Range"), "bytes=3-")
            self.assertEqual(path.read_bytes(), data)
            download(*args)
            fetch.assert_called_once()
            path.unlink()
            response = fetch.return_value = io.BytesIO(b"corrupted")
            response.status = 200
            with self.assertRaises(ValueError):
                download(*args)
            self.assertFalse(path.exists() or part.exists())

    def test_language_uses_selected_track_or_auto_detection(self):
        self.assertEqual(model_language("JPN"), "ja")
        self.assertEqual(model_language("zh-Hant"), "zh")
        self.assertEqual(model_language("eng"), "en")
        self.assertIsNone(model_language("und"))
        self.assertIsNone(model_language("ru"))
        self.assertIsNone(model_language(None))

    def test_timed_sentences_keep_punctuation_and_movie_offset(self):
        alignment = aligned(
            "Hello, world! 字幕。",
            ("Hello,", 0.2, 0.4), ("world", 0.4, 0.8), ("字", 1.2, 1.4), ("幕", 1.4, 1.8),
        )
        self.assertEqual(
            [(timestamp(start), timestamp(end), text) for start, end, text in subtitle_cues(alignment, 30, 2)],
            [
                ("00:00:30,200", "00:00:30,800", "Hello, world!"),
                ("00:00:31,200", "00:00:31,800", "字幕。"),
            ],
        )
        self.assertEqual(timestamp(3661.234), "01:01:01,234")

    def test_untimed_words_preserve_transcript_and_empty_results_are_ignored(self):
        partial = aligned("First second.", ("First", 0.2, 0.8), unaligned_words=("second.",))
        self.assertEqual(list(subtitle_cues(partial, 5, 2)), [(5, 7, "First second.")])
        self.assertEqual(list(subtitle_cues(aligned(" "), 5, 2)), [])

    def test_bad_wav_fails_before_loading_model(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            wav = root / "audio.wav"
            with wave.open(str(wav), "wb") as stream:
                stream.setparams((2, 2, RATE, 0, "NONE", "not compressed"))
                stream.writeframes(b"\0" * 8)
            modules = {
                "numpy": SimpleNamespace(),
                "torch": SimpleNamespace(cuda=SimpleNamespace(is_available=lambda: False), float32=None),
                "transformers": SimpleNamespace(AutoModelForSpeechSeq2Seq=None, AutoProcessor=None),
            }
            with patch.dict("sys.modules", modules), self.assertRaisesRegex(ValueError, "16 kHz"):
                transcribe(root, wav, root / "sub.srt")

    def test_cuda_selection_and_cpu_retry(self):
        for scenario, devices, events in [
            ("no GPU", ["cpu"], ["cpu"]),
            ("GPU works", ["cuda"], ["cuda"]),
            ("probe fails", ["cpu"], ["cpu-fallback"]),
            ("GPU fails mid-audio", ["cuda", "cpu"], ["cuda", "cpu-fallback"]),
        ]:
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                wav, srt = root / "audio.wav", root / "sub.srt"
                audio_data = b"\x01\x00\x02\x00"
                with wave.open(str(wav), "wb") as stream:
                    stream.setparams((1, 2, RATE, 0, "NONE", "not compressed"))
                    stream.writeframes(audio_data)
                cuda = Mock()
                cuda.is_available.return_value = scenario != "no GPU"
                cuda.device_count.return_value = 1
                if scenario == "probe fails":
                    cuda.is_available.side_effect = RuntimeError("CUDA driver unavailable")
                    cuda.empty_cache.side_effect = RuntimeError("CUDA driver unavailable")
                actual_devices = []
                actual_events = []

                def infer(_model_dir, audio, output, language, device, progress):
                    actual_devices.append(device)
                    self.assertEqual(language, "en")
                    self.assertEqual(audio.readframes(2), audio_data)
                    self.assertFalse(output.exists())
                    if device == "cuda":
                        progress(device)
                        if scenario == "GPU fails mid-audio":
                            output.write_text("incomplete", encoding="utf-8")
                            raise RuntimeError("CUDA out of memory")
                    output.write_text(device, encoding="utf-8")
                    return 1

                with (
                    patch.dict("sys.modules", {"torch": SimpleNamespace(cuda=cuda)}),
                    patch("cohere_infer.transcribe_on_device", side_effect=infer),
                ):
                    self.assertEqual(
                        transcribe(root, wav, srt, "eng", progress=actual_events.append), 1,
                    )
                self.assertEqual(actual_devices, devices)
                self.assertEqual(actual_events, events)
                self.assertEqual(srt.read_text("utf-8"), devices[-1])
                self.assertEqual(cuda.empty_cache.call_count, int("cpu-fallback" in events))

    def test_selects_first_gpu_that_passes_cuda_math(self):
        torch = Mock()
        torch.cuda.is_available.return_value = True
        torch.cuda.device_count.return_value = 3
        bad_math, good_math = MagicMock(), MagicMock()
        bad_math.__matmul__.return_value.sum.return_value.item.return_value = 0
        good_math.__matmul__.return_value.sum.return_value.item.return_value = 64
        torch.ones.side_effect = [RuntimeError("unsupported device"), bad_math, good_math]
        self.assertTrue(select_cuda(torch))
        self.assertEqual(torch.ones.call_args_list, [
            call((4, 4), device=f"cuda:{index}") for index in range(3)
        ])
        torch.cuda.set_device.assert_called_once_with(2)
        torch.cuda.set_device.reset_mock()
        torch.ones.side_effect = RuntimeError("unsupported device")
        with self.assertRaisesRegex(RuntimeError, "CUDA"):
            select_cuda(torch)
        torch.cuda.set_device.assert_not_called()

    def test_cpu_inference_does_not_reselect_cuda(self):
        torch = Mock(float32=object(), inference_mode=nullcontext)
        torch.cuda.is_available.return_value = True
        transformers = Mock()
        modules = {"numpy": Mock(), "torch": torch, "transformers": transformers}
        with tempfile.TemporaryDirectory() as directory, patch.dict("sys.modules", modules):
            root = Path(directory)
            audio = Mock()
            audio.tell.return_value = audio.getnframes.return_value = 0
            events = []
            self.assertEqual(
                transcribe_on_device(root, audio, root / "sub.srt", None, "cpu", events.append), 0,
            )
            model_loader = transformers.AutoModelForSpeechSeq2Seq.from_pretrained
            self.assertIs(model_loader.call_args.kwargs["dtype"], torch.float32)
            model_loader.return_value.to.assert_called_once_with("cpu")
            self.assertEqual(events, [])


if __name__ == "__main__":
    unittest.main()
