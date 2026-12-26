#!/usr/bin/env python3
"""彙整私有全片紀錄；不輸出字幕文字，也不修改來源。

用法：film_manifest.py RUN_DIR --executable FROZEN_EXECUTABLE
來源目錄須包含 run、translate.exit、review.exit、評讀、報表與語意檢查資料。只執行明確指定的可信任凍結執行檔。
"""
import argparse
from collections import Counter
import re
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load(path):
    return json.loads(path.read_text(encoding='utf-8'))


def timecode(ms):
    hours, ms = divmod(ms, 3600000)
    minutes, ms = divmod(ms, 60000)
    seconds, ms = divmod(ms, 1000)
    return f"{hours:02d}:{minutes:02d}:{seconds:02d},{ms:03d}"


def cue_time(cue):
    return f"{timecode(cue['start_ms'])} --> {timecode(cue['end_ms'])}"


def gate(ok, reason):
    return {'status': 'pass' if ok else 'fail', 'reason': reason}


def replay(executable, mode, directory):
    try:
        args = [str(executable.resolve()), mode, str(directory)]
        if mode == 'replay':
            args.append(str(directory / 'smart-requests.jsonl'))
        result = subprocess.run(args,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                timeout=600, check=False)
        return result.returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


def make_manifest(root, executable=None):
    root = Path(root)
    executable = Path(executable) if executable else Path(__file__).resolve().parent.parent / "target/debug/examples/smart_film"
    source_exe = retry_exe = executable
    first, recovery = root / 'run', root / 'recovery'
    gates = {}
    files = {}
    problems = []
    def read(name):
        path = root / name
        try:
            files[name] = digest(path)
            return load(path)
        except (OSError, ValueError):
            problems.append(name)
            return None
    identity = read('run/identity.json')
    review_id = read('run/review-identity.json')
    project = read('run/project.json')
    smart = read('run/smart.json')
    provenance = read('run/build-provenance.json')
    merged = read('recovery/project.json') if recovery.exists() else project
    merged_smart = read('recovery/smart.json') if recovery.exists() else smart
    chain_names = ['identity.json', 'review-identity.json', 'project.json', 'smart.json', 'smart-requests.jsonl']
    chain = recovery.exists()
    source_hash = retry_hash = ''
    try:
        for name in chain_names:
            files['run/' + name] = digest(first / name)
            files['recovery/original/' + name] = digest(recovery / 'original' / name)
            chain &= files['run/' + name] == files['recovery/original/' + name]
        for name in ['retry-version.txt', 'source-executable.sha256', 'source-replay.txt', 'retry-requests.jsonl']:
            files['recovery/' + name] = digest(recovery / name)
        retries = sorted(recovery.glob('retry-*-*.json'))
        for path in retries:
            files['recovery/' + path.name] = digest(path)
        source_hash, retry_hash = digest(source_exe), digest(retry_exe)
        chain &= bool(retries) and (recovery / 'source-executable.sha256').read_text().strip() == source_hash
        chain &= (recovery / 'retry-version.txt').read_text().strip() == retry_hash
        chain &= bytes(review_id['executable_hash']).hex() == source_hash
        chain &= bool((recovery / 'retry-requests.jsonl').read_bytes())
    except (OSError, ValueError, TypeError, KeyError):
        chain = False
    has_recovery = recovery.exists()
    if not has_recovery:
        try:
            source_hash = digest(executable)
            chain = bytes(review_id['executable_hash']).hex() == source_hash
        except (OSError, TypeError, KeyError, ValueError):
            chain = False
    gates['provenance'] = gate(chain, '來源快照、執行檔及補審紀錄核對')
    exits = {}
    for name in ('translate', 'review', 'merge'):
        try:
            raw = (root / (name + '.exit')).read_text().strip()
            exits[name] = int(raw)
            files[name + '.exit'] = digest(root / (name + '.exit'))
        except (OSError, ValueError):
            exits[name] = None
    counts = (smart or {}).get('outcome', {}).get('counts', {})
    merged_counts = ((merged_smart or {}).get('outcome') or {}).get('counts', {})
    try:
        snapshot = merged['smart_audit_snapshot']['outcome'] if has_recovery else smart['outcome']
        eligible = {str(c['id']) for c in merged['cues'] if not c['locked'] and c['translation'].strip()}
        merged_consistent = merged_smart['cues'] == merged['cues'] and merged_smart['outcome'] == snapshot and set(merged_smart['outcome']['routes']) == eligible
    except (KeyError, TypeError):
        merged_consistent = False
    complete = merged_consistent and exits['translate'] == 0 and (exits['merge'] == 0 if has_recovery else exits['review'] == 0) and merged_counts.get('failed') == 0 and merged_counts.get('completed') == merged_counts.get('total') and isinstance(merged_counts.get('total'), int) and merged_counts['total'] > 0 and merged_counts['total'] == len(eligible)
    gates['execution'] = gate(complete, '初翻與合併退出碼及補審後完成數；原始審校退出碼另列')
    events = (provenance or {}).get('events', [])
    live = [e for e in events if e.get('kind') == 'live']
    for phase in ('translate', 'review'):
        phase_events = [e for e in live if e.get('phase') == phase]
        if not phase_events or exits[phase] is None or (phase_events[-1].get('status') == 'completed') != (exits[phase] == 0) or phase_events[-1].get('status') not in ('completed', 'failed'):
            gates['execution'] = gate(False, '退出碼與實際事件缺失或不符')
    fields = ('executable_sha256', 'external_instructions_sha256', 'prompt_sources_sha256')
    same = (bool(live) and {'translate', 'review'} <= {e.get('phase') for e in live}
            and all(all(e.get(k) for k in fields) for e in live)
            and all(len({e[k] for e in live}) == 1 for k in fields)
            and live[0].get('executable_sha256') == source_hash == (provenance or {}).get('live_build')
            and (not has_recovery or chain and source_hash == retry_hash))
    gates['same_version'] = gate(same, '初翻、審校、補審均須有成功且相同版本的證據')
    try:
        cues = project['cues']; final = merged['cues']; base = identity['cues']
        keys = ('id', 'start_ms', 'end_ms', 'original', 'locked')
        structure = bool(cues) and len(cues) == len(base) == len(final) and len({c['id'] for c in cues}) == len(cues) and all(all(a[k] == b[k] == c[k] for k in keys) for a, b, c in zip(base, cues, final)) and smart['cues'] == cues
    except (TypeError, KeyError):
        structure = False
        final = []
    gates['structure'] = gate(structure, '原文、時間軸、鎖定與順序')
    differences = []
    assessment = read('assessment.json')
    by_id = {}
    try:
        rows = assessment['rows']
        by_id = {str(c['id']): c for c in final}
        assessment_ids = [str(row['id']) for row in rows]
        assessment_ok = bool(by_id) and assessment_ids == [str(c['id']) for c in final] and all(row['original'] == by_id[str(row['id'])]['original'] and row['time'] == cue_time(by_id[str(row['id'])]) for row in rows)
        for row in rows:
            cue = by_id.get(str(row['id']))
            if cue and row['translation'] != cue['translation']:
                differences.append(str(row['id']))
    except (TypeError, KeyError):
        assessment_ok = False
    for i in (1, 2, 3):
        sample = read(f'assessment-{i}.json')
        report = read(f'report{i}/report.json')
        try:
            draft = root / f'report{i}/draft.srt'
            files[f'report{i}/draft.srt'] = digest(draft)
            text = draft.read_text(encoding='utf-8-sig').replace('\r\n', '\n').strip()
            blocks = re.split(r'\n\s*\n', text)
            pieces = [block.split('\n', 2) for block in blocks]
            if any(len(piece) != 3 or '-->' not in piece[1] for piece in pieces):
                raise ValueError('invalid srt')
            draft_ids = [piece[0] for piece in pieces]
            draft_text = {piece[0]: piece[2] for piece in pieces}
            sample_rows = sample['rows']
            sample_ids = [str(row['id']) for row in sample_rows]
            assessment_ok &= all(draft_text.get(str(row['id'])) == row['translation'] and row['original'] == by_id[str(row['id'])]['original'] and row['time'] == cue_time(by_id[str(row['id'])]) for row in sample_rows)
            assessment_ok &= all(piece[0] in by_id and piece[1] == cue_time(by_id[piece[0]]) and bool(piece[2].strip()) for piece in pieces)
            if i == 1:
                differences = [id_ for id_ in draft_ids if id_ in by_id and draft_text[id_] != by_id[id_]['translation']]
            assessment_ok &= bool(report) and len(draft_ids) == len(set(draft_ids)) and len(sample_ids) == len(set(sample_ids)) and draft_ids == sample_ids == [str(c['id']) for c in final]
        except (OSError, TypeError, KeyError, ValueError):
            assessment_ok = False
    grades = dict(sorted(Counter(str(row.get('grade', '缺少')) for row in (assessment or {}).get('rows', [])).items()))
    gates['assessment'] = {'status': 'pending' if assessment_ok else 'fail', 'reason': '逐條評讀資料覆蓋核對；品質與人工核准須另行確認'}
    semantic_ok = True
    warning_count = 0
    for i in (1, 2, 3):
        warnings = read(f'semantic{i}.json')
        try:
            name = f'semantic{i}.exit'
            code = int((root / name).read_text().strip())
            files[name] = digest(root / name)
            if not isinstance(warnings, list) or code not in (0, 2) or (code == 0) != (len(warnings) == 0):
                semantic_ok = False
            else:
                if i == 1:
                    warning_count = len(warnings)
        except (OSError, ValueError, TypeError):
            semantic_ok = False
    gates['semantic_warnings'] = {'status': ('fail' if not semantic_ok else 'warning' if warning_count else 'pass'), 'reason': f'三次確定性檢查，警示 {warning_count} 項；退出碼或證據不符亦失敗'}
    gates['final_review'] = {'status': 'pending', 'reason': '未驗證人工終審簽核及其譯文綁定'}
    groups = [
        ['assessment.json'] + [f'assessment-{i}.json' for i in (1, 2, 3)],
        [f'report{i}/report.json' for i in (1, 2, 3)],
        [f'report{i}/draft.srt' for i in (1, 2, 3)],
        [f'semantic{i}.json' for i in (1, 2, 3)],
    ]
    repeatable = all(all(n in files for n in group) and len({files[n] for n in group}) == 1 for group in groups)
    gates['repeatability'] = gate(repeatable, '三次評讀、報表、草稿及語意檢查雜湊比對')
    replay_ok = False
    if gates['provenance']['status'] == 'pass':
        with tempfile.TemporaryDirectory(prefix='film-replay-') as tmp:
            work = Path(tmp) / 'work'
            shutil.copytree(recovery if has_recovery else first, work)
            replay_ok = replay(executable, 'retry-replay' if has_recovery else 'replay', work)
    gates['replay'] = gate(replay_ok, '在暫存副本執行來源與補審離線重播')
    return {'files': dict(sorted(files.items())), 'missing_or_invalid': sorted(problems),
            'exit_codes': exits, 'live_events': [{k: e.get(k) for k in ('phase', 'status', 'executable_sha256')} for e in live], 'original_counts': counts, 'recovered_counts': merged_counts,
            'assessment_grades': grades, 'semantic_warning_count': warning_count,
            'project_draft_difference_ids': sorted(differences, key=lambda x: (len(x), x)),
            'gates': gates}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('run_dir')
    parser.add_argument('--executable', required=True, help='可信任的凍結執行檔')
    args = parser.parse_args()
    result = make_manifest(args.run_dir, args.executable)
    print(json.dumps(result, ensure_ascii=False, sort_keys=True, indent=2))
    statuses = {g['status'] for g in result['gates'].values()}
    return 1 if 'fail' in statuses else 2 if statuses & {'warning', 'pending'} else 0


if __name__ == '__main__':
    sys.exit(main())
