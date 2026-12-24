import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

PATH = Path(__file__).with_name('benchmark.py')
spec = importlib.util.spec_from_file_location('benchmark', PATH)
assert spec is not None and spec.loader is not None
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)


class BenchmarkTests(unittest.TestCase):
    def test_preflight_keeps_missing_in_denominator_and_unreviewed(self):
        with tempfile.TemporaryDirectory() as directory:
            srt = Path(directory) / 'test.srt'
            srt.write_text('1\n00:00:00,000 --> 00:00:01,000\n正常\n\n2\n00:00:01,000 --> 00:00:02,000\n??\n', encoding='utf-8')
            sample = {'ids': [1, 2, 3], 'frozen': True, 'disputes_resolved': True,
                      'reviews': [[{'id': 1, 'score': 4}], [{'id': 1, 'score': 4}]]}
            result = bench.preflight(srt, sample)
            self.assertEqual(result['defective_ids'], [2, 3])
            self.assertEqual(result['count'], 3)
            self.assertFalse(result['conditional_zero_98_possible'])
            self.assertEqual(result['joint_low']['unpaired_or_unreviewed'], 2)
            self.assertEqual(result['gates'][0]['status'], 'continue')

    def test_punctuation_in_text_is_not_missing(self):
        with tempfile.TemporaryDirectory() as directory:
            srt = Path(directory) / 'test.srt'
            srt.write_text('1\n00:00:00,000 --> 00:00:01,000\nWhat??\n', encoding='utf-8')
            self.assertEqual(bench.preflight(srt)['defective_ids'], [])

    def test_bad_time_and_duplicate(self):
        with tempfile.TemporaryDirectory() as directory:
            srt = Path(directory) / 'test.srt'
            srt.write_text('1\n00:00:01,000 --> 00:00:00,000\nx\n\n1\n00:00:00,000 --> 00:00:01,000\ny', encoding='utf-8')
            self.assertTrue(bench.preflight(srt)['errors'])

    def test_rank_requires_complete_same_round_and_strict_win(self):
        meta = {'git': 'abcdef0', 'model_parameters': {'model': 'synthetic', 'temperature': 0}, 'prompt_hash': 'a'*64, 'source_hash': 'b'*64, 'glossary_hash': 'c'*64, 'sample_hash': 'd'*64, 'review_rules': 'rules', 'elapsed_seconds': 1, 'budget': 2, 'round': 'one', 'task': 'task', 'reviewers': ['a', 'b']}
        base = dict(meta, name='base', complete=True, films={'a': [1, 1], 'b': [1, 1], 'c': [1, 1]})
        better = dict(meta, name='better', complete=True, films={'a': [2, 2], 'b': [2, 2], 'c': [2, 2]})
        incomplete = dict(meta, name='incomplete', complete=False, films={'a': [9, 9]})
        data = {'baseline': 'base', 'films': {'a': 1, 'b': 1, 'c': 1}, 'runs': [base, better, incomplete]}
        result = bench.rank(data)
        self.assertTrue(result[0]['strict_win'])
        self.assertFalse(result[-1]['strict_win'])
        better['round'] = 'two'
        with self.assertRaises(ValueError): bench.rank(data)
        better['round'] = 'one'
        del better['git']
        with self.assertRaises(ValueError): bench.rank(data)
        better['git'] = 'abcdef0'
        for field, bad in [('git', 'bad'), ('budget', float('inf')), ('model_parameters', {})]:
            original = better[field]
            better[field] = bad
            with self.assertRaises(ValueError): bench.rank(data)
            better[field] = original

    def test_guard_blocks_real_execution(self):
        state = {'budget_limit': 10, 'budget_used': 10, 'direction': 'x', 'history': [], 'new_obvious_regressions': 0, 'gate': {'ids': [1], 'reviews': [[], []], 'frozen': True, 'disputes_resolved': True}}
        with tempfile.TemporaryDirectory() as directory:
            state_path = Path(directory) / 'state.json'
            marker = Path(directory) / 'marker'
            state_path.write_text(json.dumps(state), encoding='utf-8')
            command = [sys.executable, '-B', str(PATH), 'guard', str(state_path), '--', sys.executable, '-c', 'from pathlib import Path; Path(__import__("sys").argv[1]).touch()', str(marker)]
            self.assertNotEqual(subprocess.run(command, capture_output=True).returncode, 0)
            self.assertFalse(marker.exists())
            state['budget_used'] = 9
            state_path.write_text(json.dumps(state), encoding='utf-8')
            self.assertEqual(subprocess.run(command, capture_output=True).returncode, 0)
            self.assertTrue(marker.exists())
            failing = [sys.executable, '-B', str(PATH), 'guard', str(state_path), '--', sys.executable, '-c', 'raise SystemExit(7)']
            self.assertEqual(subprocess.run(failing, capture_output=True).returncode, 7)
            state['gate'] = None
            state_path.write_text(json.dumps(state), encoding='utf-8')
            result = subprocess.run(failing, capture_output=True, text=True)
            self.assertEqual(result.returncode, 2)
            self.assertNotIn('Traceback', result.stderr)
            state['gate'] = {'ids': [1], 'reviews': [[], []], 'frozen': True, 'disputes_resolved': True}
        state['history'] = [{'direction': 'x', 'improved': False}]*3
        self.assertIn('three_rounds_without_improvement', bench.guard(state))
        state['history'][1] = {'direction': 'y', 'improved': False}
        self.assertNotIn('three_rounds_without_improvement', bench.guard(state))
        state['new_obvious_regressions'] = 1
        state['gate']['reviews'] = [[{'id': 1, 'score': 0}], []]
        self.assertEqual(set(bench.guard(state)), {'new_obvious_regression', 'mathematically_impossible'})


if __name__ == '__main__':
    unittest.main()
