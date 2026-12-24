"""Compare all previously shared low scores in two complete episode scorecards."""

import csv
import sys
from pathlib import Path


def ReadScores(path : Path, version : str) -> list[list[str]]:
    with path.open(encoding="utf-8-sig", newline="") as stream:
        reader = csv.reader(stream)
        if next(reader, []) != f"編號 時間 英文 原版 {version} 主評原版 主評{version} AGY原版 AGY{version}".split():
            raise ValueError(path)
        rows = list(reader)
    if not rows or len(set(row[0] for row in rows if row)) != len(rows):
        raise ValueError(path)
    for row in rows:
        if len(row) != 9 or not all(row) or any(s not in ("0", "1", "2", "3", "4") for s in row[5:]):
            raise ValueError(path)
    return rows


def Compare(previous : Path, current : Path, output : Path) -> None:
    before = ReadScores(previous, "第九版")
    after = ReadScores(current, "第十版")
    if [r[:3] for r in before] != [r[:3] for r in after]:
        raise ValueError("兩份字幕的編號、時間或英文不一致")
    results = []
    for old, new in zip(before, after):
        if max(int(old[6]), int(old[8])) > 2:
            continue
        low = int(int(new[6]) <= 2) + int(int(new[8]) <= 2)
        results.append(old[:3] + [old[4], old[6], old[8], new[4], new[6], new[8],
                                  ("兩位均給至少三分", "一位仍給低分", "兩位仍給低分")[low]])
    with output.open("x", encoding="utf-8-sig", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow("編號 時間 英文 第九版 主評第九版 AGY第九版 第十版 主評第十版 AGY第十版 結果".split())
        writer.writerows(results)
    print(len(before), len(results))


if __name__ == "__main__":
    Compare(*map(Path, sys.argv[1:]))
