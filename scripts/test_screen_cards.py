#!/usr/bin/env python3
import importlib.util
import json
import os
import sys
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('screen_cards', Path(__file__).with_name('screen_cards.py'))
cards = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cards)
HEADER = 'level\tpage_num\tblock_num\tpar_num\tline_num\tleft\ttop\twidth\theight\tconf\ttext\n'


class ScreenCardsTest(unittest.TestCase):
    def test_stability_location_and_subtitle_filter(self):
        with tempfile.TemporaryDirectory() as directory:
            paths = []
            for i in range(1, 5):
                p = Path(directory) / f'{i:08}.tsv'
                p.write_text(HEADER + '1\t1\t0\t0\t0\t0\t0\t960\t540\t-1\t\n' + ('5\t1\t1\t1\t1\t50\t60\t100\t20\t90\tHELLO WORLD\n' if i < 4 else ''), encoding='utf-8')
                paths.append(p)
            result = cards.candidates(paths, [(0, 2, 'hello world')], 4)
            self.assertEqual(result[0]['status'], 'filtered_subtitle_duplicate')
            self.assertEqual((result[0]['start'], result[0]['end']), (0, 3))
            self.assertEqual(cards.candidates(paths[:1], [], 4)[0]['status'], 'filtered_unstable')

    def test_low_confidence_is_not_silently_trimmed(self):
        with tempfile.TemporaryDirectory() as directory:
            paths = []
            for i in (1, 2):
                p = Path(directory) / f'{i:08}.tsv'
                p.write_text(HEADER + '1\t1\t0\t0\t0\t0\t0\t960\t540\t-1\t\n'
                             + '5\t1\t1\t1\t1\t50\t60\t50\t20\t98\tGOOD\n'
                             + '5\t1\t1\t1\t1\t105\t60\t50\t20\t40\tWORD\n', encoding='utf-8')
                paths.append(p)
            item = cards.candidates(paths, [], 5)[0]
            self.assertEqual(item['source'], 'GOOD WORD')
            self.assertEqual(item['status'], 'filtered_low_confidence')

    def test_number_and_duplicate_id_validation(self):
        with self.assertRaises(ValueError):
            json.loads('{"1":"甲","1":"乙"}', object_pairs_hook=cards.unique_object)
        self.assertFalse(cards.valid_translation('中文\n另一行'))

    def test_model_id_validation_and_cache(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            items = [{'id': 1, 'source': 'Hello'}]
            class Response:
                def __enter__(self): return self
                def __exit__(self, *args): pass
                def read(self): return json.dumps({'choices': [{'message': {'content': '{"2":"你好"}'}}]}).encode()
            class Opener:
                def open(self, *args, **kwargs): return Response()
            with patch.object(cards.urllib.request, 'build_opener', return_value=Opener()):
                cards.translate(items, 'http://localhost/v1', 'mock', root)
            self.assertEqual(items[0]['status'], 'translation_failed')
            self.assertEqual(list(root.iterdir()), [])
            self.assertFalse(cards.valid_translation(''))
            self.assertFalse(cards.valid_translation('English'))

    def test_failed_batch_splits_and_preserves_success(self):
        class Response:
            def __init__(self, content): self.content = content
            def __enter__(self): return self
            def __exit__(self, *args): pass
            def read(self): return json.dumps({'choices': [{'message': {'content': self.content}}]}).encode()
        class Opener:
            def open(self, request, **kwargs):
                data = json.loads(request.data)
                payload = json.loads(data['messages'][0]['content'].split('\n', 1)[1])
                if len(payload) > 1 or '2' in payload:
                    return Response('{}')
                return Response(json.dumps({'1': '你好'}))
        with tempfile.TemporaryDirectory() as directory:
            items = [{'id': 1, 'source': 'Hello there'}, {'id': 2, 'source': 'Good bye'}]
            with patch.object(cards.urllib.request, 'build_opener', return_value=Opener()):
                cards.translate(items, 'http://localhost/v1', 'mock', Path(directory))
            self.assertEqual([x['status'] for x in items], ['draft_needs_review', 'translation_failed'])
            self.assertEqual(items[0]['translation'], '你好')

    def test_split_cache_replay_and_legacy_subtrees(self):
        class Response:
            def __init__(self, content): self.content = content
            def __enter__(self): return self
            def __exit__(self, *args): pass
            def read(self): return json.dumps({'choices': [{'message': {'content': self.content}}]}).encode()
        class Opener:
            def open(self, request, **kwargs):
                data = json.loads(request.data)
                payload = json.loads(data['messages'][0]['content'].split('\n', 1)[1])
                return Response('{}' if len(payload) > 1 else json.dumps({next(iter(payload)): '譯文'}))
        with tempfile.TemporaryDirectory() as directory:
            cache = Path(directory)
            source = [{'id': n, 'source': text} for n, text in enumerate(('First line', 'Second line', 'Third line', 'Fourth line'), 1)]
            first = [dict(item) for item in source]
            with patch.object(cards.urllib.request, 'build_opener', return_value=Opener()):
                cards.translate(first, 'http://localhost/v1', 'mock', cache)
            self.assertTrue(all(item['status'] == 'draft_needs_review' for item in first))
            self.assertEqual(len(list(cache.glob('*.json'))), 7)
            # Emulate older versions: only singleton sub-batch caches remain.
            for path in cache.glob('*.json'):
                if len(json.loads(path.read_text())) > 1:
                    path.unlink()
            second = [dict(item) for item in source]
            third = [dict(item) for item in source]
            with patch.object(cards.urllib.request, 'build_opener', side_effect=AssertionError('network forbidden')):
                cards.translate(second, 'http://localhost/v1', 'mock', cache)
                cards.translate(third, 'http://localhost/v1', 'mock', cache)
            self.assertEqual(first, second)
            self.assertEqual(first, third)
            self.assertEqual(len(list(cache.glob('*.json'))), 7)

    def test_replay_and_single_word_report_only(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            video = root / 'video'; video.write_bytes(b'synthetic')
            base = root / 'base.srt'; base.write_text('1\n00:00:00,000 --> 00:00:01,000\nOther speech\n', encoding='utf-8')
            cache = root / 'cache'; ocr = cache / 'ocr'; ocr.mkdir(parents=True)
            source = {'video_sha256': cards.digest(video), 'fps': 1, 'width': 960, 'lang': 'eng', 'psm': 11, 'tesseract': 'tesseract mock', 'frames': 3}
            (cache / 'source.json').write_text(json.dumps(source), encoding='utf-8')
            for i in (1, 2, 3):
                (ocr / f'{i:08}.tsv').write_text(HEADER + '1\t1\t0\t0\t0\t0\t0\t960\t540\t-1\t\n' + ('5\t1\t1\t1\t1\t50\t60\t100\t20\t95\tLOGO\n5\t1\t2\t1\t1\t50\t100\t50\t20\t95\tHELLO\n5\t1\t2\t1\t1\t105\t100\t50\t20\t95\tWORLD\n' if i <= 2 else ''), encoding='utf-8')
            def probe(args, **kwargs):
                return 'tesseract mock\n' if args[0] == 'tesseract' else '3\n'
            class Response:
                def __enter__(self): return self
                def __exit__(self, *args): pass
                def read(self): return json.dumps({'choices': [{'message': {'content': '{\"2\":\"你好世界\"}'}}]}).encode()
            class Opener:
                def open(self, *args, **kwargs): return Response()
            with patch.object(cards.subprocess, 'check_output', side_effect=probe), patch.object(cards.urllib.request, 'build_opener', return_value=Opener()) as opener:
                for name in ('one', 'two'):
                    with patch.object(sys, 'argv', ['screen_cards.py', str(video), str(base), str(root / name), 'http://localhost/v1', 'mock', str(cache)]):
                        self.assertEqual(cards.main(), 0)
                self.assertEqual(opener.call_count, 1)
            self.assertEqual((root / 'one' / 'cards.json').read_bytes(), (root / 'two' / 'cards.json').read_bytes())
            self.assertEqual((root / 'one' / 'fn.zh-TW.srt').read_bytes(), (root / 'two' / 'fn.zh-TW.srt').read_bytes())
            self.assertIn('你好世界', (root / 'one' / 'fn.zh-TW.srt').read_text())
            self.assertNotIn('LOGO', (root / 'one' / 'fn.zh-TW.srt').read_text())
            report = json.loads((root / 'one' / 'cards.json').read_text())
            self.assertEqual(report['candidates'][0]['status'], 'filtered_single_word')
            self.assertNotIn('command', report)

    def test_disabled_make_target_needs_no_arguments(self):
        with tempfile.TemporaryDirectory() as directory:
            result = subprocess.run(['make', '-f', str(Path(__file__).resolve().parents[1] / 'Makefile'), 'screen-cards'], cwd=directory, capture_output=True, text=True, env={k: v for k, v in os.environ.items() if k != 'SCREEN_CARDS'})
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(list(Path(directory).iterdir()), [])


if __name__ == '__main__':
    unittest.main()
