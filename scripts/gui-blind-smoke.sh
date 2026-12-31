#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/gui-assertions.sh
source scripts/gui-probe.sh
export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
if [[ ${1:-} == --inside ]]; then
    export SUBTRANS_BLIND_SMOKE=1 SUBTRANS_SMOKE_ENDPOINT=http://127.0.0.1:1/v1/chat/completions
    unset WAYLAND_DISPLAY
    export GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11
    "$SMOKE_APP" gui_tests::gui_smoke --ignored --exact --nocapture >"$BLIND_LOG/app.log" 2>&1 &
    app=$!
    gui_probe_start "$BLIND_LOG" "$BLIND_LOG/app.log" "${0##*/}"
    trap 'gui_probe_exit "$?"; kill "$app" 2>/dev/null || true' EXIT
    for n in {1..150}; do
        window=$(xwininfo -root -tree | awk '/1200x760/ {print $1; exit}')
        [[ -n ${window:-} ]] && break
        kill -0 "$app" 2>/dev/null || { cat "$BLIND_LOG/app.log" >&2; exit 1; }
        sleep .2 # wait: 輪詢
    done
    [[ -n ${window:-} ]]
    wait_event() {
        gui_probe_wait "$1" "${2:-1}" "$((SECONDS + 30))"
        gui_sync
    }
    tap() { xdotool mousemove --window "$window" "$1" "$2" click 1; gui_sync; }
    press() {
        local key
        for key in "$@"; do xdotool key "$key"; gui_sync; done
    }
    wait_event 'SMOKE_BLIND_PAGE 0'
    xdotool windowsize "$window" 1200 760 windowmove "$window" 172 110
    gui_sync
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/blind.png"
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/blind-small.png"
    gui_resize 1200 760
    if [[ ${BLIND_CAPTURE_ONLY:-} ]]; then exit; fi
    # The following coordinates target the synthetic screen captured above.
    tap 108 457
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/reasons.png"
    gui_resize 980 660
    ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/reasons-small.png"
    gui_resize 1200 760
    tap 35 541
    grep -q 'SMOKE_BLIND_VERDICT error 人稱' "$BLIND_LOG/app.log"
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/second.png"
    tap 40 457
    tap 40 457
    grep -q 'SMOKE_BLIND_PAGE 3' "$BLIND_LOG/app.log"
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/complete.png"
    tap 170 212
    wait_event SMOKE_BLIND_APPROVAL
    grep -q 'SMOKE_BLIND_ISSUES.*盲審人工標記有錯：人稱' "$BLIND_LOG/app.log"
    grep -q 'SMOKE_BLIND_APPROVAL blocked=true accepted=true' "$BLIND_LOG/app.log"
    log="$BLIND_LOG/app.log"
    capture_message() {
        gui_sync
        ffmpeg -y -loglevel error -f x11grab -video_size "$2" -i "$DISPLAY+172,110" -frames:v 1 "$BLIND_LOG/message-$1.png"
    }
    capture_message summary 1200x760
    tap 1124 680
    gui_require_event "$log" 'SMOKE_FINAL_PANEL message true'
    capture_message first 1200x760
    gui_resize 980 660
    xdotool mousemove --window "$window" 415 243 click --repeat 6 --delay 55 5
    capture_message middle 980x660
    xdotool click --repeat 35 --delay 55 5
    capture_message last 980x660
    tap 910 580
    gui_require_event "$log" SMOKE_MESSAGE_END
    gui_require_event "$log" 'SMOKE_FINAL_PANEL message false'
    # 獨立評讀和盲審各標記一句，另一句只有閱讀及標點提醒。
    tap 290 178
    gui_require_event "$log" 'SMOKE_FINAL_FILTER disputed 2'
    capture_message disputes 980x660
    tap 316 270
    gui_require_event "$log" 'SMOKE_INLINE edit'
    press Escape
    gui_forbid_event "$log" SMOKE_INLINE_SAVED
    gui_forbid_event "$log" SMOKE_BULK
    gui_forbid_event "$log" SMOKE_FINAL_PASS
    tap 54 178
    tap 742 122
    gui_require_event "$log" 'SMOKE_BULK safe 1'
    gui_require_event "$log" 'SMOKE_FINAL_CUE 1'
    capture_message pending 980x660
    tap 635 122
    gui_require_event "$log" 'SMOKE_BULK undo 1'
    tap 890 122
    capture_message confirm 980x660
    tap 890 112
    gui_forbid_event "$log" 'SMOKE_BULK force'
    tap 890 122
    tap 738 112
    gui_require_event "$log" 'SMOKE_BULK force 2'
    tap 635 122
    gui_require_event "$log" 'SMOKE_BULK undo 2'
    tap 54 178
    gui_require_event "$log" 'SMOKE_FINAL_FILTER all 3'
    before_keys=$(wc -l <"$log")
    press ctrl+p
    gui_forbid_event "$log" SMOKE_FINAL_PASS
    tap 422 518
    gui_require_event "$log" 'SMOKE_FINAL_CUE 2'
    press Left Right
    xdotool keydown p
    # Hold long enough for X11 key repeat to start.
    sleep 1.2 # wait: 長按本身就是測試內容
    xdotool keyup p
    gui_sync
    gui_forbid_event "$log" 'SMOKE_FINAL_PASS 3'
    press p p
    tail -n "+$((before_keys + 1))" "$log" | grep -E '^SMOKE_FINAL_(CUE|PASS) ' >"$BLIND_LOG/steps"
    diff -u - "$BLIND_LOG/steps" <<'STEPS'
SMOKE_FINAL_PASS 1 true
SMOKE_FINAL_CUE 2
SMOKE_FINAL_CUE 1
SMOKE_FINAL_CUE 2
SMOKE_FINAL_PASS 2 true
SMOKE_FINAL_CUE 3
SMOKE_FINAL_PASS 3 true
STEPS
    tap 960 16
    wait_event SMOKE_CLOSE_KEPT
    gui_require_event "$BLIND_LOG/close.log" cancel
    touch "$BLIND_LOG/fail"
    tap 960 16
    wait_event SMOKE_CLOSE_KEPT 2
    gui_require_event "$BLIND_LOG/close.log" failed-path
    capture_message save-error 980x660
    touch "$BLIND_LOG/save"
    xdotool mousemove --window "$window" 960 16 click 1
    wait "$app"
    python3 - "$BLIND_LOG/progress.json" <<'PY'
import json, sys
with open(sys.argv[1]) as saved:
    assert set(json.load(saved)["final_review_progress"]["passes"]) == {"1", "2", "3"}
PY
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
trap 'gui_remove_tmp "$tmp" || exit 1' EXIT
SMOKE_APP=$(gui_build_app "$BLIND_LOG/build.log")
[[ -x $SMOKE_APP ]]
export SMOKE_APP
export XDG_RUNTIME_DIR="$tmp/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR" "$tmp/bin"
cat >"$tmp/bin/zenity" <<'DIALOG'
#!/usr/bin/env bash
case "$*" in
    *--version*) echo 4.0 ;;
    *儲存並關閉*) [[ -f "$BLIND_LOG/fail" ]] && exit 0
        echo cancel >>"$BLIND_LOG/close.log"; exit 1 ;;
    *儲存專案*) if [[ -f "$BLIND_LOG/save" ]]; then echo "$BLIND_LOG/progress.json"
        else echo failed-path >>"$BLIND_LOG/close.log"; echo "$BLIND_LOG/app.log/invalid.json"; fi ;;
    *) exit 1 ;;
esac
DIALOG
chmod +x "$tmp/bin/zenity"
export PATH="$tmp/bin:$PATH"
export XAUTHORITY="$tmp/Xauthority"
TMPDIR="$tmp" timeout 90s xvfb-run -a -s '-screen 0 1540x980x24 -noreset' bash "$0" --inside 2>&1 | tee "$BLIND_LOG/session.log"
