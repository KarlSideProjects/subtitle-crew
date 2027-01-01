from contextlib import chdir, contextmanager, nullcontext
import hashlib
import io
import json
import tempfile
import unittest
import wave
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import MagicMock, Mock, call, patch

from cohere_asr import cleanup, download, inventory, live_reporter, prepare, probe
from cohere_infer import (
    InsufficientGpuMemory,
    RATE, model_language, select_gpu, subtitle_cues, subtitle_scores, timestamp, transcribe, transcribe_on_device,
)


class OutOfMemoryError(RuntimeError):
    pass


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
            progress = Mock()
            download(*args, progress)
            self.assertEqual(fetch.call_args.args[0].get_header("Range"), "bytes=3-")
            self.assertEqual(path.read_bytes(), data)
            self.assertEqual(progress.call_args_list, [call(3, 0), call(9, 6), call(9, 0, True)])
            progress.reset_mock()
            download(*args, progress)
            fetch.assert_called_once()
            progress.assert_not_called()
            path.unlink()
            response = fetch.return_value = io.BytesIO(b"corrupted")
            response.status = 200
            with self.assertRaises(ValueError):
                download(*args)
            self.assertFalse(path.exists() or part.exists())

    def test_prepare_counts_cached_and_resumed_bytes_without_reporting_cache_hits(self):
        data = b"12345"
        digest = hashlib.sha256(data).hexdigest()
        manifest = {
            "revision": "fake",
            "files": [
                {"path": name, "size": len(data), "sha256": digest} for name in ("first", "second", "last")
            ],
        }
        with (
            tempfile.TemporaryDirectory() as directory,
            patch("cohere_asr.importlib.util.find_spec", return_value=object()),
            patch("cohere_asr.urlopen") as fetch,
        ):
            root = Path(directory)
            (root / "first").write_bytes(data)
            (root / "second.part").write_bytes(data[:2])
            (root / "last").write_bytes(data)
            response = fetch.return_value = io.BytesIO(data[2:])
            response.status = 206
            response.headers = {"Content-Range": "bytes 2-4/5"}
            progress = Mock()
            prepare(root, manifest, progress, require_runtime=True)
            self.assertEqual(progress.call_args_list, [
                call({"stage": "download", "done": done, "total": 15, "received": received,
                      "validating": validating})
                for done, received, validating in [(7, 0, False), (10, 3, False),
                                                    (10, 3, True), (15, 3, False)]
            ])
            progress.reset_mock()
            prepare(root, manifest, progress, require_runtime=True)
            progress.assert_not_called()

    def test_interrupted_download_retains_only_bytes_received(self):
        data = b"synthetic"
        with tempfile.TemporaryDirectory() as directory, patch("cohere_asr.urlopen") as fetch:
            path = Path(directory) / "model"
            response = fetch.return_value
            response.__enter__.return_value = response
            response.status = 200
            response.read.side_effect = [data[:3], OSError("connection lost")]
            progress = Mock()
            with self.assertRaises(OSError):
                download("https://example.test/test", path, len(data),
                         hashlib.sha256(data).hexdigest(), progress)
            self.assertFalse(path.exists())
            self.assertEqual(path.with_suffix(".part").read_bytes(), data[:3])
            self.assertEqual(progress.call_args_list, [call(0, 0), call(3, 3)])

    def test_inventory_and_cleanup_only_touch_manifest_paths(self):
        manifest = {"files": [{"path": "model", "size": 5},
                              {"path": "tokens/config", "size": 6}]}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "model").write_bytes(b"12345")
            (root / "tokens").mkdir()
            (root / "tokens/config.part").write_bytes(b"123")
            (root / "unrelated.part").write_bytes(b"keep me")
            stats = inventory(root, manifest)
            self.assertEqual((stats["done"], stats["ready"], stats["partial"]), (8, 5, 3))
            self.assertFalse(stats["complete"])
            self.assertGreater(stats["free"], 0)
            cleanup(root, manifest, include_model=False)
            self.assertTrue((root / "model").is_file())
            self.assertFalse((root / "tokens/config.part").exists())
            cleanup(root, manifest, include_model=True)
            self.assertFalse((root / "model").exists())
            self.assertEqual((root / "unrelated.part").read_bytes(), b"keep me")

    def test_cleanup_rejects_linked_parents_before_deleting(self):
        manifest = {"files": [{"path": "model", "size": 5},
                              {"path": "tokens/config", "size": 6}]}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "cache"
            root.mkdir()
            (root / "model").write_bytes(b"12345")
            outside = Path(directory) / "outside"
            outside.mkdir()
            (outside / "config").write_bytes(b"retain")
            try:
                (root / "tokens").symlink_to(outside, target_is_directory=True)
            except OSError as error:
                self.skipTest(str(error))
            with self.assertRaises(ValueError):
                cleanup(root, manifest, include_model=True)
            self.assertEqual((outside / "config").read_bytes(), b"retain")
            self.assertEqual((root / "model").read_bytes(), b"12345")

    def test_probe_requires_matching_backend_and_real_calculation(self):
        torch = MagicMock()
        torch.version.hip = None
        torch.cuda.is_available.return_value = True
        torch.cuda.device_count.return_value = 1
        sample = torch.ones.return_value
        result = sample.__matmul__.return_value.sum.return_value.item
        with patch.dict("sys.modules", {"torch": torch}):
            self.assertEqual(probe("rocm"), "unavailable")
            torch.ones.assert_not_called()
            result.return_value = 64
            self.assertEqual(probe("cuda"), "passed")
            torch.cuda.set_device.assert_called_once_with(0)
            result.return_value = 63
            self.assertEqual(probe("cpu"), "failed")
            with self.assertRaises(RuntimeError):
                probe("cuda")

    def test_live_snapshot_remains_valid_on_reader_conflict(self):
        with tempfile.TemporaryDirectory() as directory, chdir(directory):
            report = live_reporter()
            state = {"stage": "speech", "done": 0, "total": 500, "cues": 0, "latest": ""}
            report(state)
            target = Path("asr-live.json")
            self.assertEqual(json.loads(target.read_text("utf-8")), state)
            completed = dict(state, done=500, cues=1, latest="字幕。")
            with patch("pathlib.Path.replace", side_effect=PermissionError):
                report(completed)
            self.assertEqual(json.loads(target.read_text("utf-8")), state)
            report(completed)
            self.assertEqual(json.loads(target.read_text("utf-8")), completed)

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

    def test_subtitle_scores_align_utf8_byte_tokens_and_skip_symbols(self):
        cues = [(0, 1, "樓下。"), (1, 2, "Go now!"), (2, 3, "♪")]
        tokens = [
            ("▁", 0.01), ("<0xE6>", 0.9), ("<0xA8>", 0.25), ("<0x93>", 0.7), ("下", 0.8),
            ("<0xE3>", 0.1), ("<0x80>", 0.1), ("<0x82>", 0.02),
            ("▁Go", 0.75), ("▁now", 0.8), ("!", 0.03), ("♪", 0.04),
        ]
        self.assertEqual(subtitle_scores(cues, tokens), [0.25, 0.75, None])
        self.assertEqual(subtitle_scores(cues, tokens[2:]), [None, None, None])
        self.assertEqual(subtitle_scores(cues[::-1], tokens), [None, None, None])
        self.assertEqual(subtitle_scores(cues, []), [None, None, None])
        self.assertEqual(subtitle_scores(cues, tokens + [("X", float("nan"))]), [None, None, None])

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

    def test_gpu_selection_and_cpu_retry(self):
        for scenario, mode, devices, events in [
            ("no GPU", "auto", ["cpu"], ["probe", "cpu"]),
            ("NVIDIA", "auto", ["cuda"], ["probe", "cuda"]),
            ("AMD", "gpu", ["rocm"], ["probe", "rocm"]),
            ("probe fails", "auto", ["cpu"], ["probe", "cpu-fallback"]),
            ("GPU fails mid-audio", "auto", ["cuda", "cpu"], ["probe", "cuda", "cpu-fallback"]),
            ("GPU fails mid-audio", "gpu", ["cuda"], ["probe", "cuda"]),
            ("low VRAM", "auto", ["cpu"], ["probe", "cpu-low-vram"]),
            ("low VRAM", "gpu", [], ["probe", "low-vram"]),
            ("VRAM query missing", "auto", ["cuda"], ["probe", "cuda"]),
            ("VRAM query fails", "auto", ["cuda"], ["probe", "cuda"]),
            ("GPU OOM mid-audio", "auto", ["cuda", "cpu"], ["probe", "cuda", "cpu-low-vram"]),
            ("GPU OOM mid-audio", "gpu", ["cuda"], ["probe", "cuda", "low-vram"]),
            ("no GPU", "gpu", [], ["probe"]),
            ("forced CPU", "cpu", ["cpu"], ["cpu-fallback"]),
        ]:
            with self.subTest(scenario=scenario, mode=mode), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                wav, srt = root / "audio.wav", root / "sub.srt"
                audio_data = b"\x01\x00" * 32
                with wave.open(str(wav), "wb") as stream:
                    stream.setparams((1, 2, RATE, 0, "NONE", "not compressed"))
                    stream.writeframes(audio_data)
                cuda = Mock(OutOfMemoryError=OutOfMemoryError, device=nullcontext)
                cuda.is_available.return_value = scenario != "no GPU"
                cuda.device_count.return_value = 1
                cuda.mem_get_info.return_value = (6_000_000_000, 8_000_000_000)
                if scenario == "low VRAM":
                    cuda.mem_get_info.return_value = (1_000_000_000, 8_000_000_000)
                if scenario == "VRAM query missing":
                    del cuda.mem_get_info
                if scenario == "VRAM query fails":
                    cuda.mem_get_info.side_effect = RuntimeError("CUDA memory query unavailable")
                if scenario == "probe fails":
                    cuda.is_available.side_effect = RuntimeError("CUDA driver unavailable")
                    cuda.empty_cache.side_effect = RuntimeError("CUDA driver unavailable")
                sample = MagicMock()
                sample.__matmul__.return_value.sum.return_value.item.return_value = 64
                torch = Mock(
                    cuda=cuda, ones=Mock(return_value=sample),
                    version=SimpleNamespace(hip="7.2" if scenario == "AMD" else None),
                )
                actual_devices = []
                actual_events = []
                live_events = []
                srt.write_text("stale", encoding="utf-8")
                score_file = srt.with_suffix(".scores.json")
                score_file.write_text("stale", encoding="utf-8")

                def infer(_model_dir, audio, output, language, device, progress, live):
                    actual_devices.append(device)
                    self.assertEqual(language, "en")
                    self.assertEqual(audio.readframes(32), audio_data)
                    self.assertFalse(output.exists())
                    self.assertFalse(score_file.exists())
                    if device != "cpu":
                        progress(device)
                        if scenario.endswith("mid-audio"):
                            output.with_suffix(".srt.part").write_text("incomplete", encoding="utf-8")
                            live(1, 1, "partial")
                            if scenario == "GPU OOM mid-audio":
                                raise OutOfMemoryError()
                            raise RuntimeError("CUDA out of memory")
                    output.write_text(device, encoding="utf-8")
                    live(2, 1, "complete")
                    return 1

                with (
                    patch.dict("sys.modules", {"torch": torch}),
                    patch("cohere_infer.transcribe_on_device", side_effect=infer),
                ):
                    fails = mode == "gpu" and scenario != "AMD"
                    with self.assertRaises(RuntimeError) if fails else nullcontext():
                        self.assertEqual(transcribe(
                            root, wav, srt, "eng", mode=mode, progress=actual_events.append, live=live_events.append,
                        ), 1)
                self.assertEqual(actual_devices, devices)
                self.assertEqual(actual_events, events)
                if fails:
                    self.assertFalse(srt.exists())
                else:
                    self.assertEqual(srt.read_text("utf-8"), devices[-1])
                retry = mode == "auto" and events[-1] in {"cpu-fallback", "cpu-low-vram"}
                self.assertEqual(cuda.empty_cache.call_count, int(retry))
                if mode == "cpu":
                    cuda.is_available.assert_not_called()
                if scenario == "low VRAM":
                    torch.ones.assert_not_called()
                if scenario == "AMD":
                    torch.ones.assert_called_once_with((4, 4), device="cuda:0", dtype=torch.float16)
                snapshots = [(0, 0, "")]
                if scenario.endswith("mid-audio"):
                    snapshots.append((1, 1, "partial"))
                if retry:
                    snapshots.append((0, 0, ""))
                if not fails:
                    snapshots.append((2, 1, "complete"))
                self.assertEqual(live_events, [
                    {"stage": "speech", "done": done, "total": 2, "cues": cues, "latest": latest}
                    for done, cues, latest in snapshots
                ])

    def test_selects_first_gpu_that_passes_matrix_multiplication(self):
        torch = Mock()
        torch.version.hip = None
        torch.cuda.is_available.return_value = True
        torch.cuda.device_count.return_value = 3
        bad_math, good_math = MagicMock(), MagicMock()
        bad_math.__matmul__.return_value.sum.return_value.item.return_value = 0
        good_math.__matmul__.return_value.sum.return_value.item.return_value = 64
        torch.ones.side_effect = [RuntimeError("unsupported device"), bad_math, good_math]
        self.assertEqual(select_gpu(torch), "cuda")
        self.assertEqual(torch.ones.call_args_list, [
            call((4, 4), device=f"cuda:{index}", dtype=torch.float32) for index in range(3)
        ])
        torch.cuda.set_device.assert_called_once_with(2)
        torch.cuda.set_device.reset_mock()
        torch.ones.side_effect = RuntimeError("unsupported device")
        with self.assertRaisesRegex(RuntimeError, "GPU"):
            select_gpu(torch)
        torch.cuda.set_device.assert_not_called()

    def test_mixed_gpu_failures(self):
        gib = 1 << 30
        for failure in [RuntimeError("driver error"), None, OutOfMemoryError()]:
            for reverse in [False, True]:
                with self.subTest(failure=failure, reverse=reverse):
                    torch = MagicMock()
                    torch.version.hip = None
                    torch.cuda.device_count.return_value = 2
                    torch.cuda.OutOfMemoryError = OutOfMemoryError
                    capacities = [(gib, 8 * gib), (7 * gib, 8 * gib)]
                    torch.cuda.mem_get_info.side_effect = capacities[::-1] if reverse else capacities
                    torch.ones.side_effect = failure
                    with self.assertRaises(RuntimeError) as caught:
                        select_gpu(torch, check_memory=True)
                    self.assertEqual(isinstance(caught.exception, InsufficientGpuMemory),
                                     isinstance(failure, OutOfMemoryError))
                    torch.ones.assert_called_once()

    def test_selects_gpu_with_enough_memory_at_its_own_precision(self):
        torch = MagicMock()
        torch.version.hip = None
        torch.cuda.is_available.return_value = True
        torch.cuda.device_count.return_value = 2
        torch.cuda.mem_get_info.return_value = (6_000_000_000, 8_000_000_000)
        active_device = []

        @contextmanager
        def device(index):
            active_device.append(index)
            try:
                yield
            finally:
                active_device.pop()

        torch.cuda.device.side_effect = device
        torch.cuda.is_bf16_supported.side_effect = lambda **_: active_device[-1] == 1
        torch.ones.return_value.__matmul__.return_value.sum.return_value.item.return_value = 64
        self.assertEqual(select_gpu(torch, check_memory=True), "cuda")
        self.assertEqual(torch.cuda.mem_get_info.call_args_list, [call(0), call(1)])
        torch.ones.assert_called_once_with((4, 4), device="cuda:1", dtype=torch.float32)
        torch.cuda.set_device.assert_called_once_with(1)

    def test_selected_backend_controls_device_and_empty_srt_is_successful(self):
        for backend, device, native_bf16, precision, events in [
            ("cpu", "cpu", False, "float32", []),
            ("cuda", "cuda", True, "bfloat16", ["cuda"]),
            ("cuda", "cuda", False, "float32", ["cuda"]),
            ("rocm", "cuda", True, "float16", ["rocm"]),
        ]:
            torch = Mock(float32=object(), bfloat16=object(), float16=object(), inference_mode=nullcontext)
            torch.cuda.is_available.return_value = True
            torch.cuda.is_bf16_supported.return_value = native_bf16
            transformers = Mock()
            modules = {"numpy": Mock(), "torch": torch, "transformers": transformers}
            with (
                self.subTest(backend=backend, precision=precision), tempfile.TemporaryDirectory() as directory,
                patch.dict("sys.modules", modules),
            ):
                root = Path(directory)
                audio = Mock()
                audio.tell.return_value = audio.getnframes.return_value = 0
                actual_events = []
                output = root / "sub.srt"
                self.assertEqual(
                    transcribe_on_device(root, audio, output, None, backend, actual_events.append, Mock()), 0,
                )
                model_loader = transformers.AutoModelForSpeechSeq2Seq.from_pretrained
                self.assertIs(model_loader.call_args.kwargs["dtype"], getattr(torch, precision))
                model_loader.return_value.to.assert_called_once_with(device)
                self.assertEqual(torch.cuda.is_bf16_supported.call_count, int(backend == "cuda"))
                self.assertEqual(actual_events, events)
                self.assertEqual(output.read_bytes(), b"")
                self.assertFalse(output.with_suffix(".srt.part").exists())

    def test_speech_progress_includes_empty_results_and_silence(self):
        torch = Mock(float32=object(), inference_mode=nullcontext)
        transformers = Mock()
        processor = transformers.AutoProcessor.from_pretrained.return_value
        processor.apply_transcription_request.return_value.to.return_value = {
            "attention_mask": None, "audio_chunk_index": None,
        }
        processor.decode.side_effect = [["first"], [" "]]
        processor.align_word_timestamps.return_value = [aligned("First.", ("First", 0.1, 0.4))]
        audio = Mock()
        audio.tell.side_effect = [RATE, 2 * RATE, 3 * RATE]
        sounding = MagicMock()
        sounding.any.return_value = True
        sounding.__len__.return_value = RATE
        silent = Mock()
        silent.any.return_value = False
        with (
            tempfile.TemporaryDirectory() as directory,
            patch.dict("sys.modules", {"numpy": Mock(), "torch": torch, "transformers": transformers}),
            patch("cohere_infer.pcm_chunks", return_value=[(0, sounding), (1, sounding), (2, silent)]),
        ):
            root = Path(directory)
            output = root / "sub.srt"
            progress = Mock()
            self.assertEqual(transcribe_on_device(root, audio, output, None, "cpu", Mock(), progress), 1)
            self.assertEqual(progress.call_args_list, [
                call(1000, 1, "First."), call(2000, 1, "First."), call(3000, 1, "First."),
            ])
            self.assertEqual(processor.decode.call_count, 2)
            expected_srt = "1\n00:00:00,100 --> 00:00:00,400\nFirst.\n\n"
            self.assertEqual(output.read_text("utf-8"), expected_srt)
            self.assertEqual(json.loads(output.with_suffix(".scores.json").read_text("utf-8")), {
                "srt_sha256": hashlib.sha256(expected_srt.encode()).hexdigest(),
                "scores": [[1, None]],
            })

    def test_scoring_failure_preserves_recognition(self):
        torch = Mock(float32=object(), inference_mode=nullcontext)
        torch.cuda.OutOfMemoryError = OutOfMemoryError
        transformers = Mock()
        processor = transformers.AutoProcessor.from_pretrained.return_value
        processor.apply_transcription_request.return_value.to.return_value = {
            "attention_mask": None, "audio_chunk_index": None,
        }
        processor.decode.return_value = ["First."]
        processor.align_word_timestamps.return_value = [aligned("First.", ("First", 0.1, 0.4))]
        generate = transformers.AutoModelForSpeechSeq2Seq.from_pretrained.return_value.to.return_value.generate
        generate.side_effect = [RuntimeError("out of memory when returning scores"), Mock()]
        audio = Mock()
        audio.tell.return_value = RATE
        sound = MagicMock()
        sound.any.return_value = True
        sound.__len__.return_value = RATE
        with (
            tempfile.TemporaryDirectory() as directory,
            patch.dict("sys.modules", {"numpy": Mock(), "torch": torch, "transformers": transformers}),
            patch("cohere_infer.pcm_chunks", return_value=[(0, sound)]),
            patch("pathlib.Path.write_text", side_effect=PermissionError),
        ):
            root = Path(directory)
            output = root / "sub.srt"
            self.assertEqual(transcribe_on_device(root, audio, output, None, "cpu", Mock(), Mock()), 1)
            self.assertTrue(generate.call_args_list[0].kwargs["output_scores"])
            self.assertNotIn("output_scores", generate.call_args_list[1].kwargs)
            self.assertIn("First.", output.read_text("utf-8"))
            self.assertFalse(output.with_suffix(".scores.json").exists())
            generate.reset_mock(side_effect=True)
            generate.side_effect = OutOfMemoryError
            with self.assertRaises(OutOfMemoryError):
                transcribe_on_device(root, audio, output, None, "cuda", Mock(), Mock())
            generate.assert_called_once()


if __name__ == "__main__":
    unittest.main()
