#!/usr/bin/env python3
"""98% 數學門檻；JSON 範例：{"ids":[1,2],"rows":[{"id":1,"score":4}],"frozen":true,"disputes_resolved":true}。"""
import argparse
import json
from pathlib import Path

def evaluate(ids, rows, frozen, disputes_resolved):
    """只判斷已鎖定成績是否仍可能達到固定母體的分數門檻。"""
    if frozen is not True or disputes_resolved is not True:
        raise ValueError('必須鎖定資料並解決爭議')
    if (not isinstance(ids, list) or not ids
            or any(type(i) is not int or i <= 0 for i in ids)
            or len(set(ids)) != len(ids)):
        raise ValueError('母體編號無效')
    if not isinstance(rows, list):
        raise ValueError('成績列無效')
    known = set(ids)
    seen = set()
    loss = 0
    for row in rows:
        if (not isinstance(row, dict) or type(row.get('id')) is not int
                or row['id'] not in known or row['id'] in seen
                or type(row.get('score')) is not int or not 0 <= row['score'] <= 4):
            raise ValueError('成績列無效')
        seen.add(row['id'])
        loss += 4 - row['score']
    n = len(ids)
    if 25 * loss > 2 * n:
        status = 'impossible_98'
    elif len(seen) == n:
        status = 'score_floor_met'
    else:
        status = 'continue'
    return {'status': status, 'maximum_points': 4*n-loss, 'read': len(seen), 'remaining': n-len(seen), 'loss': loss}



def edit_ceiling(ids, rows, frozen, disputes_resolved, changed_ids):
    """Estimate a single film's best possible score if every changed cue scores four."""
    baseline = evaluate(ids, rows, frozen, disputes_resolved)
    if baseline['remaining'] != 0:
        raise ValueError('必須提供完整母體分數')
    known = set(ids)
    if (not isinstance(changed_ids, list)
            or any(type(cue_id) is not int or cue_id not in known for cue_id in changed_ids)
            or len(set(changed_ids)) != len(changed_ids)):
        raise ValueError('修改編號無效')
    scores = {row['id']: row['score'] for row in rows}
    baseline_points = sum(scores.values())
    maximum_points = baseline_points + sum(4-scores[cue_id] for cue_id in changed_ids)
    required_points = (98*4*len(ids)+99)//100
    shortfall = max(0, required_points-maximum_points)
    return {'baseline_points': baseline_points, 'changed_count': len(changed_ids),
            'maximum_points': maximum_points, 'required_points': required_points,
            'shortfall': shortfall,
            'status': 'insufficient_coverage' if shortfall else 'needs_blind_review'}


def expansion_decision(films):
    """判斷是否值得擴大測試；expand 不代表通過或更換預設。

    每片包含 film、count、baseline、candidate、baseline_low、
    candidate_low 和 regressions；總分以每題滿分 4 分計。
    """
    if not isinstance(films, list) or len(films) != 3:
        raise ValueError('必須提供三片')
    names = set()
    counts = set()
    for film in films:
        if not isinstance(film, dict):
            raise ValueError('片段資料無效')
        name = film.get('film')
        count = film.get('count')
        if not isinstance(name, str) or not name.strip() or name in names:
            raise ValueError('片名無效或重複')
        if type(count) is not int or count <= 0:
            raise ValueError('題數無效')
        names.add(name)
        counts.add(count)
        for key in ('baseline', 'candidate', 'baseline_low', 'candidate_low', 'regressions'):
            value = film.get(key)
            limit = 4 * count if key in ('baseline', 'candidate') else count
            if type(value) is not int or not 0 <= value <= limit:
                raise ValueError('分數或筆數無效')
    if len(counts) != 1:
        raise ValueError('三片題數必須相同')
    return 'expand' if all(f['candidate'] > f['baseline']
                           and f['candidate_low'] <= f['baseline_low']
                           and f['regressions'] == 0 for f in films) else 'hold'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input', help='JSON 路徑')
    parser.add_argument('--edit-ceiling', action='store_true', help='計算修改覆蓋的理論上限')
    args = parser.parse_args()
    payload = json.loads(Path(args.input).read_text(encoding='utf-8'))
    result = (edit_ceiling(payload['ids'], payload['rows'], payload['frozen'], payload['disputes_resolved'], payload['changed_ids']) if args.edit_ceiling
              else evaluate(payload['ids'], payload['rows'], payload['frozen'], payload['disputes_resolved']))
    print(json.dumps(result, ensure_ascii=False))


if __name__ == '__main__':
    main()
