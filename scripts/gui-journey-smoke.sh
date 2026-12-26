#!/usr/bin/env bash
set -euo pipefail
export SUBTRANS_JOURNEY_SMOKE=1
cargo test --bin subtitle-crew --locked --offline gui_tests::gui_smoke -- --ignored --exact --nocapture >"$SMOKE_LOG/journey.log" 2>&1 &
app=$!
trap 'kill -CONT "$SMOKE_MOCK_PID" 2>/dev/null || true; kill "$app" ${operation_recording:-} ${translation_recording:-} 2>/dev/null || true' EXIT
wait_event() {
    local event=$1 count=${2:-1} deadline=$((SECONDS + 40))
    until (( $(grep -cF "$event" "$SMOKE_LOG/journey.log" || true) >= count )); do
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
capture home
# Record the real GUI interaction using the isolated synthetic sample.
ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 12 -i "$DISPLAY+172,110" -t 15 -c:v mpeg4 "$SMOKE_LOG/journey-operation.mp4" &
operation_recording=$!
xdotool mousemove --window "$window" 1130 32 click 1
wait_event 'SMOKE_JOURNEY_SETTINGS open'
capture home-settings
home_count=$(grep -cF 'SMOKE_JOURNEY home' "$SMOKE_LOG/journey.log")
xdotool mousemove --window "$window" 1120 32 click 1
wait_event 'SMOKE_JOURNEY_SETTINGS close'
wait_event 'SMOKE_JOURNEY home' "$((home_count + 1))"
xdotool mousemove --window "$window" 200 505 click 1
wait_event 'SMOKE_JOURNEY_VERSION 11'
capture home-v11
xdotool mousemove --window "$window" 200 555 click 1
wait_event 'SMOKE_JOURNEY ready'
wait_event 'SMOKE_JOURNEY_READY_VERSION 11'
capture ready
wait "$operation_recording"
operation_recording=
xdotool mousemove --window "$window" 200 523 click 1
wait_event 'SMOKE_JOURNEY_VERSION 10'
wait_event 'SMOKE_JOURNEY_READY_VERSION 10'
capture ready-v10
xdotool mousemove --window "$window" 1130 32 click 1
wait_event 'SMOKE_JOURNEY_SETTINGS open' 2
capture settings
ready_count=$(grep -cF 'SMOKE_JOURNEY ready' "$SMOKE_LOG/journey.log")
version_count=$(grep -cF 'SMOKE_JOURNEY_READY_VERSION 10' "$SMOKE_LOG/journey.log")
xdotool mousemove --window "$window" 1120 32 click 1
wait_event 'SMOKE_JOURNEY_SETTINGS close' 2
wait_event 'SMOKE_JOURNEY ready' "$((ready_count + 1))"
wait_event 'SMOKE_JOURNEY_READY_VERSION 10' "$((version_count + 1))"
capture ready-returned
# Switch back to the smart workflow only after verifying both earlier selections.
ready_v11_count=$(grep -cF 'SMOKE_JOURNEY_READY_VERSION 11' "$SMOKE_LOG/journey.log" || true)
xdotool mousemove --window "$window" 200 558 click 1
wait_event 'SMOKE_JOURNEY_VERSION 11' 2
wait_event 'SMOKE_JOURNEY_READY_VERSION 11' "$((ready_v11_count + 1))"
touch "$SUBTRANS_MOCK_JOURNEY_FILE"
ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 12 -i "$DISPLAY+172,110" -t 15 -c:v mpeg4 "$SMOKE_LOG/journey-translation-operation.mp4" &
translation_recording=$!
kill -STOP "$SMOKE_MOCK_PID"
xdotool mousemove --window "$window" 200 643 click 1
wait_event 'SMOKE_JOURNEY working'
wait_event 'SMOKE_JOURNEY_STAGE glossary'
capture glossary
kill -CONT "$SMOKE_MOCK_PID"
wait_event 'SMOKE_INLINE confirm_names'
sleep .4
xdotool windowfocus "$window" key ctrl+Return
wait_event 'SMOKE_JOURNEY_STAGE translating'
xdotool mousemove --window "$window" 1140 96 click 1
wait_event 'SMOKE_FLOW_DETAILS closed'
xdotool mousemove --window "$window" 1140 96 click 1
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
wait_event 'SMOKE_JOURNEY review'
wait_event 'SMOKE_JOURNEY_ISSUES 1'
capture review
issues_count=$(grep -cF 'SMOKE_JOURNEY_ISSUES 1' "$SMOKE_LOG/journey.log" || true)
xdotool mousemove --window "$window" 310 635 click 1
wait_event 'SMOKE_JOURNEY_DECIDE reject'
wait_event 'SMOKE_JOURNEY_ISSUES 1' "$((issues_count + 1))"
capture review-followup
xdotool mousemove --window "$window" 200 586 click 1
wait_event 'SMOKE_JOURNEY done'
ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -framerate 15 -i "$DISPLAY+172,110" -t 3 -c:v mpeg4 "$SMOKE_LOG/journey-done.mp4"
capture done
python3 assets/cat/check_capture.py \
    "$SMOKE_LOG/journey-home.png" "$SMOKE_LOG/journey-home-small.png" \
    "$SMOKE_LOG/journey-ready.png" "$SMOKE_LOG/journey-ready-small.png" \
    "$SMOKE_LOG/journey-glossary.png" "$SMOKE_LOG/journey-glossary-small.png" \
    "$SMOKE_LOG/journey-working.png" "$SMOKE_LOG/journey-working-small.png" \
    "$SMOKE_LOG/journey-reviewing.png" "$SMOKE_LOG/journey-reviewing-small.png" \
    "$SMOKE_LOG/journey-editing.png" "$SMOKE_LOG/journey-editing-small.png" \
    "$SMOKE_LOG/journey-verifying.png" "$SMOKE_LOG/journey-verifying-small.png" \
    "$SMOKE_LOG/journey-review.png" "$SMOKE_LOG/journey-review-small.png" \
    "$SMOKE_LOG/journey-done.png" "$SMOKE_LOG/journey-done-small.png" \
    "$SMOKE_LOG/journey-working.mp4" "$SMOKE_LOG/journey-working-small.mp4" \
    "$SMOKE_LOG/journey-reviewing.mp4" "$SMOKE_LOG/journey-reviewing-small.mp4" \
    "$SMOKE_LOG/journey-editing.mp4" "$SMOKE_LOG/journey-editing-small.mp4" \
    "$SMOKE_LOG/journey-verifying.mp4" "$SMOKE_LOG/journey-verifying-small.mp4"
xdotool mousemove --window "$window" 200 564 click 1
for n in {1..150}; do [[ -f "$SMOKE_TMP/journey-export.srt" ]] && break; sleep .2; done
test -f "$SMOKE_TMP/journey-export.srt"
wait_event 'SMOKE_JOURNEY exported'
grep -q '00:00:01,000 --> 00:00:02,000' "$SMOKE_TMP/journey-export.srt"
grep -q '第二個測試 0' "$SMOKE_TMP/journey-export.srt"
if grep -q 'SMOKE_FILM_LOOKUP' "$SMOKE_LOG/journey.log"; then exit 1; fi
capture saved
