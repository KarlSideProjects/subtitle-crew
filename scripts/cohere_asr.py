"""Prepare pinned Cohere weights or transcribe an isolated local WAV."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import sys
from time import monotonic
from urllib.request import Request, urlopen


def live_reporter():
    target = Path("asr-live.json")
    staged = target.with_suffix(".tmp")
    last_update = float("-inf")

    def report(state):
        nonlocal last_update
        now = monotonic()
        if state["done"] not in (0, state["total"]) and now - last_update < 0.2:
            return
        try:
            staged.write_text(json.dumps(state, ensure_ascii=False), encoding="utf-8")
            staged.replace(target)
            last_update = now
        except OSError:
            # A Windows reader can briefly lock the previous snapshot against replacement.
            pass

    return report


def verified(path, size, digest):
    if not path.is_file() or path.stat().st_size != size:
        return False
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest() == digest


def download(url, path, size, digest, progress=lambda _: None):
    if verified(path, size, digest):
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    part = path.with_name(path.name + ".part")
    offset = part.stat().st_size if part.exists() else 0
    if offset >= size:
        if verified(part, size, digest):
            part.replace(path)
            return
        part.unlink()
        offset = 0
    if shutil.disk_usage(path.parent).free < size - offset:
        raise OSError("insufficient storage")
    headers = {"Range": f"bytes={offset}-"} if offset else {}
    with urlopen(Request(url, headers=headers), timeout=60) as response:
        if response.status == 200:
            offset = 0
        elif (response.status != 206 or
              response.headers.get("Content-Range") != f"bytes {offset}-{size-1}/{size}"):
            raise ValueError("unexpected byte range")
        left = size - offset
        with part.open("ab" if offset else "wb") as output:
            progress(offset)
            while block := response.read(1024 * 1024):
                left -= len(block)
                if left < 0:
                    raise ValueError("oversized file")
                output.write(block)
                progress(size - left)
    if left:
        raise OSError("interrupted download")
    if not verified(part, size, digest):
        part.unlink()
        raise ValueError("model checksum mismatch")
    part.replace(path)


def prepare(root, live=lambda _: None):
    if any(importlib.util.find_spec(name) is None for name in
           ("torch", "torchaudio", "numpy", "transformers")):
        raise SystemExit(2)
    manifest = json.loads(Path(__file__).with_name("cohere-model.json").read_text("utf-8"))
    base = "https://huggingface.co/CohereLabs/cohere-transcribe-2.0/resolve/"
    total = sum(item["size"] for item in manifest["files"])
    done = 0
    reported = None

    def progress(offset):
        nonlocal reported
        reported = done + offset
        live({"stage": "download", "done": reported, "total": total})

    for item in manifest["files"]:
        name = item["path"]
        download(f"{base}{manifest['revision']}/{name}", root / name,
                 item["size"], item["sha256"], progress)
        done += item["size"]
    if reported is not None and reported < total:
        progress(0)


if __name__ == "__main__":
    action, directory, language = sys.argv[1:]
    root = Path(directory)
    live = live_reporter()
    if action == "prepare":
        prepare(root, live)
    elif action in {"transcribe", "transcribe-gpu", "transcribe-cpu"}:
        os.environ["HF_HUB_OFFLINE"] = "1"
        os.environ["HF_HUB_DISABLE_TELEMETRY"] = "1"
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        from cohere_infer import transcribe
        transcribe(
            root, Path("audio.wav"), Path("speech.srt"), language or None,
            mode=action.removeprefix("transcribe").lstrip("-") or "auto",
            progress=lambda device: Path("asr-device.txt").write_text(device, encoding="ascii"),
            live=live,
        )
    else:
        raise SystemExit(2)
