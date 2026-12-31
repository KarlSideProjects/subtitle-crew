#!/usr/bin/env bash
# Keep shareable diagnostics separate from raw local logs.
gui_probe_start() {
    gui_probe_dir=$1
    gui_probe_log=$2
    gui_probe_script=$3
    gui_probe_started=$SECONDS
    : > "$gui_probe_dir/trace.txt"
    set -E
    trap 'gui_probe_failed_line=$LINENO' ERR
}

gui_probe_wait() {
    local event=$1 count=$2 deadline=$3 found=0 started=$SECONDS status=0 marker
    marker=${event%% *}
    [[ $marker =~ ^SMOKE_[A-Z0-9_]+$ ]] || return 2
    while :; do
        found=$(gui_event_count "$gui_probe_log" "$event") || { status=1; break; }
        (( found >= count )) && break
        if ! kill -0 "$app" 2>/dev/null || (( SECONDS >= deadline )); then
            status=1
            break
        fi
        sleep .2 # wait: 輪詢事件
    done
    printf 'event=%s expected=%d observed=%d elapsed=%ds status=%d\n' \
        "$marker" "$count" "${found:-0}" "$((SECONDS - started))" "$status" >> "$gui_probe_dir/trace.txt"
    if (( status )); then printf '等待事件失敗：%s（%s/%s）\n' "$event" "$found" "$count" >&2; fi
    return "$status"
}

# Clicks and screenshots are only valid once earlier input has been drawn.
gui_sync() {
    local seen deadline=$((SECONDS + 30))
    seen=$(gui_event_count "$gui_probe_log" SMOKE_SYNC) || return 1
    xdotool "$@" windowfocus "$window" key F12
    until (( $(gui_event_count "$gui_probe_log" SMOKE_SYNC) > seen )); do
        if ! kill -0 "$app" 2>/dev/null || (( SECONDS >= deadline )); then
            printf '畫面未在期限內完成更新\n' >&2
            return 1
        fi
        sleep .02 # wait: 輪詢同步回報
    done
}

gui_resize() {
    gui_sync windowsize "$window" "$1" "$2"
}

# Only messages written by our own scripts may leave the machine; raw logs can hold subtitles.
gui_failure_reasons() {
    grep -hE '^(等待事件失敗：SMOKE_|缺少必要事件或讀取失敗：|出現禁止事件或讀取失敗：|補翻請求順序|畫面未在期限內完成更新|取消後程序尚未回收|未操作時誤判|首頁選影片按鈕未就緒|測試暫存目錄未能清除|AssertionError: |Timed out waiting for |Incomplete capture|Top bar|Crew |Wrong crew stage|Missing progress card|Progress card )' "$@" 2>/dev/null |
        cut -c1-300 | tail -n 10 || true
}

# A crash before the first event has loaded no file yet, so its startup messages are safe to share.
gui_crash_reasons() {
    local log
    for log; do
        grep -hE -A 1 "^thread '[^']*'( \([0-9]+\))? panicked at [^ ]+:[0-9]+:[0-9]+:$" "$log" 2>/dev/null || true
        if ! grep -q SMOKE_ "$log" 2>/dev/null; then tail -n 12 "$log" 2>/dev/null || true; fi
    done | cut -c1-300 | tail -n 20
}

gui_probe_capture() {
    local frame=$1
    [[ $frame =~ ^[a-z0-9-]+$ ]] || return 2
    printf 'frame=%s elapsed=%ds\n' "$frame" "$((SECONDS - gui_probe_started))" >> "$gui_probe_dir/trace.txt"
}

gui_probe_exit() {
    local status=$1
    trap - ERR
    printf 'script=%s line=%d elapsed=%ds status=%d\n' "$gui_probe_script" \
        "${gui_probe_failed_line:-0}" "$((SECONDS - gui_probe_started))" "$status" >> "$gui_probe_dir/trace.txt"
    if (( status )); then
        if [[ -n ${app:-} && $app != "$$" ]] && ! kill -0 "$app" 2>/dev/null; then
            local app_status=0
            wait "$app" 2>/dev/null || app_status=$?
            printf 'app_exit=%d\n' "$app_status" >> "$gui_probe_dir/trace.txt"
            gui_crash_reasons "$gui_probe_log" > "$gui_probe_dir/crash.txt"
        fi
        grep -ohE '^SMOKE_[A-Z0-9_]+' "$gui_probe_log" 2>/dev/null | grep -vx SMOKE_SYNC | tail -n 35 > "$gui_probe_dir/observed.txt" || true
        if [[ -n ${window:-} && -n ${DISPLAY:-} ]]; then
            local geometry
            geometry=$(xwininfo -id "$window" 2>/dev/null | awk '
                /Absolute upper-left X:/ {x=$NF} /Absolute upper-left Y:/ {y=$NF}
                /Width:/ {w=$NF} /Height:/ {h=$NF}
                END {if (x>=0 && y>=0 && w>0 && h>0) printf "%dx%d %d,%d", w,h,x,y}') || return 0
            if [[ $geometry =~ ^[0-9]+x[0-9]+\ [0-9]+,[0-9]+$ ]]; then
                timeout 5s ffmpeg -y -loglevel error -f x11grab -video_size "${geometry% *}" \
                    -i "$DISPLAY+${geometry#* }" -frames:v 1 "$gui_probe_dir/failure.png" 2>/dev/null || true
            fi
        fi
    fi
    return 0
}
