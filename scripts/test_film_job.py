import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

SCRIPT = Path(__file__).with_name('film_job.py').resolve()
spec = importlib.util.spec_from_file_location('film_job', SCRIPT)
film_job = importlib.util.module_from_spec(spec)
spec.loader.exec_module(film_job)


class OfflineTests(unittest.TestCase):
    def test_progress_whitelist_and_private_text(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            log = root / 'scan.log'
            lines = ['Scanned 32/2020', '混合初翻處理 96/2020', '初譯 0/2020',
                     '批次審校 14/2018，失敗 0', '智慧審校 1987/2020，失敗或待跑 33']
            state = {'log': 'scan.log'}
            for line in lines:
                log.write_text(line + '\n秘密字幕 Scanned 33/2020\n' + line + ' 秘密字幕\n')
                self.assertEqual(film_job.progress(root, state), line)
            log.write_text('秘密字幕\nScanned 2/3 秘密字幕\n')
            self.assertIsNone(film_job.progress(root, state))
            log.write_text('Scanned 1/2\n初譯 3/4\n')
            state['log_offset'] = len('Scanned 1/2\n'.encode())
            self.assertEqual(film_job.progress(root, state), '初譯 3/4')

    def test_phase_history_without_systemd(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            film_job.save(root, {'phase': 'scan', 'state': 'completed', 'log': 'scan.log'})
            film_job.save(root, {'phase': 'review', 'state': 'completed', 'log': 'review.log'})
            result = subprocess.run([sys.executable, str(SCRIPT), 'status', '--dir', directory,
                                     '--phase', 'scan'], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads(result.stdout)['phase'], 'scan')
            (root / 'scan.status.json').unlink()
            (root / 'scan.exit').write_text('0\n')
            result = subprocess.run([sys.executable, str(SCRIPT), 'status', '--dir', directory,
                                     '--phase', 'scan'], capture_output=True, text=True)
            self.assertEqual(json.loads(result.stdout)['state'], 'completed')


class FilmJobTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        try:
            result = subprocess.run(['systemctl', '--user', 'show', '--property=Version'],
                                    capture_output=True)
        except OSError:
            raise unittest.SkipTest('user systemd 不可用')
        if result.returncode:
            raise unittest.SkipTest('user systemd 不可用')

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name

    def tearDown(self):
        self.tmp.cleanup()

    def call(self, *args, env=None):
        return subprocess.run([sys.executable, str(SCRIPT), *args], capture_output=True, text=True, env=env)

    def start(self, phase, code, env=None):
        return self.call('start', '--dir', self.root, '--phase', phase, '--', sys.executable, '-c', code, env=env)

    def wait(self, phase):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            result = self.call('status', '--dir', self.root)
            if result.returncode == 0:
                state = json.loads(result.stdout)
                if state['phase'] == phase and state['state'] in ('completed', 'failed'):
                    return state
            time.sleep(.05)
        self.fail('背景工作逾時')

    def test_job_survives_controller_exit(self):
        env = dict(os.environ, SUBTRANS_HYBRID='1', SUBTRANS_SECRET='do-not-copy')
        result = self.start('scan', "import os,time; time.sleep(.5); print(os.getenv('SUBTRANS_HYBRID'), os.getenv('SUBTRANS_SECRET'))", env)
        self.assertEqual(result.returncode, 0, result.stderr)
        state = self.wait('scan')
        self.assertEqual(state['exit_code'], 0)
        self.assertIn('1 None', (Path(self.root) / 'scan.log').read_text())
        self.assertEqual((Path(self.root) / 'scan.exit').read_text(), '0\n')
        self.assertNotIn('do-not-copy', (Path(self.root) / 'status.json').read_text())

    def test_duplicate_and_sequential_phases(self):
        self.assertEqual(self.start('translate', 'import time; time.sleep(1)').returncode, 0)
        self.assertNotEqual(self.start('review', 'pass').returncode, 0)
        self.wait('translate')
        deadline = time.monotonic() + 5
        while True:
            result = self.start('review', 'raise SystemExit(3)')
            if result.returncode == 0 or time.monotonic() > deadline:
                break
            time.sleep(.05)
        self.assertEqual(result.returncode, 0, result.stderr)
        state = self.wait('review')
        self.assertEqual(state['state'], 'failed')
        self.assertEqual(state['exit_code'], 3)
        self.assertEqual((Path(self.root) / 'review.exit').read_text(), '3\n')

    def test_working_directory_and_interrupted_service(self):
        marker = Path(self.root) / 'cwd'
        result = self.start('scan', f"from pathlib import Path; Path({str(marker)!r}).write_text(str(Path.cwd()))")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.wait('scan')
        self.assertEqual(marker.read_text(), os.getcwd())
        deadline = time.monotonic() + 5
        while True:
            result = self.start('translate', 'import time; time.sleep(30)')
            if result.returncode == 0 or time.monotonic() > deadline:
                break
            time.sleep(.05)
        self.assertEqual(result.returncode, 0, result.stderr)
        unit = 'subtitle-film-' + hashlib.sha256(os.fsencode(Path(self.root).resolve())).hexdigest()[:32]
        subprocess.run(['systemctl', '--user', 'stop', unit], check=True)
        state = self.wait('translate')
        self.assertEqual(state['state'], 'failed')
        self.assertIsNone(state['exit_code'])
        self.assertEqual((Path(self.root) / 'translate.exit').read_text(), 'unknown\n')
        self.assertIsNone(state['progress'])

    def test_rejects_endpoint_credentials(self):
        env = dict(os.environ, SUBTRANS_ENDPOINT='https://user:secret@example.test')
        result = self.start('scan', 'pass', env)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn('secret', result.stderr)


if __name__ == '__main__':
    unittest.main()
