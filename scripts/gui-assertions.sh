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
gui_completion_after_export() {
    local log=$1 view=$2 count=$3
    gui_log_check "$log" || return 1
    awk -v view="$view" -v count="$count" '
        /^SMOKE_PASSED_EXPORT$/ { exported = 1 }
        $1 == "SMOKE_COMPLETION" {
            if (!exported) early = 1
            if ($2 == view && $3 == count && NF == 3) found = 1
        }
        END { exit (early || !found) }
    ' "$log" || {
        printf '缺少必要事件或讀取失敗：匯出後的完成畫面 %s %s\n' "$view" "$count" >&2
        return 1
    }
}
# 只把指定句最後一次移交的失敗類型交給測試，專案內容留在本機。
gui_replay_stage() {
    python3 -I -B -c '
import json, sys
try:
    cue = int(sys.argv[1])
    rows = json.load(sys.stdin)["failure_diagnostics"]
    last = next(row for row in reversed(rows) if row.get("cue_id") == cue)
    if (cue > 0 and last.get("next_action") == "review_and_retry"
            and last.get("reason") == "format"
            and last.get("stage") in ("smart_screening", "smart_voting")):
        print(last["stage"])
        sys.exit(0)
except (ValueError, KeyError, TypeError, AttributeError, StopIteration):
    pass
sys.exit("找不到可重播的分流或投票格式錯誤")
' "$1"
}
# 只略過測試視窗的同步和縮放。組合指令或額外按鍵也要擋下。
gui_record_input() {
    local log=$1
    shift
    case "$*" in
        "windowfocus $window key F12"|"windowsize $window 980 660 windowfocus $window key F12"|"windowsize $window 1200 760 windowfocus $window key F12") return ;;
    esac
    if [[ $* =~ ^mousemove\ --window\ [^[:space:]]+\ [0-9]+\ [0-9]+\ click\ 1$ ]]; then
        echo click >> "$log"
    else
        echo input >> "$log"
    fi
}
gui_only_clicks() {
    gui_log_check "$1" || return 1
    awk -v expected="$2" '$0 != "click" { unexpected = 1 } END { exit (unexpected || NR != expected) }' "$1" || {
        printf '出現禁止事件或讀取失敗：操作紀錄應只有 %s 次點擊\n' "$2" >&2
        return 1
    }
}
gui_unchanged_dialogs() {
    gui_log_check "$1" && gui_log_check "$2" || return 1
    cmp -s "$1" "$2" || {
        printf '出現禁止事件或讀取失敗：辨識期間的對話框紀錄有變\n' >&2
        return 1
    }
}
# The synthetic repair has one failed first cue and two successful cues.
gui_repair_requests() {
    local log=$1 mode=$2 expected
    gui_log_check "$log" || return 1
    expected=$(printf '%s\n' 'draft first,second,last reason=0' 'draft first reason=0' 'draft first reason=0' 'draft first reason=0' 'draft first reason=1')
    if [[ $mode == success ]]; then expected+=$'\nreview'; else expected+=$'\noptions 1'; fi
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
