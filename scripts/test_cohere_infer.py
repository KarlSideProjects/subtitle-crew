import hashlib
import io
import tempfile
import unittest
import wave
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from cohere_asr import download
from cohere_infer import RATE, model_language, subtitle_cues, timestamp, transcribe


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


if __name__ == "__main__":
    unittest.main()
