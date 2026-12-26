#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/gui-assertions.sh
if [[ ${1:-} == --inside ]]; then
    export SUBTRANS_JOURNEY_SMOKE=1 GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11 GIO_USE_VFS=local
    unset WAYLAND_DISPLAY
    cargo test --bin subtitle-crew --locked --offline gui_tests::gui_smoke -- --ignored --exact --nocapture >"$CASE_DIR/app.log" 2>&1 & app=$!
    trap 'kill "$app" 2>/dev/null || true' EXIT
    wait_event() {
        local event=$1 count=${2:-1} deadline=$((SECONDS+120))
        until (( $(gui_event_count "$CASE_DIR/app.log" "$event") >= count )); do
            kill -0 "$app" 2>/dev/null || { cat "$CASE_DIR/app.log" >&2; return 1; }
            (( SECONDS < deadline )) || { echo "等待逾時：$event" >&2; return 1; }
            sleep .2
        done
    }
    for n in {1..150}; do
        window=$(xwininfo -root -tree | awk '/1200x760/ {print $1; exit}')
        [[ -n $window ]] && break
        sleep .2
    done
    [[ -n ${window:-} ]]
    xdotool windowsize "$window" 1200 760 windowmove "$window" 172 110
    wait_event 'SMOKE_JOURNEY home'
    sleep 2
    xdotool mousemove --window "$window" 200 538 click 1
    wait_event 'SMOKE_JOURNEY ready'
    sleep 2
    xdotool mousemove --window "$window" 200 623 click 1
    wait_event SMOKE_TRANSLATION_FINISHED
    sleep 2
    screenshot() { ffmpeg -y -loglevel error -f x11grab -video_size "$1" -i "$DISPLAY+172,110" -frames:v 1 "$CASE_DIR/$2.png"; }
    screenshot 1200x760 initial
    if [[ $CASE_KIND == success ]]; then
        wait_event 'SMOKE_SMART_OUTCOME 3 3 0'
        wait_event 'SMOKE_JOURNEY_STAGE done'
        gui_repair_requests "$CASE_DIR/requests.log" success
        gui_repair_events "$CASE_DIR/app.log" success
        exit
    fi
    gui_forbid_event "$CASE_DIR/app.log" SMOKE_SMART_OUTCOME
    gui_forbid_event "$CASE_DIR/app.log" 'SMOKE_JOURNEY_STAGE done'
    gui_repair_requests "$CASE_DIR/requests.log" failure
    gui_repair_events "$CASE_DIR/app.log" failure
    if [[ $CASE_KIND == failure ]]; then exit; fi
    if [[ $CASE_SIZE == 980x660 ]]; then xdotool windowsize "$window" 980 660; sleep 1; fi
    screenshot "$CASE_SIZE" failure
    if [[ $CASE_SIZE == 980x660 ]]; then edit_x=68; edit_y=486; resume_y=422; else edit_x=68; edit_y=536; resume_y=472; fi
    xdotool mousemove --window "$window" "$edit_x" "$edit_y" click 1
    wait_event 'SMOKE_INLINE edit'
    sleep 1
    screenshot "$CASE_SIZE" editing
    if [[ $CASE_KIND == cancel ]]; then
        cp "$CASE_DIR/requests.log" "$CASE_DIR/before-cancel.log"
        xdotool windowfocus "$window" key Escape
        sleep 2
        cmp "$CASE_DIR/before-cancel.log" "$CASE_DIR/requests.log"
        xdotool mousemove --window "$window" 175 "$resume_y" click 1
        wait_event SMOKE_TRANSLATION_STARTED 2
        wait_event SMOKE_TRANSLATION_FINISHED 2
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_SMART_OUTCOME
        gui_forbid_event "$CASE_DIR/app.log" 'SMOKE_JOURNEY_STAGE done'
        [[ $(head -n 5 "$CASE_DIR/requests.log") == $(cat "$CASE_DIR/before-cancel.log") ]]
        [[ $(tail -n +6 "$CASE_DIR/requests.log") == $'draft first reason=0\ndraft first reason=0' ]]
        gui_repair_events "$CASE_DIR/app.log" cancel
        screenshot "$CASE_SIZE" retry
        exit
    fi
    xdotool windowfocus "$window" key ctrl+a
    xdotool type --clearmodifiers '123'
    xdotool key ctrl+Return
    wait_event 'SMOKE_INLINE_SAVED edit'
    screenshot "$CASE_SIZE" saved
    wait_event SMOKE_TRANSLATION_STARTED 2
    wait_event SMOKE_TRANSLATION_FINISHED 2
    wait_event 'SMOKE_SMART_OUTCOME 3 3 0'
    wait_event 'SMOKE_JOURNEY_STAGE done'
    gui_repair_events "$CASE_DIR/app.log" manual
    gui_repair_requests "$CASE_DIR/requests.log" success
    screenshot "$CASE_SIZE" reviewed
    exit
fi
[[ $# == 0 || ($# == 1 && $1 == --mock-built) ]] || { echo '用法：gui-repair-smoke.sh [--mock-built]' >&2; exit 2; }
source scripts/gui-run.sh
run_dir=$(gui_run_dir gui-repair-smoke)
export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
for icd in /usr/share/vulkan/icd.d/lvp_icd.json /usr/share/vulkan/icd.d/lvp_icd.x86_64.json; do
    if [[ -r $icd ]]; then export VK_DRIVER_FILES="$icd"; break; fi
done
[[ -r ${VK_DRIVER_FILES:-/nonexistent} ]]
if [[ ${1:-} != --mock-built ]]; then cargo build --example mock --locked --offline >"$run_dir/build-mock.log" 2>&1; fi
cargo test --bin subtitle-crew --locked --offline gui_tests::gui_smoke --no-run >"$run_dir/build-gui.log" 2>&1
for spec in success:1200x760 failure:1200x760 manual:1200x760 manual:980x660 cancel:1200x760; do
    export CASE_KIND=${spec%:*} CASE_SIZE=${spec#*:} CASE_DIR="$run_dir/${spec/:/-}"
    mkdir -p "$CASE_DIR"
    case_tmp=$(mktemp -d)
    mock=
    cleanup_case() {
        [[ -z $mock ]] || { kill "$mock" 2>/dev/null || true; wait "$mock" 2>/dev/null || true; }
        if ! awk -v dir="$case_tmp/" 'index($5, dir) == 1 { found = 1 } END { exit !found }' /proc/self/mountinfo; then
            rm -rf "$case_tmp"
        else
            printf '暫存目錄仍有掛載，保留：%s\n' "$case_tmp" >&2
        fi
    }
    trap cleanup_case EXIT
    mkdir -p "$case_tmp/bin" "$case_tmp/runtime"
    chmod 700 "$case_tmp/runtime"
    export XDG_RUNTIME_DIR="$case_tmp/runtime" SMOKE_TMP="$case_tmp" SMOKE_LOG="$CASE_DIR"
    cat > "$case_tmp/bin/zenity" <<'ZENITY'
#!/usr/bin/env bash
case "$*" in
  *--version*) echo 4.0;;
  *'選擇影片或字幕檔'*|*'匯入原文 SRT'*) echo "$SMOKE_TMP/input.srt";;
  *) exit 1;;
esac
ZENITY
    chmod +x "$case_tmp/bin/zenity"
    cat > "$case_tmp/input.srt" <<'SRT'
1
00:00:01,000 --> 00:00:02,000
This is the first synthetic line.

2
00:00:03,000 --> 00:00:04,000
This is another synthetic line.

3
00:00:05,000 --> 00:00:06,000
This is the final synthetic line.
SRT
    export SUBTRANS_MOCK_REPAIR_LOG="$CASE_DIR/requests.log" SUBTRANS_MOCK_FAST_FILE="$case_tmp/input.srt"
    if [[ $CASE_KIND == success ]]; then export SUBTRANS_MOCK_REPAIR_SUCCESS=1; else unset SUBTRANS_MOCK_REPAIR_SUCCESS; fi
    target/debug/examples/mock 0 2>"$CASE_DIR/port" & mock=$!
    for n in {1..100}; do [[ -s $CASE_DIR/port ]] && break; sleep .1; done
    export SUBTRANS_SMOKE_ENDPOINT="http://127.0.0.1:$(cat "$CASE_DIR/port")/v1/chat/completions"
    PATH="$case_tmp/bin:$PATH" TMPDIR="$case_tmp" timeout 240s xvfb-run -a -s '-screen 0 1540x980x24' "$PWD/scripts/gui-repair-smoke.sh" --inside >"$CASE_DIR/session.log" 2>&1
    cleanup_case
    trap - EXIT
done
printf '補翻 GUI 驗收：%s\n' "$run_dir"
