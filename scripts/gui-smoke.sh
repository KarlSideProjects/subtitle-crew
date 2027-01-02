#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/gui-assertions.sh
source scripts/gui-probe.sh
export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
if [[ ${1:-} == --inside ]]; then
    export PATH="$SMOKE_TMP/bin:$PATH"
    export SUBTRANS_SMOKE_ENDPOINT="http://127.0.0.1:$(cat "$SMOKE_TMP/port")/v1/chat/completions"
    export SUBTRANS_SMOKE_AMBIGUOUS="$SMOKE_TMP/ambiguous"
    unset SUBTRANS_SMOKE_FILE WAYLAND_DISPLAY
    export GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11
    "$SMOKE_APP" gui_tests::gui_smoke --ignored --exact --nocapture >"$SMOKE_LOG/app.log" 2>&1 &
    app=$!
    gui_probe_start "$SMOKE_LOG" "$SMOKE_LOG/app.log" "${0##*/}"
    trap 'gui_probe_exit "$?"; kill -CONT "$SMOKE_MOCK_PID" 2>/dev/null || true; kill "$app" 2>/dev/null || true' EXIT
    trap 'exit 143' TERM
    trap 'exit 130' INT
    for n in {1..150}; do
        window=$(xwininfo -root -tree | awk '/1200x760/ {print $1; exit}')
        [[ -n $window ]] && break
        kill -0 "$app" 2>/dev/null || { cat "$SMOKE_LOG/app.log" >&2; exit 1; }
        sleep .2 # wait: 輪詢
    done
    [[ -n ${window:-} ]]
    xdotool windowsize "$window" 1200 760 windowmove "$window" 172 110
    wait_event() {
        gui_probe_wait "$1" "${2:-1}" "$((SECONDS + 30))"
        gui_sync
    }
    background_click() {
        xdotool mousemove --window "$window" "$1" "$2" click 1
        wait_event "$3" "${4:-1}"
    }
    background_capture() {
        ffmpeg -y -loglevel error -f x11grab -video_size "$1" -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/background-$2.png"
    }
    background_lookup() {
        background_click 1010 50 'SMOKE_BACKGROUND_SOURCE web' "$1"
        xdotool type --clearmodifiers 'Moonlight Station 2025'
        xdotool key ctrl+Return
        wait_event SMOKE_BACKGROUND_LOOKUP "$2"
    }
    # Hold the model as soon as work starts, so it cannot finish before the cancel click.
    hold_translation() {
        gui_probe_wait SMOKE_TRANSLATION_STARTED "$1" "$((SECONDS + 30))"
        kill -STOP "$SMOKE_MOCK_PID"
        gui_sync
    }
    cancel_translation() {
        xdotool mousemove --window "$window" "$1" 50 click 1
        gui_sync
        kill -CONT "$SMOKE_MOCK_PID"
        wait_event SMOKE_TRANSLATION_FINISHED "$2"
    }
    # X11 can expose the window before GPUI paints its first clickable frame.
    deadline=$((SECONDS + 30))
    while :; do
        ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/home.png"
        button=$(ffmpeg -loglevel error -i "$SMOKE_LOG/home.png" -vf crop=1:1:503:595 -pix_fmt rgb24 -f rawvideo - | od -An -tx1)
        [[ ${button// /} == ad452a ]] && break
        (( SECONDS < deadline )) || { echo '首頁選影片按鈕未就緒' >&2; exit 1; }
        sleep .2 # wait: 輪詢
    done
    gui_sync
    xdotool mousemove --window "$window" 538 600 click 1
    wait_event SMOKE_FILE_LOADED
    xdotool mousemove --window "$window" 1128 50 click 1
    gui_sync
    xdotool mousemove --window "$window" 148 90 click 1
    gui_sync
    ffmpeg -y -loglevel error -f x11grab -video_size 1540x980 -i "$DISPLAY" -frames:v 1 "$SMOKE_LOG/loaded.png"
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/quality.png"
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/quality-small.png"
    gui_resize 1200 760
    xdotool mousemove --window "$window" 460 50 click 1
    hold_translation 1
    gui_forbid_event "$SMOKE_LOG/app.log" 'SMOKE_INLINE confirm_names'
    cancel_translation 460 1
    gui_forbid_event "$SMOKE_LOG/app.log" SMOKE_FILM_LOOKUP
    xdotool mousemove --window "$window" 50 90 click 1
    wait_event SMOKE_FILE_LOADED 2
    wait_event 'SMOKE_VIDEO_TRACK 2'
    test -f "$SMOKE_TMP/original.srt"
    grep -q 'Second track only' "$SMOKE_TMP/original.srt"
    touch "$SUBTRANS_SMOKE_AMBIGUOUS"
    xdotool mousemove --window "$window" 810 285 click 1
    wait_event 'SMOKE_INLINE film_input'
    background_lookup 1 1
    hold_translation 2
    wait_event SMOKE_NO_FILM
    gui_forbid_event "$SMOKE_LOG/app.log" 'SMOKE_INLINE confirm_names'
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/film-fallback.png"
    cancel_translation 458 2
    rm "$SUBTRANS_SMOKE_AMBIGUOUS"
    xdotool mousemove --window "$window" 810 285 click 1
    wait_event 'SMOKE_INLINE film_input' 2
    background_capture 1200x760 a
    gui_resize 980 660
    background_capture 980x660 a-small
    gui_resize 1200 760
    background_click 252 423 'SMOKE_BACKGROUND_B 0'
    background_click 930 480 'SMOKE_BACKGROUND_B 1'
    gui_resize 980 660
    background_click 893 480 'SMOKE_BACKGROUND_B 2'
    # 小視窗捲正文，底部操作列保持可見。
    gui_sync mousemove --window "$window" 350 500 click 5
    background_capture 980x660 b-small
    gui_sync mousemove --window "$window" 350 500 click 4
    gui_resize 1200 760
    background_capture 1200x760 b
    background_click 252 423 'SMOKE_BACKGROUND_B closed'
    background_click 715 423 'SMOKE_BACKGROUND_C 0'
    gui_resize 980 660
    background_click 320 485 'SMOKE_BACKGROUND_C 1'
    gui_sync mousemove --window "$window" 350 500 click 5 click 5
    background_capture 980x660 c-small
    gui_sync mousemove --window "$window" 350 500 click 4 click 4
    gui_resize 1200 760
    background_capture 1200x760 c
    background_click 715 423 'SMOKE_BACKGROUND_C closed'
    background_click 1010 50 'SMOKE_BACKGROUND_SOURCE web' 2
    background_click 905 50 'SMOKE_BACKGROUND_SOURCE own'
    gui_forbid_event "$SMOKE_LOG/app.log" SMOKE_FILM_READY
    xdotool type --clearmodifiers 'The night guard checks the last train before leaving the station.'
    xdotool key ctrl+Return
    wait_event SMOKE_FILM_READY
    xdotool windowfocus "$window" key Escape
    gui_sync
    [[ $(gui_event_count "$SMOKE_LOG/app.log" SMOKE_BACKGROUND_LOOKUP) == 1 ]]
    [[ $(gui_event_count "$SMOKE_LOG/app.log" SMOKE_TRANSLATION_STARTED) == 2 ]]
    gui_forbid_event "$SMOKE_LOG/app.log" SMOKE_FILM_APPLIED
    xdotool mousemove --window "$window" 810 285 click 1
    wait_event 'SMOKE_INLINE film_input' 3
    xdotool windowfocus "$window" key Escape
    gui_sync
    xdotool mousemove --window "$window" 810 285 click 1
    wait_event 'SMOKE_INLINE film_input' 4
    background_lookup 3 2
    wait_event SMOKE_FILM_READY 2
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/film.png"
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/film-small.png"
    xdotool windowfocus "$window" key Return
    hold_translation 3
    gui_resize 1200 760
    wait_event SMOKE_FILM_APPLIED
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/translating.png"
    cancel_translation 458 3
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/stopped.png"
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/stopped-small.png"
    gui_resize 1200 760
    xdotool mousemove --window "$window" 478 50 click 1
    wait_event SMOKE_TRANSLATION_STARTED 4
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/resumed.png"
    wait_event "SMOKE_SMART_OUTCOME 1 1 0"
    wait_event SMOKE_TRANSLATION_FINISHED 4
    ffmpeg -y -loglevel error -f x11grab -video_size 1540x980 -i "$DISPLAY" -frames:v 1 "$SMOKE_LOG/translated.png"
    # 只在合成影片的工作台改資料，每次重寫同一份測試進度並讀回。
    seed=$GUI_CLICK_SEED
    python3 - "$seed" > "$SMOKE_LOG/random-edits.txt" <<'PY'
import random, sys
rng = random.Random(int(sys.argv[1]))
actions = ["delete", "overwrite", "settings"]
rng.shuffle(actions)
for action in actions:
    print(action, rng.randrange(21, 91))
PY
    save_snapshot() {
        local saved
        saved=$(gui_event_count "$SMOKE_LOG/app.log" 'SMOKE_SAVED save')
        xdotool mousemove --window "$window" 775 50 click 1
        wait_event 'SMOKE_SAVED save' "$((saved + 1))"
        if [[ $# == 0 ]]; then return; fi
        python3 - "$SMOKE_TMP" "$action" "$value" "$1" <<'PY'
import json, pathlib, sys
root, action, value, key = sys.argv[1:]
def read(name):
    with (pathlib.Path(root) / name).open() as f:
        return json.load(f)
before, after = read("before.json"), read("review.json")
assert len(before["cues"]) == len(after["cues"]) == 1
cue = before["cues"][0]
if key == "ctrl+Return":
    if action == "settings":
        before["settings"]["advanced"]["smart_percent"] = int(value)
    else:
        cue["translation"] = "" if action == "delete" else "Replacement " + value
cue.pop("version")
after["cues"][0].pop("version")
for field in ["cues", "settings", "original_baseline", "video_path", "video_track"]:
    assert before[field] == after[field], (action, key, field)
PY
    }
    save_snapshot
    cp "$SMOKE_TMP/review.json" "$SMOKE_TMP/before.json"
    while read -r action value; do
        for key in Escape ctrl+Return; do
            echo "GUI_CLICK_SEED=$seed $action $value $key" >&2
            kind=edit
            if [[ $action == settings ]]; then kind=advanced; fi
            opened=$(gui_event_count "$SMOKE_LOG/app.log" "SMOKE_INLINE $kind")
            applied=$(gui_event_count "$SMOKE_LOG/app.log" "SMOKE_INLINE_SAVED $kind")
            if [[ $kind == edit ]]; then
                gui_sync mousemove --window "$window" 1078 540 click 5 click 5 click 5
                xdotool mousemove --window "$window" 1018 696 click 1
            else
                xdotool mousemove --window "$window" 1160 98 click 1
            fi
            wait_event "SMOKE_INLINE $kind" "$((opened + 1))"
            xdotool key ctrl+a
            case $action in
                delete) xdotool key BackSpace ;;
                overwrite) xdotool type --clearmodifiers "Replacement $value" ;;
                settings)
                    python3 - "$SMOKE_TMP/before.json" "$value" <<'PY' | xclip -selection clipboard -i
import json, sys
with open(sys.argv[1]) as f:
    settings = json.load(f)["settings"]["advanced"]
settings["smart_percent"] = int(sys.argv[2])
print(json.dumps(settings))
PY
                    xdotool key ctrl+v ;;
            esac
            gui_sync key "$key"
            if [[ $key == ctrl+Return ]]; then
                wait_event "SMOKE_INLINE_SAVED $kind" "$((applied + 1))"
            fi
            save_snapshot "$key"
        done
        gui_sync key ctrl+z
        save_snapshot undo
    done < "$SMOKE_LOG/random-edits.txt"
    xdotool mousemove --window "$window" 1078 540 click 5 click 5 click 5
    gui_sync
    ffmpeg -y -loglevel error -f x11grab -video_size 1540x980 -i "$DISPLAY" -frames:v 1 "$SMOKE_LOG/scrolled.png"
    edits=$(gui_event_count "$SMOKE_LOG/app.log" 'SMOKE_INLINE edit')
    writes=$(gui_event_count "$SMOKE_LOG/app.log" 'SMOKE_INLINE_SAVED edit')
    xdotool mousemove --window "$window" 1018 696 click 1
    wait_event 'SMOKE_INLINE edit' "$((edits + 1))"
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/edit.png"
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/edit-small.png"
    gui_resize 1200 760
    xdotool windowfocus "$window" key ctrl+a ctrl+c
    gui_sync
    [[ $(xclip -selection clipboard -o) == '模擬翻譯 0' ]]
    xdotool type --clearmodifiers 'Edited translation'
    xdotool key ctrl+Return
    wait_event 'SMOKE_INLINE_SAVED edit' "$((writes + 1))"
    xdotool mousemove --window "$window" 588 50 click 1
    wait_event SMOKE_FINAL_REVIEW
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/final-review.png"
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/final-review-small.png"
    # 一進終審就看到要選的句子，不必先切清單。
    xdotool mousemove --window "$window" 740 252 click 1
    wait_event 'SMOKE_INLINE edit' "$((edits + 2))"
    xdotool key ctrl+a
    xdotool type --clearmodifiers 'Edited translation revised'
    xdotool key ctrl+Return
    wait_event 'SMOKE_INLINE_SAVED edit' "$((writes + 2))"
    wait_event 'SMOKE_FINAL_PASS 1 true'
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/pass-complete.png"
    # 取消確認後仍能直接匯出，不能默默補成使用者確認過。
    xdotool mousemove --window "$window" 905 252 click 1
    wait_event 'SMOKE_FINAL_REOPEN 1'
    gui_forbid_event "$SMOKE_LOG/app.log" SMOKE_COMPLETION
    xdotool mousemove --window "$window" 866 630 click 1
    wait_event SMOKE_PASSED_EXPORT
    grep -q 'Edited translation revised' "$SMOKE_TMP/final.srt"
    grep -q '00:00:01,000 --> 00:00:02,000' "$SMOKE_TMP/final.srt"
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/export-unconfirmed.png"
    xdotool mousemove --window "$window" 55 632 click 1
    wait_event 'SMOKE_FINAL_BACK workbench'
    wait_event 'SMOKE_COMPLETION workbench 1'
    gui_completion_after_export "$SMOKE_LOG/app.log" workbench 1
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/workbench-completed-small.png"
    xdotool mousemove --window "$window" 796 290 click 1
    wait_event 'SMOKE_COMPLETION_DETAILS true'
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/workbench-completed-details.png"
    xdotool mousemove --window "$window" 796 290 click 1
    wait_event 'SMOKE_COMPLETION_DETAILS false'
    gui_resize 1200 760
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/workbench-completed.png"
    gui_resize 980 660
    cp "$SMOKE_TMP/final.srt" "$SMOKE_TMP/formal-before-edit.srt"
    xdotool mousemove --window "$window" 588 50 click 1
    wait_event SMOKE_FINAL_RESUME
    completions=$(gui_event_count "$SMOKE_LOG/app.log" 'SMOKE_COMPLETION workbench')
    xdotool windowfocus "$window" key p
    wait_event 'SMOKE_FINAL_ANSWER 1 Keep'
    # 自己改過的句子也能換回原本譯文，復原後回到手改的字。
    xdotool mousemove --window "$window" 200 390 click 1
    wait_event 'SMOKE_FINAL_ANSWER 1 Before'
    xdotool key ctrl+z
    gui_sync
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/answer-undone.png"
    xdotool mousemove --window "$window" 258 153 click 1
    wait_event 'SMOKE_FINAL_FILTER all 1'
    xdotool mousemove --window "$window" 55 632 click 1
    wait_event 'SMOKE_FINAL_BACK workbench' 2
    wait_event 'SMOKE_COMPLETION_STALE workbench'
    [[ $(gui_event_count "$SMOKE_LOG/app.log" 'SMOKE_COMPLETION workbench') == "$completions" ]]
    cmp "$SMOKE_TMP/formal-before-edit.srt" "$SMOKE_TMP/final.srt"
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/workbench-completed-stale.png"
    xdotool mousemove --window "$window" 588 50 click 1
    wait_event 'SMOKE_FINAL_RESUME All 1'
    saved=$(gui_event_count "$SMOKE_LOG/app.log" 'SMOKE_SAVED save')
    xdotool mousemove --window "$window" 250 632 click 1
    wait_event 'SMOKE_SAVED save' "$((saved + 1))"
    python3 - "$SMOKE_TMP/review.json" <<'PY'
import json, sys
with open(sys.argv[1]) as file:
    progress = json.load(file)["final_review_progress"]
assert list(progress["passes"]) == ["1"] and not progress["decisions"]
PY
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/final-all.png"
    xdotool mousemove --window "$window" 422 510 click 1
    wait_event 'SMOKE_FINAL_PASS 1 false'
    xdotool mousemove --window "$window" 55 632 click 1
    wait_event 'SMOKE_FINAL_BACK workbench' 3
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/exported.png"
    xdotool mousemove --window "$window" 925 285 click 1
    gui_sync
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/history.png"
    gui_resize 1200 760
    xdotool mousemove --window "$window" 1150 279 click 1
    gui_sync
    outcomes=$(gui_event_count "$SMOKE_LOG/app.log" "SMOKE_SMART_OUTCOME 0 0 0")
    xdotool mousemove --window "$window" 70 485 click 1
    wait_event 'SMOKE_SMART_OUTCOME 0 0 0' "$((outcomes + 1))"
    wait_event SMOKE_TRANSLATION_FINISHED 5
    xdotool mousemove --window "$window" 870 362 click 1
    gui_sync
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/smart-complete.png"
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/smart-complete-small.png"
    gui_resize 1200 760
    # Switch to the retained story workflow through the advanced settings editor.
    opened=$(gui_event_count "$SMOKE_LOG/app.log" 'SMOKE_INLINE advanced')
    applied=$(gui_event_count "$SMOKE_LOG/app.log" 'SMOKE_INLINE_SAVED advanced')
    xdotool mousemove --window "$window" 590 98 click 1
    wait_event 'SMOKE_INLINE advanced' "$((opened + 1))"
    xdotool windowfocus "$window" key ctrl+a ctrl+c
    gui_sync
    xclip -selection clipboard -o > "$SMOKE_TMP/advanced.json"
    python3 - "$SMOKE_TMP/advanced.json" <<'PYJSON'
import json, sys
path = sys.argv[1]
with open(path) as source:
    settings = json.load(source)
settings['review_v10'] = False
settings['review_v11'] = False
with open(path, 'w') as output:
    json.dump(settings, output)
PYJSON
    xclip -selection clipboard -i "$SMOKE_TMP/advanced.json"
    xdotool windowfocus "$window" key ctrl+v ctrl+Return
    wait_event 'SMOKE_INLINE_SAVED advanced' "$((applied + 1))"
    xdotool mousemove --window "$window" 200 245 click 1
    gui_sync
    finished_count=$(gui_event_count "$SMOKE_LOG/app.log" SMOKE_TRANSLATION_FINISHED)
    xdotool mousemove --window "$window" 468 50 click 1
    # Keep the original 12 + 25 second budget for both milestones.
    deadline=$((SECONDS + 37))
    wait_for_v11() {
        while true; do
            local errors found
            errors=$(gui_event_count "$SMOKE_LOG/app.log" SMOKE_JOB_ERROR) || exit 1
            (( errors == 0 )) || return 1
            found=$(gui_event_count "$SMOKE_LOG/app.log" "$1") || return 1
            (( found == 0 )) || return 0
            if ! kill -0 "$app" 2>/dev/null || (( SECONDS > deadline )); then
                gui_probe_wait "$1" 1 "$SECONDS"
                return 1
            fi
            sleep .2 # wait: 輪詢
        done
    }
    wait_for_v11 SMOKE_V11_STORY
    kill -STOP "$SMOKE_MOCK_PID"
    gui_sync
    ensure_running() {
        local completed finished
        completed=$(gui_event_count "$SMOKE_LOG/app.log" SMOKE_V11_COMPLETE) || exit 1
        finished=$(gui_event_count "$SMOKE_LOG/app.log" SMOKE_TRANSLATION_FINISHED) || exit 1
        if (( completed > 0 || finished > finished_count )); then
            printf 'Work finished before the running capture\n' >&2
            exit 1
        fi
    }
    ensure_running
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/v11-running.png"
    sleep .5 # wait: 比較兩張動畫截圖需要時間差
    ensure_running
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/v11-running-later.png"
    gui_resize 980 660
    ensure_running
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/v11-running-small.png"
    sleep .5 # wait: 比較兩張動畫截圖需要時間差
    ensure_running
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/v11-running-small-later.png"
    gui_resize 1200 760
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 12 -i "$DISPLAY+172,110" -t 3 -c:v mpeg4 "$SMOKE_LOG/v11-running.mp4"
    ensure_running
    kill -CONT "$SMOKE_MOCK_PID"
    wait_for_v11 SMOKE_V11_COMPLETE
    gui_sync
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/v11.png"
    xdotool mousemove --window "$window" 73 175 click 1
    gui_sync
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/v11-settings.png"
    xdotool mousemove --window "$window" 220 205 click 1
    deadline=$((SECONDS + 5))
    wait_for_v11 SMOKE_CHINESE_PUNCTUATION\ ON
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/v11-settings-small.png"
    xdotool mousemove --window "$window" 170 205 click 1
    deadline=$((SECONDS + 5))
    wait_for_v11 SMOKE_CHINESE_PUNCTUATION\ OFF
    xdotool mousemove --window "$window" 770 354 click 1
    wait_event "SMOKE_V11_DEPTH 4"
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/v11-semantic-small.png"
    gui_resize 1200 760
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$SMOKE_LOG/v11-semantic.png"
    exit
fi
unset SUBTRANS_CREW_SMOKE VK_DRIVER_FILES GUI_LOADING_ONLY GUI_LOADING_VIDEO GUI_SETTINGS_ONLY SUBTRANS_JOURNEY_LEGACY SMOKE_ASR_VIDEO SMOKE_ASR_OUTPUT SUBTRANS_SMOKE_VIDEO_RACE_FILE
for icd in /usr/share/vulkan/icd.d/lvp_icd.json /usr/share/vulkan/icd.d/lvp_icd.x86_64.json; do
    if [[ -r $icd ]]; then
        export VK_DRIVER_FILES="$icd"
        break
    fi
done
if [[ -z ${VK_DRIVER_FILES:-} || ! -r $VK_DRIVER_FILES ]]; then
    printf 'Missing Mesa lavapipe Vulkan ICD\n' >&2
    exit 1
fi
source scripts/gui-run.sh
suite=gui-smoke
if [[ ${1:-} == --crew-only ]]; then suite=gui-crew-smoke; fi
if [[ ${1:-} == --preview-only ]]; then suite=gui-preview-smoke; fi
SMOKE_LOG=$(gui_run_dir "$suite")
export SMOKE_LOG
export GUI_CLICK_SEED=${GUI_CLICK_SEED:-${GITHUB_RUN_ID:-$RANDOM}}
[[ $GUI_CLICK_SEED =~ ^[0-9]+$ ]]
echo "GUI_CLICK_SEED=$GUI_CLICK_SEED" >&2
SMOKE_TMP=$(mktemp -d)
export SMOKE_TMP
cleanup() {
    local status=$?
    if [[ -n ${SMOKE_MOCK_PID:-} ]]; then kill -CONT "$SMOKE_MOCK_PID" 2>/dev/null || true; fi
    jobs -pr | xargs -r kill 2>/dev/null || true
    wait
    if (( status )); then find "$SMOKE_LOG" -name '*session.log' -print0 | while IFS= read -r -d '' session; do gui_failure_reasons "$session"; done >&2; fi
    gui_remove_tmp "$SMOKE_TMP" || exit 1
}
trap cleanup EXIT
trap "exit 143" TERM
export XDG_RUNTIME_DIR="$SMOKE_TMP/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"
for cmd in Xvfb xvfb-run xdotool ffmpeg ffprobe dbus-run-session timeout cargo xwininfo xauth python3 xclip; do command -v "$cmd" >/dev/null; done
mkdir -p "$SMOKE_TMP/bin"
cat > "$SMOKE_TMP/bin/zenity" <<'ZENITY'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$SMOKE_LOG/dialogs.log"
case "$*" in
  *--version*) echo '4.0';;
  *'選擇含有內嵌字幕的影片'*) echo "$SMOKE_TMP/input.mkv";;
  *'選擇影片、音訊或字幕檔'*)
    if [[ ${GUI_LOADING_VIDEO:-} == 1 ]]; then
        echo "$SMOKE_TMP/input.mkv"
    elif [[ ${GUI_LOADING_ONLY:-} == 1 ]]; then
        case $(grep -cF '選擇影片、音訊或字幕檔' "$SMOKE_LOG/dialogs.log") in
            1) exit 1 ;;
            2) echo "$SMOKE_TMP/missing.srt" ;;
            3) echo "$SMOKE_TMP/slow.srt" ;;
            *) exit 1 ;;
        esac
    else
        echo "${SMOKE_ASR_VIDEO:-$SMOKE_TMP/second.srt}"
    fi ;;
  *'匯入原文 SRT'*) echo "$SMOKE_TMP/second.srt";;
  *另存逐字稿*.txt*) echo "$SMOKE_TMP/transcript.txt";;
  *另存逐字稿*.srt*) echo "$SMOKE_TMP/transcript.srt";;
  *'另存原文字幕'*) echo "${SMOKE_ASR_OUTPUT:-$SMOKE_TMP/original.srt}";;
  *'儲存專案'*) echo "$SMOKE_TMP/review.json";;
  *'尚未儲存的變更'*) echo '捨棄變更';;
  *'正式匯出 SRT'*) [[ "$*" != *草稿* && "$*" == *".srt"* ]] || exit 1; echo "$SMOKE_TMP/final.srt";;
  *'輸出譯文 SRT'*) if [[ ${SUBTRANS_JOURNEY_SMOKE:-} ]]; then echo "$SMOKE_TMP/journey-export.srt"; else echo "$SMOKE_TMP/export.srt"; fi;;
  *) exit 1;;
esac
ZENITY
chmod +x "$SMOKE_TMP/bin/zenity"
if [[ ${1:-} == --preview-only ]]; then
    for cue in {1..44}; do
        start=$((cue * 3))
        end=$((start + 2))
        line="This is a sample line for scene $cue."
        if [[ $cue == 1 ]]; then line+=' Leave the key outside the back door before the rain starts, then wait beside the empty garden shed until I come back.'; fi
        printf '%d\n00:%02d:%02d,000 --> 00:%02d:%02d,000\n%s\n\n' \
            "$cue" "$((start / 60))" "$((start % 60))" "$((end / 60))" "$((end % 60))" "$line"
    done > "$SMOKE_TMP/second.srt"
else
cat > "$SMOKE_TMP/first.srt" <<'SRT'
1
00:00:01,000 --> 00:00:02,000
First track only
SRT
cat > "$SMOKE_TMP/second.srt" <<'SRT'
1
00:00:01,000 --> 00:00:02,000
Second track only
SRT
ffmpeg -hide_banner -loglevel error -f lavfi -i color=size=320x240:rate=1:duration=3 -i "$SMOKE_TMP/first.srt" -i "$SMOKE_TMP/second.srt" -map 0 -map 1 -map 2 -map 1 -map 1 -map 1 -map 1 -map 1 -metadata:s:s:0 language=jpn -metadata:s:s:1 language=eng -c:v mpeg4 -c:s srt "$SMOKE_TMP/input.mkv"
sha256sum "$SMOKE_TMP/input.mkv" > "$SMOKE_TMP/hash"
fi
: > "$SMOKE_LOG/dialogs.log"
: > "$SMOKE_LOG/build.log"
if [[ ${1:-} != --mock-built && ${1:-} != --crew-only ]]; then
    cargo build --example mock --locked --offline >> "$SMOKE_LOG/build.log" 2>&1
fi
# Resolve once, before any window startup timeout. Core tests build concurrently.
SMOKE_APP=$(gui_build_app "$SMOKE_LOG/build.log")
[[ -x $SMOKE_APP ]]
export SMOKE_APP
if [[ ${1:-} == --crew-only ]]; then
    unset WAYLAND_DISPLAY
    SUBTRANS_CREW_SMOKE=1 SUBTRANS_JOURNEY_SMOKE=1 SUBTRANS_SMOKE_ENDPOINT=http://127.0.0.1:1/v1/chat/completions \
        timeout 45s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' python3 -B scripts/check_crew.py
    exit
fi
unset SUBTRANS_MOCK_PREVIEW_HOLD SUBTRANS_PREVIEW_SMOKE
if [[ ${1:-} == --preview-only ]]; then
    export SUBTRANS_MOCK_PREVIEW_HOLD="$SMOKE_TMP/preview-hold"
    unset SUBTRANS_MOCK_FAST_FILE SUBTRANS_MOCK_LOG
fi
export SUBTRANS_MOCK_MODELS_FILE="$SMOKE_TMP/models-mode"
export SUBTRANS_MOCK_JOURNEY_FILE="$SMOKE_TMP/journey-smart"
target/debug/examples/mock 0 2> "$SMOKE_TMP/port" &
export SMOKE_MOCK_PID=$!
for n in {1..100}; do [[ -s $SMOKE_TMP/port ]] && break; sleep .1; done # wait: 輪詢
[[ $(cat "$SMOKE_TMP/port") =~ ^[0-9]+$ ]]
if [[ ${1:-} != --loading-only && ${1:-} != --journey-only && ${1:-} != --asr-only && ${1:-} != --settings-only && ${1:-} != --preview-only ]]; then
    TMPDIR="$SMOKE_TMP" timeout 120s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' "$0" --inside > "$SMOKE_LOG/session.log" 2>&1 &
    if ! wait "$!"; then
        printf "GUI smoke failed; see %s/session.log and app.log\n" "$SMOKE_LOG" >&2
        exit 1
    fi
fi
export PATH="$SMOKE_TMP/bin:$PATH"
export SUBTRANS_SMOKE_ENDPOINT="http://127.0.0.1:$(cat "$SMOKE_TMP/port")/v1/chat/completions"
unset SUBTRANS_SMOKE_FILE WAYLAND_DISPLAY
export GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11
if [[ ${1:-} == --preview-only ]]; then
    TMPDIR="$SMOKE_TMP" timeout 100s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' \
        ./scripts/gui-preview.sh > "$SMOKE_LOG/journey-session.log" 2>&1
    exit
fi
if [[ ${1:-} == --settings-only ]]; then
    GUI_SETTINGS_ONLY=1 TMPDIR="$SMOKE_TMP" timeout 120s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' ./scripts/gui-journey-smoke.sh > "$SMOKE_LOG/journey-session.log" 2>&1
    exit
fi
if [[ ${1:-} == --loading-only || $# == 0 || ${1:-} == --mock-built ]]; then
    mkdir -p "$SMOKE_LOG/loading/video"
    mkfifo "$SMOKE_TMP/slow.srt" "$SMOKE_TMP/hold-video"
    GUI_LOADING_ONLY=1 SMOKE_LOG="$SMOKE_LOG/loading" TMPDIR="$SMOKE_TMP" \
        timeout 60s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' ./scripts/gui-journey-smoke.sh > "$SMOKE_LOG/loading/journey-session.log" 2>&1
    mkdir "$SMOKE_TMP/slow-video"
    cat > "$SMOKE_TMP/slow-video/ffmpeg" <<'VIDEO_TOOL'
#!/usr/bin/env bash
set -euo pipefail
tool=$REAL_FFMPEG
if [[ ${0##*/} == ffprobe ]]; then tool=$REAL_FFPROBE; fi
if [[ " $* " == *" $SMOKE_TMP/input.mkv "* ]]; then
    case " $* " in
        *' -show_streams '*) stage=probe ;;
        *' -f srt pipe:1 '*) stage=extract ;;
        *' -frames:v 1 '*) stage=preview ;;
        *' stream=avg_frame_rate,r_frame_rate '*) stage=fps-rate ;;
        *' -show_packets '*) stage=fps ;;
        *) exit 1 ;;
    esac
    fixture=$(cat "$SMOKE_LOG/case")
    echo "$stage" >> "$SMOKE_LOG/$fixture.commands"
    if [[ $stage == "$fixture" ]]; then
        echo "$$" > "$SMOKE_LOG/$stage.pid"
        exec "$tool" -v error -i "$SMOKE_TMP/hold-video"
    fi
fi
exec "$tool" "$@"
VIDEO_TOOL
    chmod +x "$SMOKE_TMP/slow-video/ffmpeg"
    ln -s ffmpeg "$SMOKE_TMP/slow-video/ffprobe"
    REAL_FFMPEG="$(command -v ffmpeg)" REAL_FFPROBE="$(command -v ffprobe)" PATH="$SMOKE_TMP/slow-video:$PATH" \
    GUI_LOADING_VIDEO=1 SUBTRANS_SMOKE_VIDEO_RACE_FILE="$SMOKE_LOG/loading/video/case" \
    SMOKE_LOG="$SMOKE_LOG/loading/video" TMPDIR="$SMOKE_TMP" \
        timeout 90s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' ./scripts/gui-journey-smoke.sh > "$SMOKE_LOG/loading/video/journey-session.log" 2>&1
    [[ ${1:-} != --loading-only ]] || exit 0
fi
# Exercise the actual picker and FFmpeg, substituting only the recognizer.
mkdir -p "$SMOKE_LOG/asr"
ffmpeg -v error -f lavfi -i color=s=320x240:d=8 -f lavfi -i sine=f=330:d=8 -f lavfi -i sine=f=880:d=8 \
    -map 0:v -map 1:a -map 2:a -metadata:s:a:0 language=eng -metadata:s:a:1 language=jpn \
    -c:v mpeg4 -c:a pcm_s16le "$SMOKE_TMP/雙音軌.mkv"
cat > "$SMOKE_TMP/bin/cohere-test-cli" <<'COHERE'
#!/usr/bin/env python3
import json, os, pathlib, struct, sys, time, wave
def wait_capture(stage):
    captured = pathlib.Path(os.environ["SMOKE_LOG"]) / (stage + "-captured")
    for _ in range(300):
        if captured.exists():
            return
        time.sleep(.1) # wait: 輪詢
    raise TimeoutError(stage)

def show(stage, done, total, **details):
    snapshot = dict(stage=stage, done=done, total=total, **details)
    pathlib.Path("asr-live.json").write_text(json.dumps(snapshot))

if sys.argv[1:] == ["prepare", "jpn"]:
    show("download", 1750000000, 4300000000)
    wait_capture("download")
    sys.exit(0)
assert sys.argv[1:] == ["transcribe", "jpn"]
with wave.open("audio.wav") as wav:
    assert (wav.getframerate(), wav.getnchannels()) == (16000, 1)
    samples = struct.unpack("<16000h", wav.readframes(16000))
assert 879 <= sum(a < 0 <= b for a, b in zip(samples, samples[1:])) <= 881
device = pathlib.Path("asr-device.txt")
device.write_text("probe")
wait_capture("probe")
device.write_text("rocm")
show("speech", 4800, 8000, cues=1, latest="Second audio track")
wait_capture("speech")
show("speech", 0, 8000, cues=0, latest="")
device.write_text("cpu-low-vram")
wait_capture("fallback")
show("speech", 8000, 8000, cues=1, latest="Second audio track")
pathlib.Path("speech.srt").write_text("1\n00:00:00,300 --> 00:00:01,500\nSecond audio track\n")
COHERE
chmod +x "$SMOKE_TMP/bin/cohere-test-cli"
# Hold the first probe until both loading views have been captured.
mkdir -p "$SMOKE_TMP/probe"
cat > "$SMOKE_TMP/probe/ffprobe" <<'PROBE'
#!/usr/bin/env bash
if [[ ${!#} == "$SMOKE_ASR_VIDEO" ]]; then
    for _ in {1..300}; do
        [[ -f "$SMOKE_LOG/loading-captured" ]] && break
        sleep .1 # wait: 輪詢
    done
fi
exec "$REAL_FFPROBE" "$@"
PROBE
chmod +x "$SMOKE_TMP/probe/ffprobe"
REAL_FFPROBE="$(command -v ffprobe)" PATH="$SMOKE_TMP/probe:$PATH" \
SUBTRANS_RECOVERY_SMOKE=1 XDG_DATA_HOME="$SMOKE_TMP/asr-data" SMOKE_ASR_OUTPUT="$SMOKE_TMP/原文.srt" SMOKE_ASR_VIDEO="$SMOKE_TMP/雙音軌.mkv" XDG_CACHE_HOME="$SMOKE_TMP/cache" SMOKE_LOG="$SMOKE_LOG/asr" TMPDIR="$SMOKE_TMP" \
    timeout 100s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' ./scripts/gui-journey-smoke.sh > "$SMOKE_LOG/asr/journey-session.log" 2>&1
[[ ${1:-} != --asr-only ]] || exit 0
mkdir -p "$SMOKE_LOG/legacy"
SUBTRANS_JOURNEY_LEGACY=1 SMOKE_LOG="$SMOKE_LOG/legacy" TMPDIR="$SMOKE_TMP" timeout 240s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' ./scripts/gui-journey-smoke.sh > "$SMOKE_LOG/legacy/journey-session.log" 2>&1
rm -f "$SMOKE_TMP/journey-export.srt"
SUBTRANS_LEGACY_LOG="$SMOKE_LOG/legacy" TMPDIR="$SMOKE_TMP" timeout 300s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' ./scripts/gui-journey-smoke.sh > "$SMOKE_LOG/journey-session.log" 2>&1
sha256sum -c "$SMOKE_TMP/hash"
printf 'GUI smoke passed\n'
