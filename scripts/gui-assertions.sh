#!/usr/bin/env bash
# Event checks must distinguish a missing event from an unreadable log.
gui_log_check() {
    [[ -f $1 && -r $1 ]] || { printf '事件紀錄不存在或無法讀取：%s\n' "$1" >&2; return 1; }
}
gui_require_event() {
    local status=0
    gui_log_check "$1" || return 1
    grep -F -- "$2" "$1" >/dev/null || status=$?
    [[ $status == 0 ]] || { printf '缺少必要事件或讀取失敗：%s\n' "$2" >&2; return 1; }
}
gui_forbid_event() {
    local status=0
    gui_log_check "$1" || return 1
    grep -F -- "$2" "$1" >/dev/null || status=$?
    [[ $status == 1 ]] || { printf '出現禁止事件或讀取失敗：%s\n' "$2" >&2; return 1; }
}
gui_event_count() {
    local count status=0
    gui_log_check "$1" || return 1
    count=$(grep -cF -- "$2" "$1") || status=$?
    [[ $status == 0 || $status == 1 ]] || { printf '讀取事件失敗：%s\n' "$1" >&2; return 1; }
    printf '%s\n' "$count"
}
# Events precede the redraw that makes the home button clickable again.
gui_home_redrawn() {
    gui_log_check "$1" || return 1
    awk -v event="$2" '
        index($0, event) == 1 { seen = 1; home = 0; next }
        seen && $0 == "SMOKE_JOURNEY home" { home = 1 }
        END { exit !home }
    ' "$1"
}
# The synthetic repair has one failed first cue and two successful cues.
gui_repair_requests() {
    local log=$1 mode=$2 expected
    gui_log_check "$log" || return 1
    expected=$(printf '%s\n' 'draft first,second,last reason=0' 'draft first reason=0' 'draft first reason=0' 'draft first reason=0' 'draft first reason=1')
    [[ $mode == success ]] && expected+=$'\nreview'
    [[ $(cat "$log") == "$expected" ]] || { printf '補翻請求順序、次數或終點不符：%s\n' "$log" >&2; return 1; }
}
gui_repair_waits_for_review() {
    local events=$1 requests=$2 started=${3:-1}
    [[ $(gui_event_count "$events" SMOKE_TRANSLATION_STARTED) == "$started" ]] &&
        gui_forbid_event "$events" SMOKE_SMART_OUTCOME &&
        gui_forbid_event "$events" 'SMOKE_JOURNEY_STAGE done' &&
        gui_forbid_event "$requests" review
}
# Only stable, state-changing events are included; journey rendering can repeat.
gui_repair_events() {
    local log=$1 mode=$2 actual expected failure
    gui_log_check "$log" || return 1
    actual=$(grep -E '^SMOKE_(TRANSLATION|JOB_ERROR|SMART_OUTCOME|INLINE|REPAIR_CONTINUE|REPAIR_CANCEL_EDIT)' "$log") || return 1
    failure=$'SMOKE_TRANSLATION_STARTED\nSMOKE_JOB_ERROR 譯文可能含有未翻譯內容\nSMOKE_TRANSLATION_FINISHED'
    case $mode in
        success) expected=$'SMOKE_TRANSLATION_STARTED\nSMOKE_SMART_OUTCOME 3 3 0\nSMOKE_TRANSLATION_FINISHED' ;;
        failure) expected=$failure ;;
        manual) expected="$failure"$'\nSMOKE_INLINE edit\nSMOKE_INLINE_SAVED edit\nSMOKE_REPAIR_CONTINUE\nSMOKE_TRANSLATION_STARTED\nSMOKE_SMART_OUTCOME 3 3 0\nSMOKE_TRANSLATION_FINISHED' ;;
        cancel) expected="$failure"$'\nSMOKE_INLINE edit\nSMOKE_REPAIR_CANCEL_EDIT 1' ;;
        *) printf '未知補翻案例：%s\n' "$mode" >&2; return 1 ;;
    esac
    [[ $actual == "$expected" ]] || { printf '補翻事件順序或內容不符：%s\n' "$log" >&2; return 1; }
}

gui_loading_events() {
    awk '
        /^SMOKE_FILE_(CANCELLED|FAILED|LOADED)$/ { last = ""; elapsed = 0 }
        /^SMOKE_FILE_LOADING / { if (last == $0) exit 1; last = $0; seen++ }
        /^SMOKE_FILE_ELAPSED 1$/ { if (!last || elapsed++) exit 1; ticks++ }
        END { if (!seen || !ticks) exit 1 }
    ' "$1"
}
