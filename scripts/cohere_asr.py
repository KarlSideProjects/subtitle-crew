"""Prepare pinned Cohere weights or transcribe an isolated local WAV."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import stat
import sys
from time import monotonic
from urllib.request import Request, urlopen


def live_reporter(cache=None, manifest=None):
    target = Path("asr-live.json")
    staged = target.with_suffix(".tmp")
    last_update = float("-inf")

    def report(state):
        nonlocal last_update
        now = monotonic()
        if (not state.get("validating") and state["done"] not in (0, state["total"])
                and now - last_update < 0.2):
            return
        try:
            if cache is not None:
                state = dict(state, storage=inventory(cache, manifest))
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


def safe_entry(path, directory=False):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    if not kind(info.st_mode) or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise ValueError("unsafe model cache path")
    if not directory and info.st_nlink != 1:
        raise ValueError("linked model cache file")
    return info


def model_files(root, manifest):
    for item in manifest["files"]:
        path = root / item["path"]
        if path.parent != root:
            safe_entry(path.parent, directory=True)
        part = path.with_name(path.name + ".part")
        yield item, path, safe_entry(path), part, safe_entry(part)


def inventory(root, manifest):
    total = ready = partial = done = 0
    complete = True
    for item, _, info, _, unfinished in model_files(root, manifest):
        size = item["size"]
        total += size
        ready += info.st_size if info else 0
        partial += unfinished.st_size if unfinished else 0
        correct_size = info is not None and info.st_size == size
        complete &= correct_size
        done += size if correct_size else min(size, unfinished.st_size if unfinished else 0)
    return dict(total=total, done=done, ready=ready, partial=partial,
                complete=complete, free=shutil.disk_usage(root).free)


def cleanup(root, manifest, include_model):
    # Inspect all allowlisted paths before deleting any files.
    for _, path, info, part, unfinished in list(model_files(root, manifest)):
        if unfinished:
            part.unlink()
        if include_model and info:
            path.unlink()


def download(url, path, size, digest, progress=lambda *_: None):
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
            progress(offset, 0)
            while block := response.read(1024 * 1024):
                left -= len(block)
                if left < 0:
                    raise ValueError("oversized file")
                output.write(block)
                progress(size - left, len(block))
    if left:
        raise OSError("interrupted download")
    progress(size, 0, True)
    if not verified(part, size, digest):
        part.unlink()
        raise ValueError("model checksum mismatch")
    part.replace(path)


def prepare(root, manifest, live, require_runtime):
    if require_runtime and any(importlib.util.find_spec(name) is None for name in
                               ("torch", "torchaudio", "numpy", "transformers")):
        raise SystemExit(2)
    base = "https://huggingface.co/CohereLabs/cohere-transcribe-2.0/resolve/"
    total = sum(item["size"] for item in manifest["files"])
    done = received = 0
    reported = None

    def progress(offset, transferred, validating=False):
        nonlocal received, reported
        received += transferred
        reported = done + offset
        live({"stage": "download", "done": reported, "total": total,
              "received": received, "validating": validating})

    for item, path, _, _, _ in model_files(root, manifest):
        download(f"{base}{manifest['revision']}/{item['path']}", path,
                 item["size"], item["sha256"], progress)
        done += item["size"]
    if not require_runtime or (reported is not None and reported < total):
        progress(0, 0)


def probe(device):
    import torch

    if device == "cpu":
        sample = torch.ones((4, 4), device="cpu")
        return "passed" if (sample @ sample).sum().item() == 64 else "failed"
    is_rocm = bool(torch.version.hip)
    if (device == "rocm") != is_rocm or not torch.cuda.is_available():
        return "unavailable"
    from cohere_infer import select_gpu
    return "passed" if select_gpu(torch) == device else "unavailable"


if __name__ == "__main__":
    action, directory, language = sys.argv[1:]
    root = Path(directory)
    manifest = json.loads(Path(__file__).with_name("cohere-model.json").read_text("utf-8"))
    live = live_reporter(root, manifest) if action == "download-model" else live_reporter()
    if action in {"prepare", "download-model"}:
        prepare(root, manifest, live, action == "prepare")
    elif action in {"inventory", "clean-model", "clean-parts"}:
        if action != "inventory":
            cleanup(root, manifest, action == "clean-model")
        Path("model-result.json").write_text(json.dumps(inventory(root, manifest)), encoding="utf-8")
    elif action.startswith("probe-"):
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        result = probe(action.removeprefix("probe-"))
        Path("model-result.json").write_text(json.dumps(result), encoding="utf-8")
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
