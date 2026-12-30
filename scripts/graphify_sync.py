"""Coalesce Git events and publish only a verified, current local graph."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from graphify_build import sources

ROOT = Path(__file__).resolve().parents[1]
DELAY = 30


def snapshot(root, previous):
    files = {}
    for name in sources(root):
        path = root / name
        stat = path.stat()
        stamp = [stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns]
        old = previous.get(name)
        if old and old[0] == stamp:
            files[name] = old
            continue
        data = path.read_bytes()
        # Only skip unambiguous Rust trivia. Keep strings, calls and doc comments.
        if path.suffix == ".rs":
            data = re.sub(rb"(?m)^[ \t]*(?://(?![/!])[^\n]*)?\r?\n", b"", data)
            data = re.sub(rb"(?m)^[ \t]+|[ \t]+$", b"", data)
            if path.name.startswith("gui_"):
                data = re.sub(rb'(?m)^\.child\("[^"\\\n]*"\)', b'.child("")', data)
        files[name] = [stamp, hashlib.sha256(data).hexdigest()]
    return files


def changed(before, after):
    return {p for p in before.keys() | after.keys()
            if before.get(p, [None, None])[1] != after.get(p, [None, None])[1]}


def validate(folder):
    graph = json.loads((folder / "graph.json").read_text())
    ids = {n["id"] for n in graph["nodes"]}
    if not ids or len(ids) != len(graph["nodes"]) or not graph["links"] or any(
        e[k] not in ids for e in graph["links"] for k in ("source", "target")
    ):
        raise ValueError("Graphify 節點或連線不完整")
    html = (folder / "graph.html").read_text()
    if not (folder / "GRAPH_REPORT.md").stat().st_size or "vis.Network" not in html or re.search(
        r'<script\b[^>]*\bsrc=', html, re.I
    ):
        raise ValueError("Graphify 缺少報告或離線圖")


def publish(stage, out):
    backup = stage.parent / "backup"
    backup.mkdir()
    done = []
    try:
        for src in sorted(stage.iterdir(), key=lambda p: p.name == ".sync-state.json"):
            dst = out / src.name
            if dst.exists():
                os.link(dst, backup / src.name)
            src.replace(dst)
            done.append(dst)
    except Exception:
        for dst in reversed(done):
            old = backup / dst.name
            if old.exists():
                old.replace(dst)
            else:
                dst.unlink()
        raise


def rebuild(root, stage):
    python = root / "target/graphify-venv/bin/python"
    subprocess.run([python, "-I", "-B", __file__, "--build", stage], cwd=root, check=True,
                   env={k: v for k, v in os.environ.items() if not k.startswith("GRAPHIFY_")})


def sync(root, force=False, reviewed=False):
    out = root / "graphify-out"
    out.mkdir(exist_ok=True)
    with (root / "target/graphify.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        state = out / ".sync-state.json"
        last = json.loads(state.read_text()) if state.exists() else {}
        files = snapshot(root, last.get("files", {}))
        delta = changed(last.get("files", {}), files)
        pending = set(last.get("pending", []))
        pending.update(p for p in delta if p.endswith((".md", ".svg")))
        if reviewed:
            if delta:
                raise ValueError("檔案有異動，請先同步並重新核對語意")
            pending.clear()
        needed = force or delta or not all((out / p).is_file() for p in
                                          ("graph.json", "graph.html", "GRAPH_REPORT.md"))
        with tempfile.TemporaryDirectory(dir=root / "target") as tmp:
            stage = Path(tmp) / "next"
            stage.mkdir()
            if needed:
                rebuild(root, stage)
                validate(stage)
                if changed(files, snapshot(root, files)):
                    raise RuntimeError("建圖期間來源已變動，保留舊圖，下次重試")
            updated = {"files": files, "pending": sorted(pending)}
            if needed or updated != last:
                (stage / state.name).write_text(json.dumps(updated, ensure_ascii=False))
                publish(stage, out)
        print("Graphify 已更新" if needed else "Graphify 無需重建")
        if pending:
            print("文件與圖層語意待核對", *sorted(pending))


def main():
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group()
    for opt in ("hook", "wait", "force", "reviewed"):
        mode.add_argument("--" + opt, action="store_true")
    mode.add_argument("--build", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.build:
        from graphify_build import build
        build(ROOT, args.build)
        return
    if subprocess.run(["git", "config", "--local", "--bool", "--get", "subtitlecrew.graphify"],
                      cwd=ROOT, stdout=subprocess.PIPE).stdout.strip() != b"true":
        return
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    marker = target / "graphify.request"
    if args.hook:
        marker.touch()
        with (target / "graphify.log").open("a") as log:
            subprocess.Popen([sys.executable, "-I", "-B", __file__, "--wait"], cwd=ROOT,
                             stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                             start_new_session=True,
                             env={k: v for k, v in os.environ.items() if not k.startswith("GIT_")})
        return
    if args.wait:
        # One sleeper owns a burst. Release before sync so new edits get another turn.
        with (target / "graphify.timer").open("a") as timer:
            try:
                fcntl.flock(timer, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return
            while (delay := DELAY + marker.stat().st_mtime - time.time()) > 0:
                time.sleep(delay)
    sync(ROOT, args.force, args.reviewed)


if __name__ == "__main__":
    main()
