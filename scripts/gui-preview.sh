#!/usr/bin/env bash
set -euo pipefail
source scripts/gui-assertions.sh
source scripts/gui-probe.sh
export SUBTRANS_JOURNEY_SMOKE=1 SUBTRANS_PREVIEW_SMOKE=1
touch "$SUBTRANS_MOCK_JOURNEY_FILE"
log="$SMOKE_LOG/journey.log"
run=${SMOKE_LOG%/*}
: > "$log"
app=
gui_probe_start "$SMOKE_LOG" "$log" "${0##*/}"
cleanup() {
    gui_probe_exit "$?"
    rm -f "$SUBTRANS_MOCK_PREVIEW_HOLD"
    if [[ -n $app ]]; then
        kill "$app" 2>/dev/null || true
        wait "$app" 2>/dev/null || true
    fi
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

wait_for() {
    local deadline=$((SECONDS + 30))
    until "$@"; do
        if ! kill -0 "$app" 2>/dev/null || (( SECONDS >= deadline )); then
            printf '等待預覽失敗：%s\n' "$*" >&2
            return 1
        fi
        sleep .04 # wait: 輪詢
    done
}

read_window() {
    window=$(xwininfo -root -tree | awk '/1200x760/ { print $1; exit }')
    [[ -n $window ]]
}

new_event() {
    tail -n "+$since" "$log" | grep -Fx -- "$1" >/dev/null
}

control_center() {
    tail -n "+$since" "$log" | awk -v control="$1" -v size="window=$size" '
        $1 == "PREVIEW_SMOKE" && $2 == "control" && $3 == control && $8 == size {
            x = $4 + $6 / 2; y = $5 + $7 / 2
        }
        END { if (x > 0 && y > 0) printf "%d %d\n", x, y; else exit 1 }
    '
}

tap() {
    local x y
    read -r x y < <(wait_for control_center "$1")
    xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 mousemove 10 10
}

preview_layout() {
    tail -n "+$since" "$log" | awk -v moving="$1" -v min_id="${2:-5}" '
        $1 == "PREVIEW_SMOKE" && $2 == "layout" {
            layout = $0; eligible = ($3 >= min_id && $4 == moving && NF >= 12)
        }
        END { if (eligible) print layout; else exit 1 }
    '
}

capture() {
    ffmpeg -hide_banner -loglevel error -y -f x11grab -draw_mouse 0 -video_size "$size" \
        -framerate "$1" -probesize 32 -analyzeduration 0 -i "$DISPLAY+172,110" "${@:2}"
}

for size in 1200x760 980x660; do
    suffix=
    if [[ $size == 980x660 ]]; then suffix=-small; fi
    printf 'PREVIEW_CAPTURE %s\n' "$size" >> "$log"
    since=$(( $(wc -l < "$log") + 1 ))
    touch "$SUBTRANS_MOCK_PREVIEW_HOLD"
    "$SMOKE_APP" gui_tests::gui_smoke --ignored --exact --nocapture >> "$log" 2>&1 &
    app=$!
    wait_for read_window
    xdotool windowmove "$window" 172 110 windowsize "$window" "${size%x*}" "${size#*x}"
    tap open
    wait_for new_event 'SMOKE_JOURNEY ready'
    tap start
    wait_for new_event 'SMOKE_JOURNEY_STAGE reviewing'
    wait_for preview_layout 0 >/dev/null

    gui_probe_capture "preview$suffix"
    printf 'PREVIEW_RECORD %s start\n' "$size" >> "$log"
    capture 15 -t 3 -c:v libx264rgb -preset ultrafast -crf 0 \
        -metadata comment="${run##*/}" "$SMOKE_LOG/preview$suffix.mp4"
    printf 'PREVIEW_RECORD %s end\n' "$size" >> "$log"

    # Wait for the next pause to grab all four rows between scrolls.
    wait_for preview_layout 1 >/dev/null
    layout=$(wait_for preview_layout 0)
    printf 'PREVIEW_STATIC %s %s\n' "$size" "$layout" >> "$log"
    capture 60 -frames:v 1 -threads 1 "$SMOKE_LOG/preview$suffix.png"

    tap toggle
    wait_for new_event 'PREVIEW_SMOKE collapsed'
    since=$(( $(wc -l < "$log") + 1 ))
    tap toggle
    wait_for preview_layout 0 44 >/dev/null

    tap cancel
    wait_for new_event 'PREVIEW_SMOKE cancelling'
    rm "$SUBTRANS_MOCK_PREVIEW_HOLD"
    wait_for new_event SMOKE_TRANSLATION_FINISHED
    wait_for new_event 'PREVIEW_SMOKE cancelled'
    since=$(awk '/^PREVIEW_SMOKE cancelled$/ {last=NR} END {print last}' "$log")
    wait_for preview_layout 0 44 >/dev/null
    printf 'PREVIEW_CANCEL %s finished\n' "$size" >> "$log"
    kill "$app"
    wait "$app" 2>/dev/null || true
    app=
done
gui_forbid_event "$log" SMOKE_JOB_ERROR
gui_forbid_event "$log" SMOKE_FILM_LOOKUP
