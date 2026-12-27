#!/usr/bin/env bash
set -euo pipefail
ulimit -c 0
app=$1
mkdir -p -- "$app/asr-runtimes"

probe() {
    timeout 60 "$1/bin/python3" -I - "$2" <<'PY'
import sys

import torch
import torchaudio
from transformers.models.cohere_asr_v2.modeling_cohere_asr_v2 import CohereAsrV2ForConditionalGeneration

assert torchaudio.__version__.split("+")[0] == torch.__version__.split("+")[0] == "2.10.0"
from transformers import __version__
assert __version__ == "5.27.1"
logits = torch.tensor([[[-0.1, -2.0], [-2.0, -0.1], [-0.1, -2.0]]])
targets = torch.tensor([[1]], dtype=torch.int32)
assert torchaudio.functional.forced_align(logits, targets)[0].tolist() == [[0, 1, 0]]
backend = sys.argv[1]
if backend == "cpu":
    assert not (torch.version.cuda or torch.version.hip)
    raise SystemExit(0)

assert bool(torch.version.hip) == backend.startswith("rocm")
assert torch.cuda.is_available()
for i in range(torch.cuda.device_count()):
    try:
        sample = torch.ones((4, 4), device=f"cuda:{i}", dtype=torch.float16)
        if (sample @ sample).sum().item() == 64:
            raise SystemExit(0)
    except (RuntimeError, AssertionError):
        continue
raise SystemExit("GPU 未通過矩陣運算")
PY
}

install_backend() {
    local backend=$1 current candidate
    current=$(realpath "$app/asr" 2>/dev/null || true)
    if [[ $current == "$app/asr-runtimes/$backend."* && -x $current/bin/python3 ]] && probe "$current" "$backend"; then
        printf '沿用語音辨識環境 %s。\n' "$backend"
        return
    fi

    candidate=$(mktemp -d "$app/asr-runtimes/$backend.XXXXXXXX")
    printf '從 PyTorch 和 PyPI 下載語音辨識工具（%s）。\n' "$backend"
    if python3 -m venv "$candidate" &&
        "$candidate/bin/python3" -I -m pip --isolated install --index-url "https://download.pytorch.org/whl/$backend" torch==2.10.0 torchaudio==2.10.0 &&
        "$candidate/bin/python3" -I -m pip --isolated install --index-url https://pypi.org/simple transformers==5.27.1 numpy &&
        probe "$candidate" "$backend"; then
        ln -s -- "$candidate" "$candidate/current" && mv -fT -- "$candidate/current" "$app/asr" || return 1
        printf '語音辨識環境 %s 已驗證。\n' "$backend"
    else
        rm -rf -- "$candidate"
        return 1
    fi
}

backend=cpu
if [[ ${SUBTITLE_CREW_ASR_DEVICE:-auto} == auto ]]; then
    # shortcut: pick one GPU stack before downloading wheels, extend if mixed-GPU hosts need selection.
    if command -v nvidia-smi >/dev/null; then
        if driver=$(nvidia-smi --query-gpu=driver_version,compute_cap --format=csv,noheader,nounits 2>/dev/null); then
            major=$(awk -F ',' '$1 + 0 >= 560 && $2 + 0 >= 7 { print int($1); exit }' <<<"$driver")
            if [[ $major =~ ^[0-9]+$ ]]; then
                backend=cu126
                if (( major >= 570 )); then backend=cu128; fi
            fi
        fi
    fi
    if [[ $backend == cpu && -r /dev/kfd && -w /dev/kfd ]]; then
        backend=rocm7.1
    fi
elif [[ $SUBTITLE_CREW_ASR_DEVICE != cpu ]]; then
    printf '%s\n' 'SUBTITLE_CREW_ASR_DEVICE 可設為 auto 或 cpu。' >&2
    exit 2
fi

if [[ $backend != cpu ]]; then
    if install_backend "$backend"; then exit 0; fi
    printf '%s\n' 'GPU 工具安裝或運算未通過，改裝 CPU 版。' >&2
fi
install_backend cpu
