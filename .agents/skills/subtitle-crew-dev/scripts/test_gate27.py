import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from gate27 import edit_ceiling, evaluate, expansion_decision


class GateTests(unittest.TestCase):
    def test_film_thresholds(self):
        for n in (434, 590, 786):
            ids = list(range(1, n+1))
            limit = 2*n//25
            for loss, expected in ((limit, 'continue'), (limit+1, 'impossible_98')):
                rows = [{'id': i, 'score': 3} for i in ids[:loss]]
                self.assertEqual(evaluate(ids, rows, True, True)['status'], expected)
            self.assertEqual(evaluate(ids, [{'id': i, 'score': 4} for i in ids], True, True)['status'], 'score_floor_met')

    def test_exact_98(self):
        ids = list(range(1, 101))
        rows = [{'id': i, 'score': 3 if i <= 8 else 4} for i in ids]
        self.assertEqual(evaluate(ids, rows, True, True)['status'], 'score_floor_met')
        rows[8]['score'] = 3
        self.assertEqual(evaluate(ids, rows, True, True)['status'], 'impossible_98')

    def test_invalid(self):
        cases = [([], [], True, True), ([1, 1], [], True, True), ([True], [], True, True), ([1.0], [], True, True), ([0], [], True, True), ([1], [], False, True), ([1], [], True, False), ([1], [{'id': 2, 'score': 4}], True, True), ([1], [{'id': 1, 'score': True}], True, True), ([1], [{'id': 1, 'score': 3.0}], True, True), ([1], [{'id': 1, 'score': 5}], True, True), ([1], [{'id': 1, 'score': 4}, {'id': 1, 'score': 4}], True, True)]
        for args in cases:
            with self.subTest(args=args), self.assertRaises(ValueError):
                evaluate(*args)


class EditCeilingTests(unittest.TestCase):
    def test_zero_full_score_and_crossing(self):
        ids = list(range(1, 101))
        rows = [{'id': i, 'score': 3 if i <= 9 else 4} for i in ids]
        empty = edit_ceiling(ids, rows, True, True, [])
        self.assertEqual((empty['baseline_points'], empty['maximum_points'], empty['required_points'], empty['shortfall'], empty['status']), (391,391,392,1,'insufficient_coverage'))
        self.assertEqual(edit_ceiling(ids, rows, True, True, [100])['maximum_points'],391)
        crossed = edit_ceiling(ids, rows, True, True, [1])
        self.assertEqual((crossed['maximum_points'],crossed['status']), (392,'needs_blind_review'))

    def test_rounding_per_film_and_72(self):
        for n in (72,434,590,786):
            ids=list(range(1,n+1)); rows=[{'id':i,'score':4} for i in ids]
            result=edit_ceiling(ids,rows,True,True,ids[:min(72,n)])
            self.assertEqual(result['required_points'], (392*n+99)//100)
            self.assertEqual(result['changed_count'], min(72,n))
            self.assertEqual(result['status'],'needs_blind_review')
        self.assertEqual([edit_ceiling(list(range(1,n+1)),[{'id':i,'score':4} for i in range(1,n+1)],True,True,[])['required_points'] for n in (434,590,786)], [1702,2313,3082])

    def test_invalid_and_missing(self):
        ids=[1,2]; rows=[{'id':1,'score':2},{'id':2,'score':4}]
        cases=[(ids,rows[:1],True,True,[]),(ids,rows,False,True,[]),(ids,rows,True,False,[]),([1,1],rows,True,True,[]),(ids,rows,True,True,[True]),(ids,rows,True,True,[1,1]),(ids,rows,True,True,[3]),(ids,rows,True,True,None),(ids,[{'id':1,'score':True},rows[1]],True,True,[]),(ids,[rows[0],rows[0]],True,True,[])]
        for args in cases:
            with self.subTest(args=args), self.assertRaises(ValueError): edit_ceiling(*args)

    def test_cli(self):
        payload={'ids':[1], 'rows':[{'id':1,'score':3}], 'frozen':True, 'disputes_resolved':True, 'changed_ids':[1]}
        with tempfile.TemporaryDirectory() as name:
            path=Path(name)/'input.json'; path.write_text(json.dumps(payload))
            result=subprocess.run([sys.executable,str(Path(__file__).with_name('gate27.py')),'--edit-ceiling',str(path)],capture_output=True,text=True,check=True)
            self.assertEqual(json.loads(result.stdout)['status'],'needs_blind_review')
            legacy=subprocess.run([sys.executable,str(Path(__file__).with_name('gate27.py')),str(path)],capture_output=True,text=True,check=True)
            self.assertIn(json.loads(legacy.stdout)['status'],('continue','impossible_98','score_floor_met'))


class ExpansionTests(unittest.TestCase):
    def setUp(self):
        self.films = [dict(film=name, count=30, baseline=100, candidate=101,
                           baseline_low=1, candidate_low=1, regressions=0)
                      for name in ('ram', 'ray', 'bank')]

    def test_positive(self):
        self.assertEqual(expansion_decision(self.films), 'expand')

    def test_counterexample(self):
        for film, before, after, low_before, low_after in zip(
                self.films, (108, 111, 113), (111, 111, 111),
                (2, 1, 0), (1, 2, 1)):
            film.update(baseline=before, candidate=after, baseline_low=low_before,
                        candidate_low=low_after, regressions=1)
        self.assertGreater(sum(f['candidate'] for f in self.films),
                           sum(f['baseline'] for f in self.films))
        self.assertEqual(expansion_decision(self.films), 'hold')

    def test_each_condition(self):
        for key, value in (('candidate', 100), ('candidate', 99),
                           ('candidate_low', 2), ('regressions', 1)):
            with self.subTest(key=key, value=value):
                films = [dict(f) for f in self.films]
                films[1][key] = value
                self.assertEqual(expansion_decision(films), 'hold')

    def test_invalid(self):
        cases = [self.films[:2], self.films + [self.films[0]],
                 [dict(self.films[0], count=29), *self.films[1:]],
                 [dict(self.films[0], candidate=True), *self.films[1:]],
                 [dict(self.films[0], candidate=121), *self.films[1:]],
                 [dict(self.films[0], baseline_low=-1), *self.films[1:]],
                 [dict(self.films[0], regressions=31), *self.films[1:]],
                 [self.films[0], self.films[0], self.films[2]],
                 [dict(self.films[0], count=30.0), *self.films[1:]]]
        for case in cases:
            with self.subTest(case=case), self.assertRaises(ValueError):
                expansion_decision(case)


if __name__ == '__main__':
    unittest.main()
