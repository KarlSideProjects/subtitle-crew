#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/gui-assertions.sh
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
log=$tmp/events.log
cat > "$tmp/project.json" <<'JSON'
{"failure_diagnostics":[
    {"cue_id":7,"reason":"format","stage":"smart_screening","next_action":"retry"},
    {"cue_id":7,"reason":"format","stage":"smart_voting","next_action":"review_and_retry"},
    {"cue_id":8,"reason":"format","stage":"smart_screening","next_action":"review_and_retry"},
    {"cue_id":9,"reason":"service","stage":"smart_voting","next_action":"check_service"}
],"private":"不得輸出"}
JSON
[[ $(gui_replay_stage 7 < "$tmp/project.json") == smart_voting ]]
[[ $(gui_replay_stage 8 < "$tmp/project.json") == smart_screening ]]
for id in 9 10 invalid; do
    if gui_replay_stage "$id" < "$tmp/project.json" 2>/dev/null; then exit 1; fi
done
window=123
: > "$log"
gui_record_input "$log" windowfocus "$window" key F12
gui_record_input "$log" windowsize "$window" 980 660 windowfocus "$window" key F12
gui_record_input "$log" windowsize "$window" 1200 760 windowfocus "$window" key F12
gui_only_clicks "$log" 0
if gui_only_clicks "$tmp/missing" 0 2>/dev/null; then exit 1; fi
for count in 0 1; do
    if (( count )); then gui_record_input "$log" mousemove --window "$window" 190 638 click 1; fi
    gui_only_clicks "$log" "$count"
    for extra in 'mousemove --window 123 190 638 click 1' 'key Return' 'click --repeat 2 1' 'windowfocus 123 key F12 Return'; do
        cp "$log" "$tmp/bad"
        gui_record_input "$tmp/bad" $extra
        if gui_only_clicks "$tmp/bad" "$count" 2>/dev/null; then exit 1; fi
    done
    cp "$log" "$tmp/bad"
    echo dialog >> "$tmp/bad"
    if gui_only_clicks "$tmp/bad" "$count" 2>/dev/null; then exit 1; fi
done
printf '%s\n' '選擇影片、音訊或字幕檔' > "$tmp/dialogs"
cp "$tmp/dialogs" "$tmp/before-recognition"
gui_unchanged_dialogs "$tmp/before-recognition" "$tmp/dialogs"
echo '另存原文字幕' >> "$tmp/dialogs"
if gui_unchanged_dialogs "$tmp/before-recognition" "$tmp/dialogs" 2>/dev/null; then exit 1; fi
if gui_unchanged_dialogs "$tmp/before-recognition" "$tmp/missing" 2>/dev/null; then exit 1; fi
printf '%s\n' 'SMOKE_TRANSLATION_STARTED' > "$log"
gui_require_event "$log" SMOKE_TRANSLATION_STARTED
gui_forbid_event "$log" 'SMOKE_INLINE confirm_names'
for event in 'SMOKE_INLINE confirm_names' 'SMOKE_JOURNEY exported' SMOKE_HYBRID_REVIEW \
    SMOKE_FILE_LOADED SMOKE_FILE_FAILED SMOKE_ASR_PICKER SMOKE_VIDEO_TRACK 'SMOKE_JOURNEY ready'; do
    printf '%s\n' "$event" >> "$log"
    if gui_forbid_event "$log" "$event" 2>/dev/null; then exit 1; fi
done
if gui_require_event "$log" MISSING 2>/dev/null; then exit 1; fi
for path in "$tmp/missing" "$tmp"; do
    if gui_forbid_event "$path" anything 2>/dev/null; then exit 1; fi
    if gui_require_event "$path" anything 2>/dev/null; then exit 1; fi
done
chmod 000 "$log"
if [[ ! -r $log ]]; then
    if gui_forbid_event "$log" anything 2>/dev/null; then exit 1; fi
    if gui_require_event "$log" anything 2>/dev/null; then exit 1; fi
fi
printf '%s\n' 'GUI 事件斷言通過'
chmod 600 "$log"
printf '%s\n' SMOKE_TRANSLATION_FINISHED SMOKE_PASSED_EXPORT 'SMOKE_COMPLETION guide 0' 'SMOKE_COMPLETION workbench 1' > "$log"
gui_completion_after_export "$log" guide 0
gui_completion_after_export "$log" workbench 1
if gui_completion_after_export "$log" workbench 0 2>/dev/null; then exit 1; fi
sed '1i SMOKE_COMPLETION guide 0' "$log" > "$tmp/bad"
if gui_completion_after_export "$tmp/bad" guide 0 2>/dev/null; then exit 1; fi
sed '/^SMOKE_PASSED_EXPORT$/d' "$log" > "$tmp/bad"
if gui_completion_after_export "$tmp/bad" guide 0 2>/dev/null; then exit 1; fi
printf '%s\n' SMOKE_TRANSLATION_STARTED SMOKE_TRANSLATION_FINISHED > "$log"
printf '%s\n' 'draft first reason=1' > "$tmp/requests"
gui_repair_waits_for_review "$log" "$tmp/requests"
for event in SMOKE_TRANSLATION_STARTED SMOKE_SMART_OUTCOME 'SMOKE_JOURNEY_STAGE done'; do
    cp "$log" "$tmp/bad"
    printf '%s\n' "$event" >> "$tmp/bad"
    if gui_repair_waits_for_review "$tmp/bad" "$tmp/requests" 2>/dev/null; then exit 1; fi
done
printf '%s\n' review >> "$tmp/requests"
if gui_repair_waits_for_review "$log" "$tmp/requests" 2>/dev/null; then exit 1; fi
# A completed automatic repair must follow the exact request sequence.
printf '%s\n' 'draft first,second,last reason=0' 'draft first reason=0' 'draft first reason=0' 'draft first reason=0' 'draft first reason=1' 'review' > "$log"
gui_repair_requests "$log" success
sed 's/^review$/options 1/' "$log" > "$tmp/failure"
gui_repair_requests "$tmp/failure" failure
if gui_repair_requests "$tmp/failure" success 2>/dev/null; then exit 1; fi
sed -i '$d' "$tmp/failure"
if gui_repair_requests "$tmp/failure" failure 2>/dev/null; then exit 1; fi
for bad in missing early duplicate disorder failure; do
    cp "$log" "$tmp/bad"
    case $bad in
        missing) sed -i '2d' "$tmp/bad" ;;
        early) sed -i '2i review' "$tmp/bad" ;;
        duplicate) sed -i '2i draft first reason=0' "$tmp/bad" ;;
        disorder) sed -i '2s/reason=0/reason=1/' "$tmp/bad" ;;
        failure) sed -i 's/draft first reason=1/draft second reason=1/' "$tmp/bad" ;;
    esac
    if gui_repair_requests "$tmp/bad" success 2>/dev/null; then exit 1; fi
done
printf '%s\n' 'SMOKE_TRANSLATION_STARTED' 'SMOKE_JOB_ERROR 譯文可能含有未翻譯內容' 'SMOKE_TRANSLATION_FINISHED' 'SMOKE_INLINE edit' 'SMOKE_INLINE_SAVED edit' 'SMOKE_REPAIR_CONTINUE' 'SMOKE_TRANSLATION_STARTED' 'SMOKE_SMART_OUTCOME 3 3 0' 'SMOKE_TRANSLATION_FINISHED' > "$log"
gui_repair_events "$log" manual
for bad in missing duplicate early outcome error duplicate_started late_saved; do
    cp "$log" "$tmp/bad"
    case $bad in
        missing) sed -i '5d' "$tmp/bad" ;;
        duplicate) sed -i '5p' "$tmp/bad" ;;
        early) sed -i '2i SMOKE_SMART_OUTCOME 3 3 0' "$tmp/bad" ;;
        outcome) sed -i 's/OUTCOME 3 3 0/OUTCOME 3 2 1/' "$tmp/bad" ;;
        error) sed -i '$i SMOKE_JOB_ERROR 其他錯誤' "$tmp/bad" ;;
        duplicate_started) sed -i '6i SMOKE_TRANSLATION_STARTED' "$tmp/bad" ;;
        late_saved) sed -i '5d;6a SMOKE_INLINE_SAVED edit' "$tmp/bad" ;;
    esac
    if gui_repair_events "$tmp/bad" manual 2>/dev/null; then exit 1; fi
done
printf '%s\n' 'SMOKE_TRANSLATION_STARTED' 'SMOKE_JOB_ERROR 譯文可能含有未翻譯內容' 'SMOKE_TRANSLATION_FINISHED' 'SMOKE_INLINE edit' 'SMOKE_REPAIR_CANCEL_EDIT 1' > "$log"
gui_repair_events "$log" cancel
sed -i '5i SMOKE_INLINE_SAVED edit' "$log"
if gui_repair_events "$log" cancel 2>/dev/null; then exit 1; fi

printf '%s\n' 'SMOKE_FILE_LOADING 讀取字幕檔' 'SMOKE_FILE_ELAPSED 1' 'SMOKE_FILE_LOADING 整理字幕' 'SMOKE_FILE_LOADED' > "$log"
gui_loading_events "$log"
for mutation in '1p' '2p' '2d' '1d' '2a SMOKE_FILE_LOADING 讀取字幕檔'; do
    sed "$mutation" "$log" > "$tmp/bad"
    if gui_loading_events "$tmp/bad"; then exit 1; fi
done
