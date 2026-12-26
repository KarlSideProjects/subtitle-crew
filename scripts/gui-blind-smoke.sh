#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
if [[ ${1:-} == --inside ]]; then
    export SUBTRANS_BLIND_SMOKE=1 SUBTRANS_SMOKE_ENDPOINT=http://127.0.0.1:1/v1/chat/completions
    unset WAYLAND_DISPLAY
    export GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11
    cargo test --bin subtitle-crew --locked --offline gui_tests::gui_smoke -- --ignored --exact --nocapture >"$BLIND_LOG/app.log" 2>&1 &
    app=$!
    trap 'kill "$app" 2>/dev/null || true' EXIT
    for n in {1..150}; do
        window=$(xwininfo -root -tree | awk '/1200x760/ {print $1; exit}')
        [[ -n ${window:-} ]] && break
        kill -0 "$app" 2>/dev/null || { cat "$BLIND_LOG/app.log" >&2; exit 1; }
        sleep .2
    done
    [[ -n ${window:-} ]]
    for n in {1..150}; do grep -q 'SMOKE_BLIND_PAGE 0' "$BLIND_LOG/app.log" && break; sleep .2; done
    grep -q 'SMOKE_BLIND_PAGE 0' "$BLIND_LOG/app.log"
    xdotool windowsize "$window" 1200 760 windowmove "$window" 172 110
    sleep 2
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/blind.png"
    xdotool windowsize "$window" 980 660
    sleep 2
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/blind-small.png"
    xdotool windowsize "$window" 1200 760
    sleep 1
    if [[ ${BLIND_CAPTURE_ONLY:-} ]]; then exit; fi
    # The following coordinates target the synthetic screen captured above.
    xdotool mousemove --window "$window" 108 411 click 1
    sleep 1
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/reasons.png"
    xdotool windowsize "$window" 980 660
    sleep 1
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/reasons-small.png"
    xdotool windowsize "$window" 1200 760
    sleep 1
    xdotool mousemove --window "$window" 35 487 click 1
    sleep 1
    grep -q 'SMOKE_BLIND_VERDICT error 人稱' "$BLIND_LOG/app.log"
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/second.png"
    xdotool mousemove --window "$window" 40 411 click 1
    sleep .5
    xdotool mousemove --window "$window" 40 411 click 1
    sleep 1
    grep -q 'SMOKE_BLIND_PAGE 3' "$BLIND_LOG/app.log"
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/complete.png"
    xdotool mousemove --window "$window" 170 160 click 1
    for n in {1..50}; do grep -q 'SMOKE_BLIND_APPROVAL' "$BLIND_LOG/app.log" && break; sleep .2; done
    grep -q 'SMOKE_BLIND_ISSUES.*盲審人工標記有錯：人稱' "$BLIND_LOG/app.log"
    grep -q 'SMOKE_BLIND_APPROVAL blocked=true accepted=true' "$BLIND_LOG/app.log"
    exit
fi
for icd in /usr/share/vulkan/icd.d/lvp_icd.json /usr/share/vulkan/icd.d/lvp_icd.x86_64.json; do
    if [[ -r $icd ]]; then export VK_DRIVER_FILES="$icd"; break; fi
done
[[ -n ${VK_DRIVER_FILES:-} ]]
source scripts/gui-run.sh
BLIND_LOG=$(gui_run_dir gui-blind-smoke)
export BLIND_LOG
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export XDG_RUNTIME_DIR="$tmp/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"
export XAUTHORITY="$tmp/Xauthority"
TMPDIR="$tmp" timeout 90s xvfb-run -a -s '-screen 0 1540x980x24' bash "$0" --inside
