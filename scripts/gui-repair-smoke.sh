#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/gui-assertions.sh
source scripts/gui-probe.sh
if [[ ${1:-} == --inside ]]; then
    export SUBTRANS_JOURNEY_SMOKE=1 GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11 GIO_USE_VFS=local
    unset WAYLAND_DISPLAY
    cargo test --bin subtitle-crew --locked --offline gui_tests::gui_smoke -- --ignored --exact --nocapture >"$CASE_DIR/app.log" 2>&1 & app=$!
    gui_probe_start "$CASE_DIR" "$CASE_DIR/app.log" "${0##*/}"
    trap 'gui_probe_exit "$?"; kill "$app" 2>/dev/null || true' EXIT
    wait_event() {
        gui_probe_wait "$1" "${2:-1}" "$((SECONDS + 120))"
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
    xdotool mousemove --window "$window" 200 590 click 1
    wait_event SMOKE_TRANSLATION_FINISHED
    sleep 2
    gui_forbid_event "$CASE_DIR/app.log" SMOKE_FILM_LOOKUP
    screenshot() { gui_probe_capture "$2"; ffmpeg -y -loglevel error -f x11grab -video_size "$1" -i "$DISPLAY+172,110" -frames:v 1 "$CASE_DIR/$2.png"; }
    screenshot 1200x760 initial
    if [[ $CASE_KIND == success ]]; then
        wait_event 'SMOKE_SMART_OUTCOME 3 3 0'
        wait_event 'SMOKE_JOURNEY_STAGE done'
        gui_repair_requests "$CASE_DIR/requests.log" success
        gui_repair_events "$CASE_DIR/app.log" success
        exit
    fi
    log="$CASE_DIR/app.log"
    requests="$CASE_DIR/requests.log"
    pending='[1]'
    [[ $CASE_KIND != batch ]] || pending='[1, 2, 3]'
    wait_event "SMOKE_REPAIR_PENDING ids=$pending"
    gui_repair_waits_for_review "$log" "$requests"
    if [[ $CASE_KIND != batch ]]; then
        gui_repair_requests "$requests" failure
        gui_repair_events "$log" failure
    fi
    if [[ $CASE_KIND == failure ]]; then exit; fi

    width=${CASE_SIZE%x*}
    height=${CASE_SIZE#*x}
    row_y=342
    [[ $height != 660 ]] || row_y=355
    continue_y=548
    [[ $height != 660 ]] || continue_y=498
    xdotool windowsize "$window" "$width" "$height"
    sleep 1
    click() { xdotool mousemove --window "$window" "$1" "$2" click 1; }
    screenshot "$CASE_SIZE" pending
    cp "$requests" "$CASE_DIR/before-repair.log"
    click "$((width - 242))" "$row_y"
    wait_event 'SMOKE_REPAIR_CONTEXT 1'
    screenshot "$CASE_SIZE" context
    click "$((width - 242))" "$row_y"
    wait_event 'SMOKE_REPAIR_CONTEXT 1' 2
    started=1
    if [[ $CASE_KIND != single ]]; then
        click "$((width - 96))" "$row_y"
        wait_event 'SMOKE_INLINE edit'
        screenshot "$CASE_SIZE" editing
        if [[ $CASE_KIND == cancel ]]; then
            click "$((width - 171))" 590
            wait_event 'SMOKE_REPAIR_CANCEL_EDIT 1'
            sleep .5
            cmp "$CASE_DIR/before-repair.log" "$requests"
            gui_forbid_event "$log" 'SMOKE_REPAIR_SAVE_EDIT'
            gui_forbid_event "$log" 'SMOKE_REPAIR_CONTINUE'
            gui_repair_waits_for_review "$log" "$requests"
            gui_repair_events "$log" cancel
            screenshot "$CASE_SIZE" cancelled
            exit
        fi
        xdotool windowfocus "$window" key ctrl+a
        xdotool type --clearmodifiers '123'
        if [[ $height == 660 ]]; then
            xdotool mousemove --window "$window" "$((width - 48))" 614 click --repeat 5 5
            screenshot "$CASE_SIZE" edit-actions
            click "$((width - 96))" 601
        else
            xdotool key ctrl+Return
        fi
        wait_event 'SMOKE_REPAIR_SAVE_EDIT 1'
        sleep .5
        cmp "$CASE_DIR/before-repair.log" "$requests"
        gui_repair_waits_for_review "$log" "$requests"
        screenshot "$CASE_SIZE" saved
    fi
    if [[ $CASE_KIND == single || $CASE_KIND == batch ]]; then
        touch "$SUBTRANS_MOCK_REPAIR_ALLOW_FILE"
        if [[ $CASE_KIND == single ]]; then
            click "$((width - 174))" "$row_y"
            wait_event 'SMOKE_REPAIR_RETRY ids=[1]'
            expected='draft first reason=0'
        else
            click 190 575
            wait_event 'SMOKE_REPAIR_RETRY ids=[2, 3]'
            expected='draft second,last reason=0'
        fi
        started=2
        wait_event SMOKE_TRANSLATION_FINISHED "$started"
        sleep .5
        diff -u <(cat "$CASE_DIR/before-repair.log"; printf '%s\n' "$expected") "$requests"
        gui_repair_waits_for_review "$log" "$requests" "$started"
    fi
    screenshot "$CASE_SIZE" ready-for-review
    gui_repair_waits_for_review "$log" "$requests" "$started"
    gui_forbid_event "$log" 'SMOKE_REPAIR_CONTINUE'
    cp "$requests" "$CASE_DIR/before-review.log"
    click 190 "$continue_y"
    wait_event 'SMOKE_REPAIR_CONTINUE'
    wait_event SMOKE_TRANSLATION_FINISHED "$((started + 1))"
    wait_event 'SMOKE_SMART_OUTCOME 3 3 0'
    wait_event 'SMOKE_JOURNEY_STAGE done'
    [[ $(gui_event_count "$log" 'SMOKE_REPAIR_CONTINUE') == 1 ]]
    [[ $(gui_event_count "$log" SMOKE_TRANSLATION_STARTED) == "$((started + 1))" ]]
    [[ $(gui_event_count "$log" SMOKE_SMART_OUTCOME) == 1 ]]
    diff -u <(cat "$CASE_DIR/before-review.log"; printf '%s\n' review) "$requests"
    if [[ $CASE_KIND == manual ]]; then gui_repair_events "$log" manual; fi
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
for spec in success:1200x760 failure:1200x760 manual:1200x760 manual:980x660 cancel:1200x760 single:1200x760 batch:1200x760; do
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
  *'選擇影片、音訊或字幕檔'*|*'匯入原文 SRT'*) echo "$SMOKE_TMP/input.srt";;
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
    if [[ $CASE_SIZE == 980x660 ]]; then
        sed -i 's/This is the first synthetic line\./& The children waited quietly by the door./' "$case_tmp/input.srt"
    fi
    export SUBTRANS_MOCK_REPAIR_LOG="$CASE_DIR/requests.log" SUBTRANS_MOCK_FAST_FILE="$case_tmp/input.srt"
    export SUBTRANS_MOCK_REPAIR_ALLOW_FILE="$case_tmp/allow-repair"
    if [[ $CASE_KIND == batch ]]; then export SUBTRANS_MOCK_REPAIR_ALL=1; else unset SUBTRANS_MOCK_REPAIR_ALL; fi
    if [[ $CASE_KIND == success ]]; then export SUBTRANS_MOCK_REPAIR_SUCCESS=1; else unset SUBTRANS_MOCK_REPAIR_SUCCESS; fi
    target/debug/examples/mock 0 2>"$CASE_DIR/port" & mock=$!
    for n in {1..100}; do [[ -s $CASE_DIR/port ]] && break; sleep .1; done
    export SUBTRANS_SMOKE_ENDPOINT="http://127.0.0.1:$(cat "$CASE_DIR/port")/v1/chat/completions"
    PATH="$case_tmp/bin:$PATH" TMPDIR="$case_tmp" timeout 240s xvfb-run -a -s '-screen 0 1540x980x24' "$PWD/scripts/gui-repair-smoke.sh" --inside >"$CASE_DIR/session.log" 2>&1
    cleanup_case
    trap - EXIT
done
printf '補翻 GUI 驗收：%s\n' "$run_dir"
