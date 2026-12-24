#!/usr/bin/env python3
"""離線評測前檢查、同輪排行及執行守衛。"""
import argparse
import importlib.util
import hashlib
import json
import math
from pathlib import Path
import re
import subprocess
import sys
import time

GATE = Path(__file__).resolve().parents[1] / '.agents/skills/subtitle-crew-dev/scripts/gate27.py'
spec = importlib.util.spec_from_file_location('gate27', GATE)
if spec is None or spec.loader is None:
    raise RuntimeError('找不到 gate27')
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)


def load(path):
    return json.loads(Path(path).read_text(encoding='utf-8'))


def preflight(path, sample=None):
    text = Path(path).read_text(encoding='utf-8-sig').replace('\r\n', '\n').replace('\r', '\n').strip()
    blocks = re.split(r'\n\s*\n', text) if text else []
    cues = {}
    errors = []
    pattern = re.compile(r'^(\d{2,}):(\d{2}):(\d{2}),(\d{3}) --> (\d{2,}):(\d{2}):(\d{2}),(\d{3})$')
    for block in blocks:
        lines = block.split('\n')
        if len(lines) < 3 or not lines[0].isdigit() or not (match := pattern.fullmatch(lines[1])):
            errors.append('格式錯誤')
            continue
        cue_id = int(lines[0])
        parts = list(map(int, match.groups()))
        start = ((parts[0]*60+parts[1])*60+parts[2])*1000+parts[3]
        end = ((parts[4]*60+parts[5])*60+parts[6])*1000+parts[7]
        if cue_id <= 0 or cue_id in cues or parts[1] >= 60 or parts[2] >= 60 or parts[5] >= 60 or parts[6] >= 60 or start >= end:
            errors.append('編號或時間錯誤')
        cues[cue_id] = '\n'.join(lines[2:])
    ids = sample['ids'] if sample is not None else list(cues)
    if not isinstance(ids, list) or not ids or any(type(i) is not int or i <= 0 for i in ids) or len(set(ids)) != len(ids):
        raise ValueError('樣本編號無效')
    if list(cues) != sorted(cues):
        errors.append('編號順序錯誤')
    missing = [i for i in ids if i not in cues or not cues[i].strip() or re.fullmatch(r'[?？\s]+', cues[i])]
    absent = [i for i in ids if i not in cues]
    if absent:
        errors.append('樣本編號缺失')
    n = len(ids)
    result = {'count': n, 'defective_ids': missing, 'errors': errors,
              'conditional_zero_maximum_points': 4*(n-len(missing)),
              'conditional_zero_98_possible': 25*4*len(missing) <= 2*n,
              'conditional_zero_joint_low_possible': len(missing)*200 <= n,
              'joint_low_limit': n//200}
    if sample is not None and 'reviews' in sample:
        reviews = sample['reviews']
        if not isinstance(reviews, list) or len(reviews) != 2:
            raise ValueError('須提供兩位評審')
        result['gates'] = [gate.evaluate(ids, rows, sample.get('frozen'), sample.get('disputes_resolved')) for rows in reviews]
        maps = [{r['id']: r['score'] for r in rows} for rows in reviews]
        common = maps[0].keys() & maps[1].keys()
        low = sum(maps[0][i] <= 2 and maps[1][i] <= 2 for i in common)
        result['joint_low'] = {'confirmed': low, 'paired_reviewed': len(common), 'unpaired_or_unreviewed': n-len(common), 'possible': low*200 <= n}
    return result


def rank(data):
    required = ('git', 'model_parameters', 'prompt_hash', 'source_hash', 'glossary_hash', 'sample_hash', 'review_rules', 'elapsed_seconds', 'budget')
    runs = data['runs']
    if not isinstance(runs, list) or not runs:
        raise ValueError('缺少紀錄')
    for run in runs:
        if any(key not in run or run[key] in (None, '', {}) for key in required):
            raise ValueError('紀錄缺少必要中繼資料')
        if not all(key in run and run[key] for key in ('name', 'round', 'task', 'reviewers', 'films')):
            raise ValueError('紀錄缺少比較欄位')
        if (not isinstance(run['reviewers'], list) or len(run['reviewers']) != 2
                or any(not isinstance(v, str) or not v for v in run['reviewers'])
                or run['reviewers'][0] == run['reviewers'][1]):
            raise ValueError('必須指定兩位不同評審')
        if any(not isinstance(run[k], str) or not re.fullmatch(r'[0-9a-fA-F]{64}', run[k])
               for k in ('prompt_hash', 'source_hash', 'glossary_hash', 'sample_hash')):
            raise ValueError('提示、原文與詞表必須提供 SHA-256')
        if not isinstance(run['git'], str) or not re.fullmatch(r'[0-9a-fA-F]{7,64}', run['git']):
            raise ValueError('git 版本無效')
        if not isinstance(run['model_parameters'], dict) or not isinstance(run['model_parameters'].get('model'), str) or not run['model_parameters']['model'].strip():
            raise ValueError('模型參數缺少模型名稱')
        if type(run['budget']) not in (int, float) or not math.isfinite(run['budget']) or run['budget'] <= 0:
            raise ValueError('預算無效')
        if type(run['elapsed_seconds']) not in (int, float) or not math.isfinite(run['elapsed_seconds']) or run['elapsed_seconds'] < 0:
            raise ValueError('耗時無效')
    key = lambda r: (r['round'], r['task'], tuple(r['reviewers']), r['review_rules'], r['source_hash'], r['glossary_hash'], r['sample_hash'])
    if any(key(r) != key(runs[0]) for r in runs):
        raise ValueError('不同輪、題組、評審或規則不可混排')
    baseline = next((r for r in runs if r['name'] == data['baseline']), None)
    if baseline is None:
        raise ValueError('缺少基準')
    counts = data['films']
    if not isinstance(counts, dict) or any(type(n) is not int or n <= 0 for n in counts.values()):
        raise ValueError('各片題數無效')
    expected = set(counts)
    if len(expected) != 3 or len({r['name'] for r in runs}) != len(runs):
        raise ValueError('必須指定三片')
    def scores(run):
        films = run['films']
        if type(run.get('complete')) is not bool:
            raise ValueError('須明確指定完成旗標')
        if not run['complete']:
            return None
        if set(films) != expected:
            raise ValueError('完成紀錄缺片')
        result = []
        for name in sorted(expected):
            values = films[name]
            if not isinstance(values, list) or len(values) != 2 or any(type(v) is not int or not 0 <= v <= 4*counts[name] for v in values):
                raise ValueError('各片必須有兩位評審分數')
            result.append(values)
        return result
    base = scores(baseline)
    if base is None:
        raise ValueError('基準未完成')
    result = []
    for run in runs:
        values = scores(run)
        result.append({'name': run['name'], 'complete': values is not None,
                       'total': sum(map(sum, values)) if values is not None else None,
                       'combined_percent': 100*sum(map(sum, values))/(8*sum(counts.values())) if values is not None else None,
                       'strict_win': values is not None and all(a > b for row, ref in zip(values, base) for a, b in zip(row, ref))})
    return sorted(result, key=lambda r: (r['total'] is not None, r['total'] or 0), reverse=True)


def historical_rank(path):
    expected = Path(__file__).resolve().parents[1] / 'benchmarks/history.json'
    if Path(path).resolve() != expected or hashlib.sha256(expected.read_bytes()).hexdigest() != 'e3830c67d21cf1a8fccf428c194dc44cee3242c3603228e45c05f3a37180da44':
        raise ValueError('歷史資料不符凍結版本')
    films = load(expected)['films']
    count = 1444 + 1965 + 2620
    rows = []
    for index in range(3):
        primary = sum(f['primary'][index] for f in films.values())
        agy = sum(f['agy'][index] for f in films.values())
        rows.append({'name': ['原版 llm-subtrans', 'Studio 無片介', 'Studio 有片介'][index], 'historical_position': index + 1, 'primary': primary, 'agy': agy,
                     'primary_percent': 100*primary/(4*count), 'agy_percent': 100*agy/(4*count),
                     'joint_low': sum(f['joint_low'][index] for f in films.values()), 'total': primary+agy,
                     'combined_percent': 100*(primary+agy)/(8*count),
                     'strict_win': all(f[reviewer][index] > f[reviewer][0] for f in films.values() for reviewer in ('primary', 'agy'))})
    return {'notice': '歷史同輪彙總；未記錄的欄位未知，不可與新紀錄混排。', 'count': count,
            'ranking': sorted(rows, key=lambda row: row['total'], reverse=True)}


def guard(state):
    for key in ('budget_limit', 'budget_used', 'direction', 'history', 'new_obvious_regressions', 'gate'):
        if key not in state:
            raise ValueError('守衛資料不完整')
    limit, used = state['budget_limit'], state['budget_used']
    if type(limit) not in (int, float) or type(used) not in (int, float) or not math.isfinite(limit) or not math.isfinite(used) or limit <= 0 or used < 0:
        raise ValueError('預算無效')
    if type(state['new_obvious_regressions']) is not int or state['new_obvious_regressions'] < 0:
        raise ValueError('退步或可達性資料無效')
    history = state['history']
    if not isinstance(state['direction'], str) or not state['direction'] or not isinstance(history, list) or any(not isinstance(x, dict) or not isinstance(x.get('direction'), str) or type(x.get('improved')) is not bool for x in history):
        raise ValueError('歷史資料無效')
    consecutive = 0
    for item in reversed(history):
        if item['direction'] != state['direction'] or item['improved']:
            break
        consecutive += 1
    reasons = []
    if used >= limit: reasons.append('budget_exhausted')
    if consecutive >= 3: reasons.append('three_rounds_without_improvement')
    if state['new_obvious_regressions']: reasons.append('new_obvious_regression')
    frozen = state['gate']
    ids, reviews = frozen['ids'], frozen['reviews']
    if not isinstance(reviews, list) or len(reviews) != 2:
        raise ValueError('門檻須提供兩位評審')
    gates = [gate.evaluate(ids, rows, frozen.get('frozen'), frozen.get('disputes_resolved')) for rows in reviews]
    scores = [{row['id']: row['score'] for row in rows} for rows in reviews]
    paired = scores[0].keys() & scores[1].keys()
    low = sum(scores[0][i] <= 2 and scores[1][i] <= 2 for i in paired)
    if any(g['status'] == 'impossible_98' for g in gates) or low*200 > len(ids):
        reasons.append('mathematically_impossible')
    return reasons


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='action', required=True)
    p = sub.add_parser('preflight'); p.add_argument('srt'); p.add_argument('--sample')
    p = sub.add_parser('rank'); p.add_argument('records')
    p = sub.add_parser('guard'); p.add_argument('state'); p.add_argument('command', nargs=argparse.REMAINDER)
    args = parser.parse_args()
    try:
        if args.action == 'preflight':
            result = preflight(args.srt, load(args.sample) if args.sample else None)
        elif args.action == 'rank':
            historical = Path(__file__).resolve().parents[1] / 'benchmarks/history.json'
            result = historical_rank(args.records) if Path(args.records).resolve() == historical else rank(load(args.records))
        else:
            reasons = guard(load(args.state))
            command = args.command[1:] if args.command and args.command[0] == '--' else args.command
            if not command: raise ValueError('缺少要執行的命令')
            print(json.dumps({'blocked': bool(reasons), 'reasons': reasons}, ensure_ascii=False), flush=True)
            if reasons:
                return 2
            started = time.monotonic()
            completed = subprocess.run(command, check=False)
            print(json.dumps({'returncode': completed.returncode, 'elapsed_seconds': time.monotonic()-started}), flush=True)
            return completed.returncode
        print(json.dumps(result, ensure_ascii=False))
        return 2 if args.action == 'preflight' and result['errors'] else 0
    except (ValueError, KeyError, TypeError, AttributeError, OSError, json.JSONDecodeError) as error:
        print(json.dumps({'error': str(error)}, ensure_ascii=False), file=sys.stderr)
        return 2


if __name__ == '__main__':
    sys.exit(main())
