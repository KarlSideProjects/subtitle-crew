#!/usr/bin/env python3
import csv
import json
from pathlib import Path
import stat
import tempfile
import unittest

from film_report import generate


class FilmReportTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        (self.root / 'run').mkdir()
        (self.root / 'report1').mkdir()
        self.rows = [dict(id=1, time='00:00', grade='可用', status='無候選', translation='=公式', original='原文', note='', hint='', candidate=''), dict(id=2, time='00:01', grade='未驗', status='無候選', translation='譯文', original='原文二', note='', hint='', candidate='')]
        self.smart = {'cues': [dict(id=1, original='原文', translation='不同'), dict(id=2, original='原文二', translation='譯文')], 'outcome': {'routes': {'1': 'low'}, 'prechecks': {}, 'proposals': []}}
        self.save()

    def tearDown(self):
        self.tmp.cleanup()

    def save(self):
        for path, value in [('assessment.json', {'rows': self.rows}), ('run/smart.json', self.smart), ('report1/report.json', {'findings': [dict(id=1, code='warning', detail='閱讀提示'), dict(id=2, code='warning', detail='提醒'), dict(id=0, code='global', detail='全片')]})]:
            (self.root / path).write_text(json.dumps(value, ensure_ascii=False), encoding='utf-8')

    def test_report_and_permissions(self):
        generate(self.root)
        reports = {}
        for name in ['繁中逐條驗證.tsv', '待確認.tsv']:
            path = self.root / name
            self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
            with path.open(encoding='utf-8-sig', newline='') as f:
                reports[name] = list(csv.DictReader(f, delimiter='\t'))
        rows = reports['繁中逐條驗證.tsv']
        self.assertEqual(len(rows), 2)
        self.assertEqual(rows[0]['匯出草稿（評讀版）'], "'=公式")
        self.assertEqual(rows[0]['譯文一致性'], '不同')
        self.assertIn('warning', rows[0]['規則檢查'])
        self.assertIn('warning', rows[1]['規則檢查'])
        self.assertEqual([row['編號'] for row in reports['待確認.tsv']], ['2'])

    def test_duplicate_and_mismatched_ids_do_not_write(self):
        self.rows.append(dict(self.rows[0]))
        self.save()
        with self.assertRaises(ValueError):
            generate(self.root)
        self.assertFalse((self.root / '繁中逐條驗證.tsv').exists())
        self.rows.pop()
        self.smart['cues'][1]['id'] = 3
        self.save()
        with self.assertRaises(ValueError):
            generate(self.root)

    def test_recovery_preferred_and_unknown_finding_rejected(self):
        (self.root / 'recovery').mkdir()
        (self.root / 'recovery/smart.json').write_text(json.dumps(self.smart), encoding='utf-8')
        self.smart['cues'][1]['id'] = 3
        self.save()
        generate(self.root)
        (self.root / 'report1/report.json').write_text(json.dumps({'findings': [dict(id=9, code='x', detail='x')]}))
        with self.assertRaises(ValueError):
            generate(self.root)


if __name__ == '__main__':
    unittest.main()
