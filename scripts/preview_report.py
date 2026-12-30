"""Validate the two synthetic recordings and bind the output files to their run."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

SIZES = {"preview": "1200x760", "preview-small": "980x660"}
FILES = ["journey.log", *(f"{name}.{ext}" for name in SIZES for ext in ("png", "mp4", "gif"))]


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def check_order(log, size):
    start, end = (f"PREVIEW_RECORD {size} {state}" for state in ("start", "end"))
    _, found, rest = log.partition(start)
    recording, finished, after = rest.partition(end)
    require(found and finished and f"PREVIEW_CANCEL {size} finished" in after,
            f"{size} 缺少錄製或取消完成事件")
    ending = after.partition(f"PREVIEW_CANCEL {size} finished")[0]
    for event in ("PREVIEW_SMOKE collapsed", "PREVIEW_SMOKE layout 44 0 ",
                  "PREVIEW_SMOKE cancelling", "PREVIEW_SMOKE cancelled"):
        _, seen, ending = ending.partition(event)
        require(seen, f"{size} 收合、重新展開或取消順序異常：缺少 {event}")
    stopped = [line for line in ending.splitlines() if line.startswith("PREVIEW_SMOKE layout ")]
    require(stopped and all(line.startswith("PREVIEW_SMOKE layout 44 0 ") for line in stopped),
            f"{size} 取消後未保留第 44 句或仍在捲動")
    anchors = []
    for line in recording.splitlines():
        if not line.startswith("PREVIEW_SMOKE layout "):
            continue
        _, _, anchor, moving, x, y, w, h, *rows = line.split()
        if moving != "0":
            continue
        left, top, width, height = map(float, (x, y, w, h))
        gap = 4 if size == "980x660" else 8
        ids = []
        bottom = top - gap
        for row in rows:
            cue, rx, ry, rw, rh = map(float, row.split(":"))
            if ry >= top + height:
                continue  # The incoming cue is already laid out below the viewport.
            require(rx >= left and rx + rw <= left + width and ry + rh <= top + height
                    and ry - bottom >= gap and min(rw, rh) > 0, f"{size} 字幕超出預覽範圍或間隔不足")
            ids.append(int(cue))
            bottom = ry + rh
        current = int(anchor)
        require(current >= 4 and ids == list(range(current - 3, current + 1)),
                f"{size} 第 {current} 句前文錯誤：{ids}")
        if not anchors or anchors[-1] != current:
            anchors.append(current)
    require(len(anchors) >= 2 and anchors == list(range(anchors[0], anchors[-1] + 1)),
            f"{size} 字幕停滯、跳句或順序錯誤：{anchors}")


def check_inputs(folder):
    require(not folder.is_symlink(), "不接受連結目錄")
    for name in FILES + ["manifest.json"]:
        require(not (folder / name).is_symlink(), f"不接受連結檔案 {name}")
    log = (folder / "journey.log").read_text()
    for name, size in SIZES.items():
        run_id = subprocess.check_output([
            "ffprobe", "-v", "error", "-show_entries", "format_tags=comment",
            "-of", "default=nw=1:nk=1", folder / f"{name}.mp4"], text=True).strip()
        require(run_id == folder.parent.name, f"{name}.mp4 來自其他輪次")
        check_order(log, size)


def fingerprint(folder):
    result = {}
    for name in FILES:
        path = folder / name
        require(path.is_file() and not path.is_symlink() and path.stat().st_size, f"缺少有效的 {name}")
        with path.open("rb") as stream:
            digest = hashlib.sha256()
            for block in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(block)
            result[name] = digest.hexdigest()
    return {"run": folder.parent.name, "sha256": result}


def report(mode, folder):
    check_inputs(folder)
    if mode == "check":
        return
    manifest = folder / "manifest.json"
    data = fingerprint(folder)
    if mode == "verify":
        recorded = json.loads(manifest.read_text())
        require(all(recorded[key] == value for key, value in data.items()),
                "檔案內容或驗收輪次與 manifest.json 不符")
        return
    version = re.search(r'^version = "(.*?)"', Path("Cargo.toml").read_text(), re.M)[1]
    git = subprocess.run(["git", "rev-parse", "HEAD"], capture_output=True, text=True)
    data.update(version=version, commit=git.stdout.strip() if git.returncode == 0 else None)
    if data["commit"]:
        data["modified"] = bool(subprocess.check_output(["git", "status", "--porcelain", "--",
                                                        "src", "assets/crew", "scripts", "Cargo.*"]))
    with manifest.open("x") as stream:
        json.dump(data, stream, indent=2)
        stream.write("\n")


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("seal", "verify", "check"):
        raise SystemExit(2)
    try:
        report(sys.argv[1], Path(sys.argv[2]))
    except (ValueError, OSError, subprocess.CalledProcessError, KeyError) as error:
        raise SystemExit(str(error))
