#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

cpu= cuda= rocm= fallback= low_vram= report=target/GPU-matrix.md
while (( $# )); do
    if (( $# < 2 )); then echo "缺少選項值 $1" >&2; exit 2; fi
    case "$1" in
        --cpu) cpu=$2 ;;
        --cuda) cuda=$2 ;;
        --rocm) rocm=$2 ;;
        --amd-fallback) fallback=$2 ;;
        --low-vram) low_vram=$2 ;;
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

# 只記錄辨識子程序，避免把背景翻譯模型的用量算進來。
sample_vram() {
    local log=$1 backend=$2 pid card total used
    while [[ ! -e $log.done ]] && kill -0 "$$" 2>/dev/null; do
        pid=$(awk '/^ASR_PID [0-9]+$/ {p=$2} END{print p}' "$log")
        if [[ -n $pid && -d /proc/$pid ]]; then
            if [[ ! -e $log.free ]]; then
                if [[ $backend == cuda ]]; then
                    timeout 3 nvidia-smi --query-gpu=memory.free --format=csv,noheader,nounits > "$log.free" || return
                else
                    for card in /sys/class/drm/card*/device; do
                        [[ -r $card/mem_info_vram_total && -r $card/mem_info_vram_used ]] || continue
                        read -r total < "$card/mem_info_vram_total"
                        read -r used < "$card/mem_info_vram_used"
                        echo "$(( (total - used) / 1048576 ))"
                    done > "$log.free"
                fi
            fi
            if [[ $backend == cuda ]]; then
                timeout 3 nvidia-smi --query-compute-apps=pid,used_gpu_memory --format=csv,noheader,nounits |
                    awk -F ', *' -v pid="$pid" '$1==pid && $2~/^[0-9]+$/ {sum+=$2; seen=1} END{if(seen) print sum}'
            else
                awk 'FNR==1 {client=""; card=""}
                    /^drm-pdev:/ {card=$2}
                    /^drm-client-id:/ {client=$2}
                    /^drm-memory-vram:/ && $3=="KiB" && !seen[card,client]++ {sum+=$2; found=1}
                    END{if(found) print int(sum/1024)}' "/proc/$pid"/fdinfo/*
            fi
        fi
        sleep .15 # wait: 輪詢辨識程序的顯存
    done
}

run_device() {
    local label=$1 bin=$2 expected=$3 mode=$4 observed status
    local log="$logs/$mode" monitor= backend=$mode free= peak= reason= elapsed= outcome=通過
    if [[ -z "$bin" ]]; then
        printf '| %s | 未驗證 | — | — | — | — | — | — |\n' "$label"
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
        backend=rocm
        expect_fallback=1
        "$bin/python3" -c 'import torch; assert torch.version.hip' >"$logs/$mode" 2>&1 || status=$?
    fi
    if [[ $mode == low-vram ]]; then
        expect_fallback=1
        backend=$("$bin/python3" -I -c 'import torch; print("rocm" if torch.version.hip else "cuda")') || status=$?
    fi
    if (( status == 0 )) && [[ -x "$bin/python3" ]]; then
        touch "$log"
        if [[ $mode != cpu ]]; then
            sample_vram "$log" "$backend" >"$log.samples" 2>"$log.probe" & monitor=$!
        fi
        PATH="$bin:$PATH" COHERE_EXPECT_DEVICE="$expected" COHERE_EXPECT_FALLBACK="$expect_fallback" \
            ./scripts/test-cohere-real.sh >>"$logs/$mode" 2>&1 || status=$?
    else
        status=1
    fi
    if [[ -n $monitor ]]; then
        touch "$log.done"
        wait "$monitor" || true
        if [[ -s $log.free ]]; then
            free=$(awk '/^[0-9]+$/ {printf "%s%s",sep,$1; sep="/"}' "$log.free")
        fi
        peak=$(awk '/^[0-9]+$/ && (!seen || $1+0>max) {max=$1+0;seen=1} END{if(seen) print max}' "$log.samples")
    fi
    if [[ -r $log ]]; then
        observed=$(awk '/^Cohere 辨識裝置為 (cpu|cuda|rocm)$/ {print $NF}' "$log")
        reason=$(awk '/^ASR_REASON (none|no-gpu|gpu-error|low-vram)$/ {print $2}' "$log")
        elapsed=$(awk '/^ASR_MS [0-9]+$/ {sum+=$2} END{if(sum>0) print sum}' "$log")
    fi
    case "$mode/$reason" in
        cpu/no-gpu|cuda/none|rocm/none|fallback/gpu-error|low-vram/low-vram) ;;
        *) status=1 ;;
    esac
    case "$reason" in
        no-gpu) reason=無可用顯卡 ;;
        none) reason=未切換 ;;
        gpu-error) reason=加速失敗 ;;
        low-vram) reason=顯存不足 ;;
        *) reason=未回報 ;;
    esac
    if [[ $status != 0 || ${observed:-} != "$expected" || -z $elapsed ]]; then
        outcome=失敗
        failed=1
        printf '%s 驗收失敗，詳情見 %s\n' "$label" "$log" >&2
    fi
    printf '| %s | %s | %s | %s | %s | %s | %s | %s |\n' "$label" "$outcome" "${observed:-—}" \
        "$expected" "${reason:-—}" "${free:-—}" "${peak:-—}" "${elapsed:-—}"
}
{
    printf '# Cohere 語音辨識實機驗收\n\n以雙音軌合成影片核對所選音軌、字幕內容、時間碼及裝置。\n\n'
    printf '可用顯存依系統列出的各卡分列。峰值只計辨識程序，每約 150 毫秒取樣。耗時含載入和重試。無量測資料標示為「—」。\n\n'
    printf '| 項目 | 結果 | 實際裝置 | 預期裝置 | 切換原因 | 辨識前可用 MiB | 程序峰值 MiB | 耗時 ms |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n'
    run_device 'CPU' "$cpu" cpu cpu
    run_device 'NVIDIA CUDA' "$cuda" cuda cuda
    run_device 'AMD ROCm' "$rocm" rocm rocm
    run_device 'AMD 不相容時轉 CPU' "$fallback" cpu fallback
    if [[ -n $low_vram ]]; then run_device '顯存不足轉 CPU' "$low_vram" cpu low-vram; fi
} >"$report_tmp"
mv -f -- "$report_tmp" "$report"
exit "$failed"
