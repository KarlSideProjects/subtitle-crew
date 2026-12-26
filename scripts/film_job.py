#!/usr/bin/env python3
"""Run one workspace job in a user systemd service."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import uuid
from urllib.parse import urlsplit

SCRIPT = str(Path(__file__).resolve())
ALLOWED = ('SUBTRANS_HYBRID', 'SUBTRANS_CMD', 'SUBTRANS_ENDPOINT')
PROGRESS = re.compile(r'(?:Scanned [0-9]+/[0-9]+|混合初翻處理 [0-9]+/[0-9]+|初譯 [0-9]+/[0-9]+|批次審校 [0-9]+/[0-9]+，失敗 [0-9]+|智慧審校 [0-9]+/[0-9]+，失敗或待跑 [0-9]+)')


def save(root, state):
    for name in (state['phase'] + '.status.json', 'status.json'):
        tmp = root / f'.{name}-{os.getpid()}'
        tmp.write_text(json.dumps(state, ensure_ascii=False) + '\n')
        os.replace(tmp, root / name)


def progress(root, state):
    try:
        with (root / state['log']).open('rb') as log:
            log.seek(state.get('log_offset', 0))
            latest = None
            for raw in log:
                line = raw.decode('utf-8', errors='replace').rstrip('\r\n')
                if PROGRESS.fullmatch(line):
                    latest = line
            return latest
    except FileNotFoundError:
        return None


def unit_for(root):
    return 'subtitle-film-' + hashlib.sha256(os.fsencode(root)).hexdigest()[:32]


def service(root, phase, run_id, command):
    os.umask(0o077)
    state = {'phase': phase, 'run_id': run_id, 'state': 'running', 'started_at': time.time(),
             'exit_code': None, 'reason': None, 'log': phase + '.log'}
    log_path = root / state['log']
    state['log_offset'] = log_path.stat().st_size if log_path.exists() else 0
    (root / (phase + '.exit')).unlink(missing_ok=True)
    save(root, state)
    env = {k: v for k, v in os.environ.items() if not k.startswith('SUBTRANS_') or k in ALLOWED}
    try:
        with open(root / state['log'], 'ab', buffering=0) as log:
            result = subprocess.run(command, env=env, stdout=log, stderr=subprocess.STDOUT)
        code = result.returncode
        reason = None if code == 0 else f'指令退出碼 {code}；詳見日誌'
    except OSError as exc:
        code, reason = 127, f'無法執行指令：{exc}'
    (root / (phase + '.exit')).write_text(f'{code}\n')
    state.update(state='completed' if code == 0 else 'failed', exit_code=code,
                 reason=reason, finished_at=time.time())
    save(root, state)
    return 0 if code == 0 else 1


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest='action', required=True)
    start = sub.add_parser('start')
    start.add_argument('--dir', required=True)
    start.add_argument('--phase', required=True)
    start.add_argument('command', nargs=argparse.REMAINDER)
    status = sub.add_parser('status')
    status.add_argument('--dir', required=True)
    status.add_argument('--phase')
    args = parser.parse_args()
    root = Path(args.dir).resolve()
    if args.action == 'status':
        try:
            if args.phase and not re.fullmatch(r'[A-Za-z0-9_-]+', args.phase):
                parser.error('無效的 --phase')
            latest = json.loads((root / 'status.json').read_text())
            if args.phase and latest['phase'] != args.phase:
                phase_file = root / (args.phase + '.status.json')
                if phase_file.exists():
                    state = json.loads(phase_file.read_text())
                else:
                    exit_text = (root / (args.phase + '.exit')).read_text().strip()
                    code = int(exit_text) if exit_text != 'unknown' else None
                    state = {'phase': args.phase, 'state': 'completed' if code == 0 else 'failed',
                             'exit_code': code, 'reason': None if code == 0 else '請查看該站日誌',
                             'log': args.phase + '.log'}
            else:
                state = latest
            if state['state'] == 'running' and state.get('run_id') == latest.get('run_id'):
                result = subprocess.run(['systemctl', '--user', 'show', unit_for(root),
                                         '--property=ActiveState', '--value'],
                                        text=True, capture_output=True)
                if result.returncode == 0 and result.stdout.strip() in ('inactive', 'failed'):
                    state = json.loads((root / 'status.json').read_text())
                if result.returncode == 0 and result.stdout.strip() in ('inactive', 'failed') and state['state'] == 'running':
                    state.update(state='failed', exit_code=None, reason='服務中斷，未回報退出碼', finished_at=time.time())
                    save(root, state)
                    (root / (state['phase'] + '.exit')).write_text('unknown\n')
            state['progress'] = progress(root, state)
            print(json.dumps(state, ensure_ascii=False))
            return 0
        except (OSError, ValueError, KeyError) as exc:
            print(f'無法讀取狀態：{exc}', file=sys.stderr)
            return 1
    command = args.command
    if command and command[0] == '--':
        command = command[1:]
    if not command or not re.fullmatch(r'[A-Za-z0-9_-]+', args.phase):
        parser.error('需要有效的 --phase 和 -- 後的指令')
    endpoint = os.environ.get('SUBTRANS_ENDPOINT', '')
    url = urlsplit(endpoint)
    if url.username or url.password or url.query or url.fragment:
        parser.error('SUBTRANS_ENDPOINT 不可包含憑證、查詢字串或片段')
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    if root.stat().st_mode & 0o077:
        parser.error('工作目錄必須只有本人可存取（chmod 700）')
    # Preserve status written by an older service before starting a later phase.
    try:
        previous = json.loads((root / 'status.json').read_text())
        if previous['state'] != 'running' and re.fullmatch(r'[A-Za-z0-9_-]+', previous['phase']):
            save(root, previous)
    except (OSError, ValueError, KeyError):
        pass
    unit = unit_for(root)
    run_id = uuid.uuid4().hex
    options = [f'--setenv={key}={os.environ[key]}' for key in ALLOWED if key in os.environ]
    try:
        result = subprocess.run(['systemd-run', '--user', '--collect', '--quiet', '--unit', unit,
                                 f'--working-directory={os.getcwd()}', *options, sys.executable, SCRIPT, '_service', str(root), args.phase, run_id,
                                 *command], text=True, capture_output=True)
    except OSError as exc:
        print(f'無法啟動 systemd-run：{exc}', file=sys.stderr)
        return 1
    if result.returncode:
        print(f'無法啟動工作（可能已有工作執行中）：{result.stderr.strip()}', file=sys.stderr)
        return 1
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        try:
            if json.loads((root / 'status.json').read_text()).get('run_id') == run_id:
                break
        except (OSError, ValueError):
            pass
        time.sleep(.05)
    else:
        print('服務已啟動，但未寫入狀態；請檢查 systemd 日誌', file=sys.stderr)
        return 1
    print(f'已啟動 {args.phase}')
    return 0


if __name__ == '__main__':
    if len(sys.argv) > 1 and sys.argv[1] == '_service':
        sys.exit(service(Path(sys.argv[2]), sys.argv[3], sys.argv[4], sys.argv[5:]))
    sys.exit(main())
