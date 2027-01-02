#!/usr/bin/env bash
set -euo pipefail
source scripts/gui-assertions.sh
source scripts/gui-probe.sh
export SUBTRANS_JOURNEY_SMOKE=1
"$SMOKE_APP" gui_tests::gui_smoke --ignored --exact --nocapture >"$SMOKE_LOG/journey.log" 2>&1 &
app=$!
gui_probe_start "$SMOKE_LOG" "$SMOKE_LOG/journey.log" "${0##*/}"
stop_video_holds() {
    [[ ${GUI_LOADING_VIDEO:-} == 1 ]] || return 0
    local record pid
    for record in "$SMOKE_LOG/"*.pid; do
        [[ -s $record ]] || continue
        read -r pid < "$record"
        if [[ $pid =~ ^[1-9][0-9]*$ ]] && grep -zFxq -- "$SMOKE_TMP/hold-video" "/proc/$pid/cmdline" 2>/dev/null; then
            kill -KILL "$pid" 2>/dev/null || true
        fi
    done
}
trap 'gui_probe_exit "$?"; stop_video_holds; kill -CONT "$SMOKE_MOCK_PID" 2>/dev/null || true; kill "$app" ${operation_recording:-} ${translation_recording:-} 2>/dev/null || true' EXIT
wait_event() {
    gui_probe_wait "$1" "${2:-1}" "$((SECONDS + 40))"
    gui_sync
}
for n in {1..150}; do
    window=$(xwininfo -root -tree | awk '/1200x760/ {print $1; exit}')
    [[ -n $window ]] && break
    kill -0 "$app" 2>/dev/null || { cat "$SMOKE_LOG/journey.log" >&2; exit 1; }
    sleep .2 # wait: 輪詢
done
[[ -n ${window:-} ]]
xdotool windowsize "$window" 1200 760 windowmove "$window" 172 110
capture_frame() {
    local name=$1 size=$2 suffix=$3 deadline=$((SECONDS + 30)) path="$SMOKE_LOG/journey-$1$3.png"
    case "$name" in
        home|ready|glossary|working|reviewing|editing|verifying|review|done)
            while :; do
                ffmpeg -y -loglevel error -f x11grab -video_size "$size" -i "$DISPLAY+172,110" -frames:v 1 "$path"
                if python3 assets/cat/check_capture.py --ready "$path"; then break; fi
                kill -0 "$app" 2>/dev/null || { cat "$SMOKE_LOG/journey.log" >&2; exit 1; }
                if (( SECONDS >= deadline )); then printf 'Timed out waiting for crew image: %s\n' "$path" >&2; exit 1; fi
                sleep .2 # wait: 輪詢
            done
            ;;
        *)
            gui_sync
            ffmpeg -y -loglevel error -f x11grab -video_size "$size" -i "$DISPLAY+172,110" -frames:v 1 "$path"
            ;;
    esac
}
capture() {
    local name=$1
    gui_probe_capture "$name"
    capture_frame "$name" 1200x760 ""
    gui_resize 980 660
    capture_frame "$name" 980x660 -small
    gui_resize 1200 760
}
wait_event 'SMOKE_JOURNEY home'
choose_file() { xdotool windowfocus "$window" mousemove --window "$window" 200 538 click 1; }
if [[ ${GUI_LOADING_VIDEO:-} == 1 ]]; then
    log="$SMOKE_LOG/journey.log"
    cancel_video() {
        local cancelled homes loading event
        cancelled=$(gui_event_count "$log" SMOKE_FILE_CANCELLED)
        homes=$(gui_event_count "$log" 'SMOKE_JOURNEY_STAGE home')
        loading=$(gui_event_count "$log" SMOKE_FILE_LOADING)
        xdotool mousemove --window "$window" 305 539 click 1
        local deadline=$((SECONDS + 5))
        gui_probe_wait SMOKE_FILE_CANCELLED "$((cancelled + 1))" "$deadline"
        gui_probe_wait 'SMOKE_JOURNEY_STAGE home' "$((homes + 1))" "$deadline"
        [[ $(gui_event_count "$log" SMOKE_FILE_LOADING) == "$loading" ]]
        for event in SMOKE_FILE_LOADED SMOKE_FILE_FAILED SMOKE_ASR_PICKER SMOKE_VIDEO_TRACK 'SMOKE_JOURNEY ready'; do
            gui_forbid_event "$log" "$event"
        done
        sha256sum -c "$SMOKE_TMP/hash"
    }
    expected=
    elapsed=0
    for stage in probe extract preview fps-rate fps; do
        echo "$stage" > "$SMOKE_LOG/case"
        expected+="$stage"$'\n'
        case $stage in
            probe) label='尋找影片字幕軌'; tool=$REAL_FFPROBE ;;
            extract) label='取出影片字幕'; tool=$REAL_FFMPEG ;;
            preview) label='整理影片與字幕'; tool=$REAL_FFMPEG ;;
            fps-rate|fps) label='整理影片與字幕'; tool=$REAL_FFPROBE ;;
        esac
        count=$(gui_event_count "$log" "SMOKE_FILE_LOADING $label")
        choose_file
        wait_event "SMOKE_FILE_LOADING $label" "$((count + 1))"
        elapsed=$((elapsed + 1))
        wait_event 'SMOKE_FILE_ELAPSED 1' "$elapsed"
        pid=$(cat "$SMOKE_LOG/$stage.pid")
        [[ $pid =~ ^[1-9][0-9]*$ ]]
        [[ /proc/$pid/exe -ef $tool ]]
        capture "$stage"
        cancel_video
        if kill -0 "$pid" 2>/dev/null; then
            printf '取消後程序尚未回收：%s (%s)\n' "$stage" "$pid" >&2
            exit 1
        fi
        diff -u <(printf '%s' "$expected") "$SMOKE_LOG/$stage.commands"
    done
    echo race > "$SMOKE_LOG/case"
    choose_file
    wait_event SMOKE_FILE_RESULT_PENDING
    diff -u <(printf '%s' "$expected") "$SMOKE_LOG/race.commands"
    cancel_video
    wait_event SMOKE_FILE_PROJECT_PRESERVED
    echo reopen > "$SMOKE_LOG/case"
    choose_file
    wait_event 'SMOKE_VIDEO_TRACK 2'
    wait_event SMOKE_FILE_LOADED
    wait_event 'SMOKE_JOURNEY ready'
    diff -u <(printf '%s' "$expected") "$SMOKE_LOG/reopen.commands"
    [[ $(gui_event_count "$log" SMOKE_FILE_LOADED) == 1 ]]
    [[ $(gui_event_count "$log" SMOKE_FILE_CANCELLED) == "$((elapsed + 1))" ]]
    [[ $(gui_event_count "$SMOKE_LOG/dialogs.log" '選擇影片、音訊或字幕檔') == "$((elapsed + 2))" ]]
    gui_loading_events "$log"
    # The wheel must move the track list, not the page under the pointer.
    xdotool mousemove --window "$window" 130 381 click 1
    gui_sync
    capture_frame tracks 1200x760 ""
    xdotool mousemove --window "$window" 200 510 click 5 click 5 click 5
    gui_sync
    capture_frame tracks-scrolled 1200x760 ""
    xdotool click 1
    wait_event 'SMOKE_VIDEO_TRACK 7'
    exit 0
fi
if [[ ${GUI_LOADING_ONLY:-} == 1 ]]; then
    choose_file
    wait_event SMOKE_FILE_CANCELLED
    choose_file
    wait_event SMOKE_FILE_FAILED
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_FILE_LOADED
    choose_file
    wait_event 'SMOKE_FILE_LOADING 讀取字幕檔' 2
    choose_file
    wait_event 'SMOKE_JOURNEY_STAGE reading'
    wait_event 'SMOKE_FILE_ELAPSED 1'
    capture loading
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_FILE_LOADED
    timeout 5s sh -c 'cat "$SMOKE_TMP/second.srt" > "$SMOKE_TMP/slow.srt"'
    wait_event SMOKE_FILE_LOADED
    wait_event 'SMOKE_JOURNEY ready'
    [[ $(gui_event_count "$SMOKE_LOG/dialogs.log" '選擇影片、音訊或字幕檔') == 3 ]]
    gui_loading_events "$SMOKE_LOG/journey.log"
    exit 0
fi
if [[ -n ${SMOKE_ASR_VIDEO:-} ]]; then
    xdotool windowfocus "$window" mousemove --window "$window" 200 538 click 1
    wait_event 'SMOKE_FILE_LOADING 尋找影片字幕軌'
    wait_event 'SMOKE_JOURNEY_STAGE reading'
    wait_event 'SMOKE_FILE_ELAPSED 1'
    capture loading
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_ASR_PICKER
    gui_loading_events "$SMOKE_LOG/journey.log"
    touch "$SMOKE_LOG/loading-captured"
    wait_event SMOKE_ASR_PICKER
    capture audio-tracks
    xdotool key Escape
    wait_event SMOKE_ASR_CANCELLED
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_FILE_LOADED
    xdotool mousemove --window "$window" 200 538 click 1
    wait_event SMOKE_ASR_PICKER 2
    # 選軌可能立即觸發對話框，須先保存對話框紀錄。
    cp "$SMOKE_LOG/dialogs.log" "$SMOKE_LOG/before-recognition.log"
    interactions="$SMOKE_LOG/recognition-inputs.log"
    : > "$interactions"
    xdotool() {
        gui_record_input "$interactions" "$@"
        command xdotool "$@"
    }
    command xdotool mousemove --window "$window" 500 335 click 1
    wait_event 'SMOKE_ASR_SELECTED 2'
    wait_event SMOKE_ASR_LIVE_DOWNLOAD
    capture audio-download
    touch "$SMOKE_LOG/download-captured"
    wait_event SMOKE_ASR_LIVE_EXTRACT
    capture audio-extract
    wait_event SMOKE_ASR_LIVE_EXTRACT 2
    wait_event 'SMOKE_ASR_DEVICE 正在測試可用的 GPU'
    touch "$SMOKE_LOG/probe-captured"
    wait_event 'SMOKE_ASR_DEVICE 正在用 AMD GPU'
    wait_event SMOKE_ASR_LIVE_SPEECH
    capture audio-rocm
    touch "$SMOKE_LOG/speech-captured"
    wait_event 'SMOKE_ASR_DEVICE 顯示卡記憶體不足，已改用 CPU 辨識'
    gui_forbid_event "$SMOKE_LOG/journey.log" 'SMOKE_ASR_DEVICE GPU 無法完成辨識'
    wait_event SMOKE_ASR_LIVE_SPEECH 2
    capture audio-fallback
    touch "$SMOKE_LOG/fallback-captured"
    wait_event SMOKE_FILE_LOADED
    wait_event 'SMOKE_JOURNEY ready'
    capture audio-ready
    gui_only_clicks "$interactions" 0
    gui_unchanged_dialogs "$SMOKE_LOG/before-recognition.log" "$SMOKE_LOG/dialogs.log"
    unset -f xdotool
    xdotool mousemove --window "$window" 320 324 click 1
    wait_event 'SMOKE_SAVED original'
    grep -Fq "Second audio track" "$SMOKE_ASR_OUTPUT"
    grep -Fq '00:00:00,300 --> 00:00:01,500' "$SMOKE_ASR_OUTPUT"
    grep -Fq -- "--filename=雙音軌.原文.srt" "$SMOKE_LOG/dialogs.log"
    xdotool mousemove --window "$window" 121 465 click 1
    wait_event 'SMOKE_TRANSCRIPT_CHECKED 1/1'
    capture transcript-review
    xdotool mousemove --window "$window" 360 300 click 1 key ctrl+a
    xdotool type --delay 25 "Reviewed audio track"
    xdotool mousemove --window "$window" 1050 157 click 1
    capture transcript-edit
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_TRANSCRIPT_CONFIRMED
    xdotool mousemove --window "$window" 1060 404 click 1
    wait_event 'SMOKE_TRANSCRIPT_CONFIRMED 0'
    capture transcript-done
    xdotool mousemove --window "$window" 145 324 click 1
    wait_event "SMOKE_SAVED transcript_txt"
    grep -Fxq "Reviewed audio track" "$SMOKE_TMP/transcript.txt"
    xdotool mousemove --window "$window" 229 324 click 1
    wait_event "SMOKE_SAVED transcript_srt"
    sed 's/Second audio track/Reviewed audio track/' "$SMOKE_ASR_OUTPUT" | cmp - "$SMOKE_TMP/transcript.srt"
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_TRANSLATION_STARTED
    xdotool mousemove --window "$window" 366 325 click 1
    wait_event SMOKE_CORRECTED_SOURCE
    wait_event SMOKE_TRANSLATION_STARTED
    wait_event SMOKE_TRANSLATION_FINISHED
    [[ $(gui_event_count "$SMOKE_LOG/journey.log" SMOKE_ASR_SELECTED) == 1 ]]
    [[ $(gui_event_count "$SMOKE_LOG/journey.log" SMOKE_TRANSLATION_STARTED) == 1 ]]
    exit 0
fi
capture home
# Record the real GUI interaction using the isolated synthetic sample.
ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 12 -i "$DISPLAY+172,110" -t 15 -c:v mpeg4 "$SMOKE_LOG/journey-operation.mp4" &
operation_recording=$!
xdotool mousemove --window "$window" 1130 32 click 1
wait_event 'SMOKE_JOURNEY_SETTINGS open'
capture home-settings
xdotool mousemove --window "$window" 299 296 click 1
wait_event 'SMOKE_SETTINGS_HELP model true'
capture settings-help
xdotool mousemove --window "$window" 299 296 click 1
wait_event 'SMOKE_SETTINGS_HELP model false'
if [[ -z ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then
    log="$SMOKE_LOG/journey.log"
    # The idle frame has the same model name but no notice next to it.
    notice_visible() {
        ffmpeg -v error -i "$1" -vf "crop=580:24:$2:376" -frames:v 1 -pix_fmt gray -f rawvideo - |
            python3 -c 'import sys; data=sys.stdin.buffer.read(); sys.exit(not (len(data)==580*24 and sum(v<185 for v in data)>180))'
    }
    if notice_visible "$SMOKE_LOG/journey-home-settings.png" 330; then
        echo '未操作時誤判有模型提示' >&2
        exit 1
    fi
    echo slow > "$SUBTRANS_MOCK_MODELS_FILE"
    xdotool mousemove --window "$window" 430 342 click 1
    wait_event SMOKE_LOCAL_STARTED
    xdotool click 1 mousemove --window "$window" 280 342 click 1
    wait_event SMOKE_LOCAL_FAILED
    [[ $(gui_event_count "$log" SMOKE_LOCAL_STARTED) == 1 ]]
    gui_forbid_event "$log" 'SMOKE_INLINE settings'
    capture settings-local-error
    notice_visible "$SMOKE_LOG/journey-settings-local-error.png" 330
    notice_visible "$SMOKE_LOG/journey-settings-local-error-small.png" 220
    for mode in offline loading empty multiple; do
        case $mode in
            offline) reason='無法連上本機模型服務' ;;
            loading) reason='本機模型正在載入' ;;
            empty) reason='本機服務目前沒有可用模型' ;;
            multiple) reason='本機服務有多個已載入模型' ;;
        esac
        echo "$mode" > "$SUBTRANS_MOCK_MODELS_FILE"
        count=$(gui_event_count "$log" SMOKE_LOCAL_FAILED)
        xdotool mousemove --window "$window" 430 342 click 1
        wait_event SMOKE_LOCAL_FAILED "$((count + 1))"
        grep -F SMOKE_LOCAL_FAILED "$log" | tail -1 | grep -F "model=mock endpoint=$SUBTRANS_SMOKE_ENDPOINT" | grep -Fq "$reason"
        capture_frame "settings-$mode" 1200x760 ""
        notice_visible "$SMOKE_LOG/journey-settings-$mode.png" 330
    done
    gui_forbid_event "$log" SMOKE_LOCAL_SUCCESS
    echo success > "$SUBTRANS_MOCK_MODELS_FILE"
    python3 -B scripts/check-model-buttons.py "$window" "$SMOKE_LOG"
    [[ $(gui_event_count "$log" "SMOKE_LOCAL_SUCCESS model=mock-alt endpoint=$SUBTRANS_SMOKE_ENDPOINT") == 16 ]]
    rm "$SUBTRANS_MOCK_MODELS_FILE"
fi
opened=$(gui_event_count "$SMOKE_LOG/journey.log" 'SMOKE_INLINE settings')
xdotool mousemove --window "$window" 280 342 click 1
wait_event 'SMOKE_INLINE settings' "$((opened + 1))"
capture settings-models
if [[ -z ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then
    xdotool mousemove --window "$window" 909 490 click 1
    wait_event 'SMOKE_TUNING_OPEN true'
    for point in '908 141' '793 220' '760 296' '787 370' '831 447'; do
        read -r x y <<< "$point"
        xdotool mousemove --window "$window" "$x" "$y" click 1
        gui_sync
    done
    wait_event 'SMOKE_TUNING_DRAFT' 5
    grep -Fq 'temperature: Some(0.3), thinking: Some(false), effort: None, top_p: Some(0.85), presence_penalty: Some(0.05), frequency_penalty: Some(0.1)' "$SMOKE_LOG/journey.log"
    capture model-controls
    xdotool mousemove --window "$window" 921 578 click 1
    wait_event 'SMOKE_TUNING_OPEN false'
fi
xdotool mousemove --window "$window" 300 390 click 1
gui_sync
xdotool mousemove --window "$window" 300 268 click 1 key ctrl+a ctrl+c
gui_sync
[[ $(xclip -selection clipboard -o) == mock-alt ]]
# Clear only the form fields; cancel leaves the original settings untouched.
xdotool mousemove --window "$window" 300 180 click 1 key ctrl+a BackSpace
xdotool mousemove --window "$window" 300 225 click 1
wait_event 'SMOKE_SETTINGS_HELP model_name true'
xdotool mousemove --window "$window" 300 295 click 1 key ctrl+a BackSpace
capture settings-input
xdotool key Escape
gui_sync
home_count=$(grep -cF 'SMOKE_JOURNEY home' "$SMOKE_LOG/journey.log")
xdotool mousemove --window "$window" 1120 32 click 1
wait_event 'SMOKE_JOURNEY_SETTINGS close'
wait_event 'SMOKE_JOURNEY home' "$((home_count + 1))"
[[ ${GUI_SETTINGS_ONLY:-} != 1 ]] || exit 0
capture home-v11
xdotool mousemove --window "$window" 200 538 click 1
wait_event 'SMOKE_JOURNEY ready'
wait_event 'SMOKE_JOURNEY_READY_VERSION 11'
capture ready
wait "$operation_recording"
operation_recording=
xdotool mousemove --window "$window" 1130 32 click 1
wait_event 'SMOKE_JOURNEY_SETTINGS open' 2
capture settings
ready_count=$(grep -cF 'SMOKE_JOURNEY ready' "$SMOKE_LOG/journey.log")
version_count=$(grep -cF 'SMOKE_JOURNEY_READY_VERSION 11' "$SMOKE_LOG/journey.log")
xdotool mousemove --window "$window" 1120 32 click 1
wait_event 'SMOKE_JOURNEY_SETTINGS close' 2
wait_event 'SMOKE_JOURNEY ready' "$((ready_count + 1))"
wait_event 'SMOKE_JOURNEY_READY_VERSION 11' "$((version_count + 1))"
capture ready-returned
touch "$SUBTRANS_MOCK_JOURNEY_FILE"
ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 12 -i "$DISPLAY+172,110" -t 15 -c:v mpeg4 "$SMOKE_LOG/journey-translation-operation.mp4" &
translation_recording=$!
kill -STOP "$SMOKE_MOCK_PID"
xdotool mousemove --window "$window" 200 590 click 1
wait_event 'SMOKE_JOURNEY working'
wait_event 'SMOKE_JOURNEY_STAGE glossary'
capture glossary
# Ignore the initial working frame that can precede glossary collection.
translated_frames=$(gui_event_count "$SMOKE_LOG/journey.log" 'SMOKE_JOURNEY_STAGE translating')
kill -CONT "$SMOKE_MOCK_PID"
if [[ ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then
    wait_event 'SMOKE_INLINE confirm_names'
    xdotool windowfocus "$window" key ctrl+Return
fi
# Hold the model as soon as the stage starts; syncing first could let it pass.
gui_probe_wait SMOKE_TRANSLATION_STARTED 1 "$((SECONDS + 40))"
gui_probe_wait 'SMOKE_JOURNEY_STAGE translating' "$((translated_frames + 1))" "$((SECONDS + 40))"
kill -STOP "$SMOKE_MOCK_PID"
gui_sync
if [[ ! ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then gui_forbid_event "$SMOKE_LOG/journey.log" 'SMOKE_INLINE confirm_names'; fi
xdotool mousemove --window "$window" 1140 112 click 1
wait_event 'SMOKE_FLOW_DETAILS closed'
xdotool mousemove --window "$window" 1140 112 click 1
wait_event 'SMOKE_FLOW_DETAILS open'
capture working
# Record both layouts while the model is held, so movement remains observable.
ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 15 -i "$DISPLAY+172,110" -t 3 -c:v mpeg4 "$SMOKE_LOG/journey-working.mp4"
gui_resize 980 660
ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -framerate 15 -i "$DISPLAY+172,110" -t 3 -c:v mpeg4 "$SMOKE_LOG/journey-working-small.mp4"
gui_resize 1200 760
wait "$translation_recording"
translation_recording=
kill -CONT "$SMOKE_MOCK_PID"
for stage in reviewing editing verifying; do
    gui_probe_wait "SMOKE_JOURNEY_STAGE $stage" 1 "$((SECONDS + 40))"
    kill -STOP "$SMOKE_MOCK_PID"
    capture "$stage"
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 15 -i "$DISPLAY+172,110" -t 1.5 -c:v mpeg4 "$SMOKE_LOG/journey-$stage.mp4"
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -framerate 15 -i "$DISPLAY+172,110" -t 1.5 -c:v mpeg4 "$SMOKE_LOG/journey-$stage-small.mp4"
    gui_resize 1200 760
    kill -CONT "$SMOKE_MOCK_PID"
done
wait_event 'SMOKE_TRANSLATION_FINISHED'
if [[ ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then
wait_event 'SMOKE_JOURNEY review'
wait_event 'SMOKE_JOURNEY_ISSUES 1'
capture review
issues_count=$(gui_event_count "$SMOKE_LOG/journey.log" 'SMOKE_JOURNEY_ISSUES 1')
xdotool mousemove --window "$window" 310 651 click 1
wait_event 'SMOKE_JOURNEY_DECIDE reject'
wait_event 'SMOKE_JOURNEY_ISSUES 1' "$((issues_count + 1))"
capture review-followup
xdotool mousemove --window "$window" 200 602 click 1
fi
wait_event 'SMOKE_JOURNEY done'
ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 15 -i "$DISPLAY+172,110" -t 3 -c:v mpeg4 "$SMOKE_LOG/journey-done.mp4"
capture done
if [[ ! ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then
    xdotool mousemove --window "$window" 804 189 click 1
    wait_event 'SMOKE_STATION 4'
    capture station
    xdotool mousemove --window "$window" 582 357 click 1
    wait_event 'SMOKE_METHOD prompt'
    capture prompt
    xdotool mousemove --window "$window" 650 357 click 1
    wait_event 'SMOKE_METHOD rules'
    capture rules
    xdotool mousemove --window "$window" 504 357 click 1
    wait_event 'SMOKE_METHOD overview'
    xdotool mousemove --window "$window" 1103 292 click 1
    wait_event 'SMOKE_STATION live'
    xdotool mousemove --window "$window" 564 110 click 1
    wait_event 'SMOKE_INSPECT Cues'
    xdotool mousemove --window "$window" 520 325 click 1
    wait_event 'SMOKE_INSPECT_CUE 1'
    capture cues
    xdotool mousemove --window "$window" 644 110 click 1
    wait_event 'SMOKE_INSPECT Batches'
    capture batches
    xdotool mousemove --window "$window" 1078 276 click 1
    wait_event 'SMOKE_INSPECT_FILTER model'
    xdotool mousemove --window "$window" 480 110 click 1
    wait_event 'SMOKE_INSPECT Route'
    # 只點瀏覽區。每次切換分頁都回到路線，確保下一個工站可見。
    seed=${GUI_CLICK_SEED:-${GITHUB_RUN_ID:-$RANDOM}}
    [[ $seed =~ ^[0-9]+$ ]]
    plan="$SMOKE_LOG/random-clicks.txt"
    python3 - "$seed" > "$plan" <<'PYTHON'
import random
import sys

rng = random.Random(int(sys.argv[1]))
for width, left, right in [(980, 374, 939), (1200, 449, 1159)]:
    actions = [*range(7), "Cues", "Batches"]
    rng.shuffle(actions)
    for action in actions:
        if isinstance(action, int):
            x = left + (2 * action + 1) * (right - left) // 14
            print(width, x + rng.randint(-10, 10), rng.randint(185, 198), "SMOKE_STATION", action + 1)
        else:
            for tab in [action, "Route"]:
                x = left + {"Route": 38, "Cues": 114, "Batches": 190}[tab]
                print(width, x + rng.randint(-12, 12), rng.randint(105, 114), "SMOKE_INSPECT", tab)
PYTHON
    log="$SMOKE_LOG/journey.log"
    first=$(( $(wc -l < "$log") + 1 ))
    size=1200
    while read -r width x y event; do
        if [[ $width != "$size" ]]; then
            if [[ $width == 980 ]]; then gui_resize 980 660; else gui_resize 1200 760; fi
            size=$width
        fi
        echo "GUI_CLICK_SEED=$seed width=$width x=$x y=$y $event" >&2
        before=$(gui_event_count "$log" "$event")
        gui_sync mousemove --window "$window" "$x" "$y" click 1
        [[ $(gui_event_count "$log" "$event") == $((before + 1)) ]]
    done < "$plan"
    tail -n "+$first" "$log" > "$SMOKE_LOG/random-clicks.log"
    for forbidden in SMOKE_FILE_LOADED SMOKE_TRANSLATION_STARTED SMOKE_FINAL_REVIEW SMOKE_PASSED_EXPORT; do
        gui_forbid_event "$SMOKE_LOG/random-clicks.log" "$forbidden"
    done
    xdotool mousemove --window "$window" 1103 292 click 1
    wait_event 'SMOKE_STATION live' 2
fi
python3 assets/cat/check_capture.py \
    "$SMOKE_LOG/journey-home.png" "$SMOKE_LOG/journey-home-small.png" \
    "$SMOKE_LOG/journey-ready.png" "$SMOKE_LOG/journey-ready-small.png" \
    "$SMOKE_LOG/journey-glossary.png" "$SMOKE_LOG/journey-glossary-small.png" \
    "$SMOKE_LOG/journey-working.png" "$SMOKE_LOG/journey-working-small.png" \
    "$SMOKE_LOG/journey-reviewing.png" "$SMOKE_LOG/journey-reviewing-small.png" \
    "$SMOKE_LOG/journey-editing.png" "$SMOKE_LOG/journey-editing-small.png" \
    "$SMOKE_LOG/journey-verifying.png" "$SMOKE_LOG/journey-verifying-small.png" \
    "${SUBTRANS_LEGACY_LOG:-$SMOKE_LOG}/journey-review.png" "${SUBTRANS_LEGACY_LOG:-$SMOKE_LOG}/journey-review-small.png" \
    "$SMOKE_LOG/journey-done.png" "$SMOKE_LOG/journey-done-small.png" \
    "$SMOKE_LOG/journey-working.mp4" "$SMOKE_LOG/journey-working-small.mp4" \
    "$SMOKE_LOG/journey-reviewing.mp4" "$SMOKE_LOG/journey-reviewing-small.mp4" \
    "$SMOKE_LOG/journey-editing.mp4" "$SMOKE_LOG/journey-editing-small.mp4" \
    "$SMOKE_LOG/journey-verifying.mp4" "$SMOKE_LOG/journey-verifying-small.mp4"
xdotool mousemove --window "$window" 200 580 click 1
if [[ ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then
    gui_sync
    xdotool mousemove --window "$window" 270 18 click 1
else
    wait_event SMOKE_FINAL_REVIEW
    capture final-review
    xdotool mousemove --window "$window" 258 153 click 1
    wait_event 'SMOKE_FINAL_FILTER all 1'
    capture final-all
    wait_event SMOKE_FINAL_SUGGESTION
    xdotool mousemove --window "$window" 160 730 click 1
    wait_event 'SMOKE_FINAL_BACK guide'
    xdotool mousemove --window "$window" 200 580 click 1
    wait_event 'SMOKE_FINAL_RESUME All 1'
    xdotool mousemove --window "$window" 65 153 click 1
    wait_event 'SMOKE_FINAL_FILTER disputed 1'
    xdotool mousemove --window "$window" 995 26 click 1
    wait_event 'SMOKE_FINAL_PANEL terms true'
    xdotool mousemove --window "$window" 995 26 click 1
    wait_event 'SMOKE_FINAL_PANEL terms false'
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_FINAL_PASS
    # 點 AI 建議就換過去，再點原本那句要換得回來。
    xdotool mousemove --window "$window" 800 350 click 1
    wait_event 'SMOKE_JOURNEY_DECIDE accept'
    wait_event 'SMOKE_FINAL_ANSWER 1 Ai'
    capture final-answer
    xdotool mousemove --window "$window" 200 350 click 1
    wait_event 'SMOKE_FINAL_ANSWER 1 Before'
    rm -f "$SMOKE_TMP/final.srt" # 前一段匯出的同名檔，程式不會覆蓋
    xdotool mousemove --window "$window" 1085 730 click 1
    wait_event SMOKE_PASSED_EXPORT
    mv "$SMOKE_TMP/final.srt" "$SMOKE_TMP/journey-export.srt"
fi
for n in {1..150}; do [[ -f "$SMOKE_TMP/journey-export.srt" ]] && break; sleep .2; done # wait: 輪詢
test -f "$SMOKE_TMP/journey-export.srt"
gui_forbid_event "$SMOKE_LOG/journey.log" 'SMOKE_JOURNEY exported'
grep -q '00:00:01,000 --> 00:00:02,000' "$SMOKE_TMP/journey-export.srt"
if [[ ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then
    grep -q '第二個測試 0' "$SMOKE_TMP/journey-export.srt"
else
    grep -q '模擬翻譯 0' "$SMOKE_TMP/journey-export.srt"
fi
gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_FILM_LOOKUP
capture saved
