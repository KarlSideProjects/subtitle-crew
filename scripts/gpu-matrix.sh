#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

cpu= cuda= rocm= fallback= report=target/GPU-matrix.md
while (( $# )); do
    if (( $# < 2 )); then echo "缺少選項值 $1" >&2; exit 2; fi
    case "$1" in
        --cpu) cpu=$2 ;;
        --cuda) cuda=$2 ;;
        --rocm) rocm=$2 ;;
        --amd-fallback) fallback=$2 ;;
        --report) report=$2 ;;
        *) echo "未知選項 $1" >&2; exit 2 ;;
    esac
    shift 2
done
mkdir -p -- "$(dirname -- "$report")"
report_tmp=$(mktemp -- "${report}.XXXXXXXX")
mkdir -p target
logs=$(mktemp -d target/gpu-matrix.XXXXXXXX)
trap 'rm -f -- "$report_tmp"' EXIT
failed=0
run_device() {
    local label=$1 bin=$2 expected=$3 mode=$4 observed status
    if [[ -z "$bin" ]]; then
        printf '| %s | 未驗證 | — |\n' "$label"
        return
    fi
    echo "正在驗收 $label" >&2
    if [[ "$mode" == cpu ]]; then
        local CUDA_VISIBLE_DEVICES="" HIP_VISIBLE_DEVICES="" ROCR_VISIBLE_DEVICES=""
        export CUDA_VISIBLE_DEVICES HIP_VISIBLE_DEVICES ROCR_VISIBLE_DEVICES
    fi
    status=0
    local expect_fallback=0
    if [[ "$mode" == fallback ]]; then
        expect_fallback=1
        "$bin/python3" -c 'import torch; assert torch.version.hip' >"$logs/$mode" 2>&1 || status=$?
    fi
    if (( status == 0 )) && [[ -x "$bin/python3" ]]; then
        PATH="$bin:$PATH" COHERE_EXPECT_DEVICE="$expected" COHERE_EXPECT_FALLBACK="$expect_fallback" \
            ./scripts/test-cohere-real.sh >>"$logs/$mode" 2>&1 || status=$?
    else
        status=1
    fi
    observed=$(awk '/^Cohere 辨識裝置為 (cpu|cuda|rocm)$/ { print $NF }' "$logs/$mode" 2>/dev/null | tail -n 1) || true
    if [[ "$status" == 0 && "$observed" == "$expected" ]]; then
        printf '| %s | 通過 | %s |\n' "$label" "$observed"
    else
        printf '| %s | 失敗 | %s |\n' "$label" "${observed:-—}"
        failed=1
        printf '%s 驗收失敗，詳情見 %s\n' "$label" "$logs/$mode" >&2
    fi
}
{
    printf '# Cohere 語音辨識實機驗收\n\n以雙音軌合成影片核對所選音軌、字幕內容、時間碼及裝置。\n\n'
    printf '| 項目 | 結果 | 實際裝置 |\n| --- | --- | --- |\n'
    run_device 'CPU' "$cpu" cpu cpu
    run_device 'NVIDIA CUDA' "$cuda" cuda cuda
    run_device 'AMD ROCm' "$rocm" rocm rocm
    run_device 'AMD 不相容時轉 CPU' "$fallback" cpu fallback
} >"$report_tmp"
mv -f -- "$report_tmp" "$report"
exit "$failed"
