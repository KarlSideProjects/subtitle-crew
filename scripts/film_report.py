#!/usr/bin/env python3
"""將私有終審資料整理成逐條與待確認報告。"""
import csv
import json
import os
from pathlib import Path
import sys
import tempfile

HEADERS = ['編號', '時間', '風險分流', '評讀結果', '評讀狀態', '匯出草稿（評讀版）', '專案原譯', '譯文一致性', '原文', '評語', '評讀提示', '評讀候選', '規則檢查', '預檢', '提案原譯', '提案譯文']


def index_unique(rows, label):
    result = {}
    for row in rows:
        key = row['id']
        if type(key) is not int or key <= 0 or key in result:
            raise ValueError(f'{label} 編號無效或重複：{key}')
        result[key] = row
    return result


def safe(value):
    text = str(value if value is not None else '')
    if text.lstrip(' \t\r\n').startswith(('=', '+', '-', '@')) or text.startswith(('\t', '\r', '\n')):
        return "'" + text
    return text


def write_report(path, rows):
    fd, name = tempfile.mkstemp(prefix='.film-report-', dir=path.parent)
    try:
        with os.fdopen(fd, 'w', encoding='utf-8-sig', newline='') as out:
            writer = csv.writer(out, delimiter='\t')
            writer.writerow(HEADERS)
            writer.writerows([[safe(value) for value in row] for row in rows])
        os.replace(name, path)
    finally:
        if os.path.exists(name):
            os.unlink(name)


def generate(root):
    def load(path):
        return json.loads(path.read_text(encoding='utf-8'))
    assessment = load(root / 'assessment.json')['rows']
    smart_path = root / 'recovery/smart.json'
    if not smart_path.exists():
        smart_path = root / 'run/smart.json'
    smart = load(smart_path)
    findings = load(root / 'report1/report.json')['findings']
    assessed = index_unique(assessment, '評讀')
    cues = index_unique(smart['cues'], '專案')
    if assessed.keys() != cues.keys():
        raise ValueError('評讀與專案編號不一致')
    outcome = smart['outcome']
    proposals = index_unique(outcome.get('proposals', []), '提案')
    routes = outcome.get('routes', {})
    prechecks = outcome.get('prechecks', {})
    ids = set(assessed)
    if (set(proposals) - ids or {int(k) for k in routes} - ids
            or {int(k) for k in prechecks} - ids
            or {f['id'] for f in findings} - ids - {0}):
        raise ValueError('規則、分流或提案包含未知編號')
    by_id = {}
    for finding in findings:
        by_id.setdefault(finding['id'], []).append(f"{finding['code']}：{finding['detail']}")
    all_rows, pending = [], []
    for row in assessment:
        key = row['id']
        cue = cues[key]
        if row['original'] != cue['original']:
            raise ValueError(f'原文不一致：{key}')
        proposal = proposals.get(key, {})
        checks = prechecks.get(str(key), [])
        rules = '；'.join(by_id.get(key, []))
        precheck = '；'.join(f"{item['code']}：{item['detail']}" for item in checks)
        differs = row['translation'] != cue['translation']
        record = [key, row['time'], routes.get(str(key), ''), row['grade'], row['status'], row['translation'], cue['translation'], '不同' if differs else '一致', row['original'], row['note'], row['hint'], row['candidate'], rules, precheck, proposal.get('old', ''), proposal.get('translation', '')]
        all_rows.append(record)
        if row['grade'] != '可用':
            pending.append(record)
    write_report(root / '繁中逐條驗證.tsv', all_rows)
    write_report(root / '待確認.tsv', pending)


if __name__ == '__main__':
    if len(sys.argv) != 2:
        sys.exit('用法：python3 scripts/film_report.py ROOT')
    try:
        generate(Path(sys.argv[1]))
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(f'無法產生報告：{error}')
