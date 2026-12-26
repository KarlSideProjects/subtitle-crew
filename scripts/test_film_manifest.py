import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from film_manifest import make_manifest


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.exe = self.root / 'trusted'
        self.exe.write_bytes(b'build')
        self.sha = hashlib.sha256(b'build').hexdigest()
        self.run = self.root / 'run'
        self.run.mkdir()
        cue = {'id': 1, 'start_ms': 0, 'end_ms': 1, 'original': 'a', 'locked': False, 'translation': 'b'}
        counts = {'total': 1, 'completed': 1, 'failed': 0}
        project = {'cues': [cue]}
        self.put(self.run / 'identity.json', {'cues': [cue]})
        self.put(self.run / 'review-identity.json', {'executable_hash': list(bytes.fromhex(self.sha))})
        self.put(self.run / 'project.json', project)
        self.put(self.run / 'smart.json', {'cues': [cue], 'outcome': {'counts': counts, 'routes': {'1': 'low'}}})
        self.put(self.run / 'build-provenance.json', {'live_build': self.sha, 'events': [dict(kind='live', phase=p, status='completed', executable_sha256=self.sha, external_instructions_sha256='a', prompt_sources_sha256='b') for p in ('translate', 'review')]})
        (self.run / 'smart-requests.jsonl').write_text('{}\n')
        for name in ('translate', 'review', 'merge'):
            (self.root / (name + '.exit')).write_text('0\n')
        self.put(self.root / 'assessment.json', {'rows': [{'id': 1, 'translation': 'c', 'original': 'a', 'time': '00:00:00,000 --> 00:00:00,001'}]})
        for i in (1, 2, 3):
            self.put(self.root / f'assessment-{i}.json', {'rows': [{'id': 1, 'translation': 'c', 'original': 'a', 'time': '00:00:00,000 --> 00:00:00,001'}]})
            self.put(self.root / f'semantic{i}.json', [])
            (self.root / f'semantic{i}.exit').write_text('0')
            report = self.root / f'report{i}'
            report.mkdir()
            self.put(report / 'report.json', {'status': 'draft'})
            (report / 'draft.srt').write_text('1\n00:00:00,000 --> 00:00:00,001\nc\n')

    def put(self, path, value):
        path.write_text(json.dumps(value))

    @patch('film_manifest.replay', return_value=True)
    def test_quality_gate_separates_replay_from_acceptance(self, replay):
        result = make_manifest(self.root, self.exe)
        self.assertEqual(result['gates']['replay']['status'], 'pass')
        self.assertEqual(result['gates']['same_version']['status'], 'pass')
        self.assertNotEqual(result['gates']['assessment']['status'], 'pass')
        self.assertNotEqual(result['gates']['final_review']['status'], 'pass')
        self.assertEqual(result['project_draft_difference_ids'], ['1'])
        self.assertEqual(result['gates']['semantic_warnings']['status'], 'pass')
        (self.root / 'semantic1.exit').write_text('9')
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['semantic_warnings']['status'], 'fail')
        (self.root / 'semantic1.exit').write_text('0')
        (self.root / 'report2' / 'draft.srt').unlink()
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['assessment']['status'], 'fail')
        (self.root / 'review.exit').write_text('1')
        result = make_manifest(self.root, self.exe)
        self.assertEqual(result['gates']['execution']['status'], 'fail')
        self.assertEqual(result['gates']['same_version']['status'], 'pass')
        prov_path = self.run / 'build-provenance.json'
        prov = json.loads(prov_path.read_text())
        prov['events'][1]['prompt_sources_sha256'] = 'changed'
        self.put(prov_path, prov)
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['same_version']['status'], 'fail')

    @patch('film_manifest.replay', return_value=True)
    def test_draft_and_assessment_match_source(self, replay):
        result = make_manifest(self.root, self.exe)
        self.assertEqual(result['gates']['assessment']['status'], 'pending')
        self.assertEqual(result['gates']['execution']['status'], 'pass')
        draft = self.root / 'report1' / 'draft.srt'
        original = draft.read_text()
        for changed in (original.replace('00:00:00,001', '00:00:00,002'),
                        original.replace('\nc\n', '\n \n')):
            draft.write_text(changed)
            self.assertEqual(make_manifest(self.root, self.exe)['gates']['assessment']['status'], 'fail')
        draft.write_text(original)
        for filename in ('assessment.json', 'assessment-1.json'):
            path = self.root / filename
            assessment = json.loads(path.read_text())
            for key, bad in (('original', 'tampered'), ('time', '00:00:00,000 --> 00:00:00,002')):
                changed = json.loads(json.dumps(assessment))
                changed['rows'][0][key] = bad
                self.put(path, changed)
                self.assertEqual(make_manifest(self.root, self.exe)['gates']['assessment']['status'], 'fail')
            self.put(path, assessment)
        prov = self.run / 'build-provenance.json'
        value = json.loads(prov.read_text())
        value['live_build'] = 'other'
        self.put(prov, value)
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['same_version']['status'], 'fail')
        smart = self.run / 'smart.json'
        value = json.loads(smart.read_text())
        value['outcome']['counts'].update(total=2, completed=2)
        self.put(smart, value)
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['execution']['status'], 'fail')

    @patch('film_manifest.replay', return_value=True)
    def test_draft_order_matches_source(self, replay):
        second = {'id': 2, 'start_ms': 2, 'end_ms': 3, 'original': 'd', 'locked': False, 'translation': 'e'}
        for name in ('identity.json', 'project.json', 'smart.json'):
            path = self.run / name
            value = json.loads(path.read_text())
            value['cues'].append(second)
            if name == 'smart.json':
                value['outcome']['counts'].update(total=2, completed=2)
                value['outcome']['routes']['2'] = 'low'
            self.put(path, value)
        row = {'id': 2, 'translation': 'f', 'original': 'd', 'time': '00:00:00,002 --> 00:00:00,003'}
        for name in ('assessment.json', 'assessment-1.json', 'assessment-2.json', 'assessment-3.json'):
            path = self.root / name
            value = json.loads(path.read_text())
            value['rows'].append(row)
            self.put(path, value)
        for i in (1, 2, 3):
            path = self.root / f'report{i}' / 'draft.srt'
            path.write_text(path.read_text() + '\n2\n00:00:00,002 --> 00:00:00,003\nf\n')
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['assessment']['status'], 'pending')
        path = self.root / 'report1' / 'draft.srt'
        blocks = path.read_text().strip().split('\n\n')
        path.write_text('\n\n'.join(reversed(blocks)) + '\n')
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['assessment']['status'], 'fail')

    @patch('film_manifest.replay', return_value=True)
    def test_recovery_provenance_chain(self, replay):
        import shutil
        recovery = self.root / 'recovery'
        recovery.mkdir()
        shutil.copytree(self.run, recovery / 'original')
        for name, value in [('retry-version.txt', self.sha), ('source-executable.sha256', self.sha), ('source-replay.txt', 'ok'), ('retry-requests.jsonl', '{}\n')]:
            (recovery / name).write_text(value)
        self.put(recovery / 'retry-1-1.json', {'id': 1})
        self.put(recovery / 'project.json', {'cues': json.loads((self.run / 'project.json').read_text())['cues'], 'smart_audit_snapshot': {'outcome': {'counts': {'total': 1, 'completed': 1, 'failed': 0}, 'routes': {'1': 'low'}}}})
        self.put(recovery / 'smart.json', json.loads((self.run / 'smart.json').read_text()))
        result = make_manifest(self.root, self.exe)
        self.assertEqual(result['gates']['provenance']['status'], 'pass')
        self.assertEqual(result['gates']['replay']['status'], 'pass')
        self.assertEqual(result['gates']['execution']['status'], 'pass')
        self.assertEqual(result['gates']['assessment']['status'], 'pending')
        merged_path = recovery / 'smart.json'
        merged = json.loads(merged_path.read_text())
        changed = json.loads(json.dumps(merged))
        changed['outcome']['counts'].update(total=2, completed=2)
        self.put(merged_path, changed)
        project_path = recovery / 'project.json'
        project = json.loads(project_path.read_text())
        altered_project = json.loads(json.dumps(project))
        altered_project['smart_audit_snapshot']['outcome']['counts'].update(total=2, completed=2)
        self.put(project_path, altered_project)
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['execution']['status'], 'fail')
        self.put(merged_path, merged)
        self.put(project_path, project)
        (recovery / 'retry-version.txt').write_text('wrong')
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['provenance']['status'], 'fail')
        (recovery / 'retry-version.txt').write_text(self.sha)
        (recovery / 'original' / 'identity.json').write_text('{}')
        result = make_manifest(self.root, self.exe)
        self.assertEqual(result['gates']['provenance']['status'], 'fail')
        self.assertEqual(result['gates']['replay']['status'], 'fail')
        (self.root / 'merge.exit').write_text('2')
        self.assertEqual(make_manifest(self.root, self.exe)['gates']['execution']['status'], 'fail')


if __name__ == '__main__':
    unittest.main()
