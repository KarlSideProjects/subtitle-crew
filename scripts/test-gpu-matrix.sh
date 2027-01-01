#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/scripts" "$work/python"
cp scripts/gpu-matrix.sh "$work/scripts/"
printf '#!/usr/bin/env bash\necho cuda\n' >"$work/python/python3"
chmod +x "$work/python/python3"
cat >"$work/scripts/test-cohere-real.sh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
if [[ ${COHERE_EXPECT_FALLBACK} == 1 ]]; then
    [[ ${FALLBACK_PRESENT:-0} == 1 ]]
    reason=gpu-error
elif [[ $COHERE_EXPECT_DEVICE == cpu ]]; then
    reason=no-gpu
else
    reason=none
fi
if [[ ${SAMPLE_PID:-} ]]; then
    echo "ASR_PID $SAMPLE_PID"
    for _ in {1..100}; do
        [[ ! -e sampled ]] || break
        sleep .05 # wait: 輪詢取樣完成
    done
    [[ -e sampled ]]
fi
echo "ASR_MS ${DURATION-2310}"
echo "ASR_REASON ${REASON-$reason}"
printf 'Cohere 辨識裝置為 %s\n' "${ACTUAL_DEVICE:-$COHERE_EXPECT_DEVICE}"
STUB
chmod +x "$work/scripts/test-cohere-real.sh"
cd "$work"
./scripts/gpu-matrix.sh
[[ $(grep -cF "| 未驗證 |" target/GPU-matrix.md) == 4 ]]
./scripts/gpu-matrix.sh --cpu "$work/python"
grep -Fq '| CPU | 通過 | cpu |' target/GPU-matrix.md
grep -Fq '| AMD ROCm | 未驗證 | — |' target/GPU-matrix.md
if ACTUAL_DEVICE=cpu ./scripts/gpu-matrix.sh --rocm "$work/python"; then
    echo 'ROCm 退回 CPU 被誤判為通過' >&2
    exit 1
fi
grep -Fq '| AMD ROCm | 失敗 | cpu |' target/GPU-matrix.md
if ./scripts/gpu-matrix.sh --amd-fallback "$work/python"; then
    echo '未實際重試卻被判為 CPU 重試通過' >&2
    exit 1
fi
FALLBACK_PRESENT=1 ./scripts/gpu-matrix.sh --amd-fallback "$work/python"
grep -Fq '| AMD 不相容時轉 CPU | 通過 | cpu |' target/GPU-matrix.md
for reason in '' none no-gpu low-vram; do
    if FALLBACK_PRESENT=1 REASON="$reason" ./scripts/gpu-matrix.sh --amd-fallback "$work/python"; then exit 1; fi
done
if DURATION= ./scripts/gpu-matrix.sh --cpu "$work/python"; then exit 1; fi
if REASON=low-vram ./scripts/gpu-matrix.sh --cuda "$work/python"; then exit 1; fi
if FALLBACK_PRESENT=1 ./scripts/gpu-matrix.sh --low-vram "$work/python"; then exit 1; fi
cat >"$work/python/nvidia-smi" <<'STUB'
#!/bin/bash
case "$1" in
    --query-gpu=*) printf '1464\n9000\n' ;;
    --query-compute-apps=*) printf '99999999, 14460\n%s, 120\n' "$SAMPLE_PID"; touch sampled ;;
esac
STUB
chmod +x "$work/python/nvidia-smi"
PATH="$work/python:$PATH" SAMPLE_PID=$$ FALLBACK_PRESENT=1 REASON=low-vram \
    ./scripts/gpu-matrix.sh --low-vram "$work/python"
grep -Fq '| 顯存不足轉 CPU | 通過 | cpu | cpu | 顯存不足 | 1464/9000 | 120 | 2310 |' target/GPU-matrix.md

# The driver's patch number is independent of the compute capability.
cd "$OLDPWD"
mkdir -p "$work/bin"
cat >"$work/bin/nvidia-smi" <<'STUB'
#!/bin/bash
echo '575.28.03, 8.9'
STUB
cat >"$work/bin/python3" <<'STUB'
#!/bin/bash
mkdir -p "$3/bin"
cat >"$3/bin/python3" <<'PROBE'
#!/bin/bash
echo "$*" >> "$MOCK_LOG"
PROBE
chmod +x "$3/bin/python3"
STUB
chmod +x "$work/bin/"*
SUBTITLE_CREW_ASR_DEVICE=auto PATH="$work/bin:$PATH" MOCK_LOG="$work/commands" \
    bash scripts/linux/install-asr.sh "$work/app"
grep -Fq 'https://download.pytorch.org/whl/cu128' "$work/commands"
