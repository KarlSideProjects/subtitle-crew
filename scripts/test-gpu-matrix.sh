#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/scripts" "$work/python"
cp scripts/gpu-matrix.sh "$work/scripts/"
printf '#!/usr/bin/env bash\nexit 0\n' >"$work/python/python3"
chmod +x "$work/python/python3"
cat >"$work/scripts/test-cohere-real.sh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
if [[ ${COHERE_EXPECT_FALLBACK} == 1 ]]; then
    [[ ${FALLBACK_PRESENT:-0} == 1 ]]
fi
printf 'Cohere 辨識裝置為 %s\n' "${ACTUAL_DEVICE:-$COHERE_EXPECT_DEVICE}"
[[ ${ACTUAL_DEVICE:-$COHERE_EXPECT_DEVICE} == "$COHERE_EXPECT_DEVICE" ]]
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
