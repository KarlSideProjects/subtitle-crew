#!/usr/bin/env bash
set -euo pipefail
source scripts/gui-assertions.sh
export SUBTRANS_JOURNEY_SMOKE=1
cargo test --bin subtitle-crew --locked --offline gui_tests::gui_smoke -- --ignored --exact --nocapture >"$SMOKE_LOG/journey.log" 2>&1 &
app=$!
trap 'kill -CONT "$SMOKE_MOCK_PID" 2>/dev/null || true; kill "$app" ${operation_recording:-} ${translation_recording:-} 2>/dev/null || true' EXIT
wait_event() {
    local event=$1 count=${2:-1} deadline=$((SECONDS + 40))
    local found
    while :; do
        found=$(gui_event_count "$SMOKE_LOG/journey.log" "$event") || exit 1
        (( found >= count )) && break
        kill -0 "$app" 2>/dev/null || { cat "$SMOKE_LOG/journey.log" >&2; exit 1; }
        if (( SECONDS >= deadline )); then printf 'Timed out waiting for %s\n' "$event" >&2; exit 1; fi
        sleep .2
    done
}
for n in {1..150}; do
    window=$(xwininfo -root -tree | awk '/1200x760/ {print $1; exit}')
    [[ -n $window ]] && break
    kill -0 "$app" 2>/dev/null || { cat "$SMOKE_LOG/journey.log" >&2; exit 1; }
    sleep .2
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
                sleep .2
            done
            ;;
        *)
            sleep 1
            ffmpeg -y -loglevel error -f x11grab -video_size "$size" -i "$DISPLAY+172,110" -frames:v 1 "$path"
            ;;
    esac
}
capture() {
    local name=$1
    capture_frame "$name" 1200x760 ""
    xdotool windowsize "$window" 980 660
    capture_frame "$name" 980x660 -small
    xdotool windowsize "$window" 1200 760
    sleep 1
}
wait_event 'SMOKE_JOURNEY home'
if [[ -n ${SMOKE_ASR_VIDEO:-} ]]; then
    sleep 1
    xdotool windowfocus "$window" mousemove --window "$window" 200 538 click 1
    wait_event SMOKE_ASR_PICKER
    capture audio-tracks
    xdotool key Escape
    wait_event SMOKE_ASR_CANCELLED
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_FILE_LOADED
    sleep .6
    xdotool mousemove --window "$window" 200 538 click 1
    wait_event SMOKE_ASR_PICKER 2
    sleep .6
    xdotool mousemove --window "$window" 500 335 click 1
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
    wait_event 'SMOKE_ASR_DEVICE GPU 無法完成辨識，改用 CPU 重試'
    wait_event SMOKE_ASR_LIVE_SPEECH 2
    capture audio-fallback
    touch "$SMOKE_LOG/fallback-captured"
    wait_event SMOKE_FILE_LOADED
    wait_event 'SMOKE_JOURNEY ready'
    capture audio-ready
    xdotool mousemove --window "$window" 320 324 click 1
    wait_event 'SMOKE_SAVED original'
    grep -Fq "Second audio track" "$SMOKE_ASR_OUTPUT"
    grep -Fq '00:00:00,300 --> 00:00:01,500' "$SMOKE_ASR_OUTPUT"
    grep -Fq -- "--filename=雙音軌.原文.srt" "$SMOKE_LOG/dialogs.log"
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_TRANSLATION_STARTED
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
xdotool mousemove --window "$window" 280 342 click 1
wait_event 'SMOKE_INLINE settings'
capture settings-models
if [[ -z ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then
    xdotool mousemove --window "$window" 909 490 click 1
    wait_event 'SMOKE_TUNING_OPEN true'
    sleep .4
    for point in '908 141' '793 220' '760 296' '787 370' '831 447'; do
        read -r x y <<< "$point"
        xdotool mousemove --window "$window" "$x" "$y" click 1
        sleep .2
    done
    wait_event 'SMOKE_TUNING_DRAFT' 5
    grep -Fq 'temperature: Some(0.3), thinking: Some(false), effort: None, top_p: Some(0.85), presence_penalty: Some(0.05), frequency_penalty: Some(0.1)' "$SMOKE_LOG/journey.log"
    capture model-controls
    xdotool mousemove --window "$window" 921 578 click 1
    wait_event 'SMOKE_TUNING_OPEN false'
    sleep .5
fi
xdotool mousemove --window "$window" 300 390 click 1
xdotool windowfocus "$window" mousemove --window "$window" 300 268 click 1 key ctrl+a ctrl+c
[[ $(xclip -selection clipboard -o) == mock-alt ]]
# Clear only the form fields; cancel leaves the original settings untouched.
xdotool mousemove --window "$window" 300 180 click 1 key ctrl+a BackSpace
xdotool mousemove --window "$window" 300 225 click 1
wait_event 'SMOKE_SETTINGS_HELP model_name true'
xdotool mousemove --window "$window" 300 295 click 1 key ctrl+a BackSpace
capture settings-input
xdotool key Escape
home_count=$(grep -cF 'SMOKE_JOURNEY home' "$SMOKE_LOG/journey.log")
xdotool mousemove --window "$window" 1120 32 click 1
wait_event 'SMOKE_JOURNEY_SETTINGS close'
wait_event 'SMOKE_JOURNEY home' "$((home_count + 1))"
capture home-v11
xdotool mousemove --window "$window" 200 538 click 1
wait_event 'SMOKE_JOURNEY ready'
wait_event 'SMOKE_JOURNEY_READY_VERSION 11'
sleep 3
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
xdotool mousemove --window "$window" 200 623 click 1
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
wait_event SMOKE_TRANSLATION_STARTED
wait_event 'SMOKE_JOURNEY_STAGE translating' "$((translated_frames + 1))"
if [[ ! ${SUBTRANS_JOURNEY_LEGACY:-} ]]; then gui_forbid_event "$SMOKE_LOG/journey.log" 'SMOKE_INLINE confirm_names'; fi
xdotool mousemove --window "$window" 1140 112 click 1
wait_event 'SMOKE_FLOW_DETAILS closed'
xdotool mousemove --window "$window" 1140 112 click 1
wait_event 'SMOKE_FLOW_DETAILS open'
kill -STOP "$SMOKE_MOCK_PID"
capture working
# Record both layouts while the model is held, so movement remains observable.
ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 15 -i "$DISPLAY+172,110" -t 3 -c:v mpeg4 "$SMOKE_LOG/journey-working.mp4"
xdotool windowsize "$window" 980 660
sleep 1
ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -framerate 15 -i "$DISPLAY+172,110" -t 3 -c:v mpeg4 "$SMOKE_LOG/journey-working-small.mp4"
xdotool windowsize "$window" 1200 760
sleep 1
wait "$translation_recording"
translation_recording=
kill -CONT "$SMOKE_MOCK_PID"
for stage in reviewing editing verifying; do
    wait_event "SMOKE_JOURNEY_STAGE $stage"
    kill -STOP "$SMOKE_MOCK_PID"
    capture "$stage"
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 15 -i "$DISPLAY+172,110" -t 1.5 -c:v mpeg4 "$SMOKE_LOG/journey-$stage.mp4"
    xdotool windowsize "$window" 980 660
    sleep .5
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -framerate 15 -i "$DISPLAY+172,110" -t 1.5 -c:v mpeg4 "$SMOKE_LOG/journey-$stage-small.mp4"
    xdotool windowsize "$window" 1200 760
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
    xdotool mousemove --window "$window" 510 385 click 1
    wait_event 'SMOKE_STATION 4'
    capture station
    xdotool mousemove --window "$window" 744 255 click 1
    wait_event 'SMOKE_METHOD prompt'
    capture prompt
    xdotool mousemove --window "$window" 812 255 click 1
    wait_event 'SMOKE_METHOD rules'
    capture rules
    xdotool mousemove --window "$window" 666 255 click 1
    wait_event 'SMOKE_METHOD overview'
    xdotool mousemove --window "$window" 1103 190 click 1
    wait_event 'SMOKE_STATION live'
    xdotool mousemove --window "$window" 564 110 click 1
    wait_event 'SMOKE_INSPECT Cues'
    sleep .3
    xdotool mousemove --window "$window" 520 223 click 1
    wait_event 'SMOKE_INSPECT_CUE 1'
    capture cues
    xdotool mousemove --window "$window" 644 110 click 1
    wait_event 'SMOKE_INSPECT Batches'
    capture batches
    xdotool mousemove --window "$window" 1078 174 click 1
    wait_event 'SMOKE_INSPECT_FILTER model'
    sleep .3
    xdotool mousemove --window "$window" 480 110 click 1
    wait_event 'SMOKE_INSPECT Route'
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
    sleep 1
    xdotool mousemove --window "$window" 270 18 click 1
else
    wait_event SMOKE_FINAL_REVIEW
    capture final-review
    xdotool mousemove --window "$window" 125 146 click 1
    wait_event 'SMOKE_FINAL_FILTER pending 1'
    xdotool mousemove --window "$window" 160 735 click 1
    wait_event 'SMOKE_FINAL_BACK guide'
    sleep 1
    xdotool mousemove --window "$window" 200 580 click 1
    wait_event 'SMOKE_FINAL_RESUME Pending 1'
    sleep .5
    xdotool mousemove --window "$window" 45 146 click 1
    wait_event 'SMOKE_FINAL_FILTER all 1'
    xdotool mousemove --window "$window" 905 26 click 1
    wait_event 'SMOKE_FINAL_PANEL terms true'
    xdotool mousemove --window "$window" 905 26 click 1
    wait_event 'SMOKE_FINAL_PANEL terms false'
    xdotool mousemove --window "$window" 300 245 click 1
    wait_event 'SMOKE_FINAL_CUE 1'
    wait_event SMOKE_FINAL_SUGGESTION
    gui_forbid_event "$SMOKE_LOG/journey.log" SMOKE_FINAL_PASS
    xdotool mousemove --window "$window" 645 461 click 1
    wait_event 'SMOKE_JOURNEY_DECIDE reject'
    xdotool mousemove --window "$window" 345 735 click 1
fi
for n in {1..150}; do [[ -f "$SMOKE_TMP/journey-export.srt" ]] && break; sleep .2; done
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
