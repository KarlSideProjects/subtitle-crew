#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/gui-assertions.sh
source scripts/gui-probe.sh
if [[ ${1:-} == --inside ]]; then
    export SUBTRANS_JOURNEY_SMOKE=1 GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11 GIO_USE_VFS=local
    unset WAYLAND_DISPLAY
    "$SMOKE_APP" gui_tests::gui_smoke --ignored --exact --nocapture >"$CASE_DIR/app.log" 2>&1 & app=$!
    gui_probe_start "$CASE_DIR" "$CASE_DIR/app.log" "${0##*/}"
    trap 'gui_probe_exit "$?"; kill "$app" 2>/dev/null || true' EXIT
    wait_event() {
        gui_probe_wait "$1" "${2:-1}" "$((SECONDS + 120))"
        gui_sync
    }
    click() { xdotool mousemove --window "$window" "$1" "$2" click 1; }
    screenshot() { gui_probe_capture "$2"; ffmpeg -y -loglevel error -f x11grab -video_size "$1" -i "$DISPLAY+172,110" -frames:v 1 "$CASE_DIR/$2.png"; }
    check_stage_copy() {
        local size=$1 x=$2 y=$3 count=${4:-1}
        local width=${size%x*} height=${size#*x} suffix= file
        (( count == 1 )) || suffix=.$count
        file="$SMOKE_TMP/input.3-初譯$suffix.zh-TW.srt"
        click "$x" "$y"
        wait_event 'SMOKE_STAGE_OPEN 3' "$count"
        screenshot "$size" "stage-dialog-$size"
        click "$((width / 2 + 132))" "$((height / 2 + 60))"
        wait_event 'SMOKE_STAGE_SAVED 3' "$count"
        [[ $(gui_event_count "$CASE_DIR/app.log" 'SMOKE_STAGE_SAVED 3') == "$count" ]]
        diff -u <(sed '3c模擬翻譯 0
7c模擬翻譯 1
11c模擬翻譯 2' "$SMOKE_TMP/original.srt"; echo) \
            <(tr -d '\r' < "$file")
        cmp "$SMOKE_TMP/original.srt" "$SMOKE_TMP/input.srt"
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_PASSED_EXPORT
        gui_forbid_event "$CASE_DIR/app.log" 'SMOKE_JOURNEY exported'
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_COMPLETION
        [[ ! -e $SMOKE_TMP/input.zh-TW.srt ]]
        xdotool key Escape
        gui_sync
    }
    for n in {1..150}; do
        window=$(xwininfo -root -tree | awk '/1200x760/ {print $1; exit}')
        [[ -n $window ]] && break
        sleep .2 # wait: 輪詢
    done
    [[ -n ${window:-} ]]
    xdotool windowsize "$window" 1200 760 windowmove "$window" 172 110
    if [[ $CASE_KIND == update ]]; then
        # 安裝畫面停在 95 秒沒有動靜，取消後要能回到首頁。
        # 這個畫面沒有首頁事件可等，視窗顯示前送按鍵會被 X 伺服器拒絕。
        for n in {1..150}; do
            xwininfo -id "$window" | grep -q 'Map State: IsViewable' && break
            sleep .2 # wait: 輪詢
        done
        gui_sync
        for size in 1200x760 980x660; do
            gui_resize "${size%x*}" "${size#*x}"
            gui_probe_capture "$size"
            ffmpeg -y -loglevel error -f x11grab -video_size "$size" -i "$DISPLAY+172,110" -frames:v 1 "$CASE_DIR/$size.png"
        done
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_UPDATE_STOPPED
        xdotool mousemove --window "$window" 785 550 click 1
        wait_event SMOKE_UPDATE_STOPPED
        gui_forbid_event "$CASE_DIR/app.log" 'SMOKE_JOURNEY home'
        xdotool mousemove --window "$window" 190 550 click 1
        wait_event 'SMOKE_JOURNEY home'
        exit
    fi
    wait_event 'SMOKE_JOURNEY home'
    xdotool mousemove --window "$window" 200 538 click 1
    wait_event 'SMOKE_JOURNEY ready'
    if [[ $CASE_KIND == locked ]]; then
        # 從工作台開始翻譯，審校途中鎖定一句，程式要自己補審，不能停下來等人。
        for point in '1148 33' '243 554' '494 51'; do
            xdotool mousemove --window "$window" $point click 1
            gui_sync
        done
        for n in {1..200}; do
            grep -qs '^review$' "$CASE_DIR/requests.log" && break
            sleep .1 # wait: 輪詢
        done
        gui_sync
        gui_require_event "$CASE_DIR/requests.log" review
        screenshot 1200x760 stage-workbench
        click 625 210
        gui_sync
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_STAGE_OPEN
        check_stage_copy 1200x760 458 210
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_TRANSLATION_FINISHED
        xdotool mousemove --window "$window" 1060 660 click --repeat 10 5
        gui_sync
        xdotool mousemove --window "$window" 1060 655 click 1
        gui_sync
        rm "$SUBTRANS_MOCK_PREVIEW_HOLD"
        wait_event SMOKE_REVIEW_STALE
        wait_event 'SMOKE_SMART_OUTCOME 2 2 0'
        wait_event SMOKE_TRANSLATION_FINISHED 2
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_JOB_ERROR
        gui_probe_capture locked
        ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$CASE_DIR/locked.png"
        exit
    fi
    if [[ $CASE_KIND == direct-export || $CASE_KIND == skip-export* ]]; then
        interactions="$CASE_DIR/interactions.log"
        : > "$interactions"
        xdotool() {
            gui_record_input "$interactions" "$@"
            command xdotool "$@"
        }
    fi
    # 先開啟對話框紀錄，只有這次啟動翻譯不計入存檔操作。
    command xdotool mousemove --window "$window" 200 590 click 1
    wait_event SMOKE_TRANSLATION_FINISHED
    gui_forbid_event "$CASE_DIR/app.log" SMOKE_FILM_LOOKUP
    screenshot 1200x760 initial
    log="$CASE_DIR/app.log"
    check_export() {
        wait_event SMOKE_PASSED_EXPORT
        gui_forbid_event "$log" SMOKE_FINAL_REVIEW
        gui_forbid_event "$log" SMOKE_FINAL_PASS
        [[ $(gui_event_count "$log" SMOKE_PASSED_EXPORT) == 1 ]]
        diff -u <(grep -- '-->' "$SMOKE_TMP/input.srt") <(grep -- '-->' "$SMOKE_TMP/input.zh-TW.srt" | tr -d '\r')
        if [[ $CASE_KIND == skip-export-voting-deferred ]]; then
            diff -u <(printf '%s\n' '孩子們在門邊靜靜等著。' '這是另一句測試字幕。' '這是最後一句測試字幕。') \
                <(tr -d '\r' < "$SMOKE_TMP/input.zh-TW.srt" | sed -n '3~4p')
        fi
        gui_only_clicks "$interactions" 1
    }
    if [[ $CASE_KIND == direct-export ]]; then
        wait_event 'SMOKE_JOURNEY_STAGE done'
        gui_forbid_event "$log" SMOKE_COMPLETION
        xdotool mousemove --window "$window" 336 504 click 1
        check_export
        wait_event 'SMOKE_COMPLETION guide 0'
        gui_completion_after_export "$log" guide 0
        screenshot 1200x760 after-export
        # 直接匯出會略過終審。可另存全檢和實際匯出的版本。
        click 1030 302
        wait_event 'SMOKE_STATION 6'
        gui_forbid_event "$log" SMOKE_STAGE_OPEN
        for station in 5 7; do
            click "$((928 + (station - 5) * 102))" 302
            wait_event "SMOKE_STAGE_OPEN $station"
            click 732 440
            wait_event "SMOKE_STAGE_SAVED $station"
            xdotool key Escape
            gui_sync
        done
        cmp "$SMOKE_TMP/input.zh-TW.srt" "$SMOKE_TMP/input.5-技術全檢.zh-TW.srt"
        cmp "$SMOKE_TMP/input.zh-TW.srt" "$SMOKE_TMP/input.7-匯出副本.zh-TW.srt"
        [[ $(gui_event_count "$log" SMOKE_PASSED_EXPORT) == 1 ]]
        gui_resize 980 660
        screenshot 980x660 after-export-small
        exit
    fi
    if [[ $CASE_KIND == success ]]; then
        wait_event 'SMOKE_SMART_OUTCOME 3 3 0'
        wait_event 'SMOKE_JOURNEY_STAGE done'
        gui_repair_requests "$CASE_DIR/requests.log" success
        gui_repair_events "$CASE_DIR/app.log" success
        check_stage_copy 1200x760 726 174
        gui_resize 980 660
        screenshot 980x660 stage-guide
        check_stage_copy 980x660 600 174 2
        cmp "$SMOKE_TMP/input.3-初譯.zh-TW.srt" "$SMOKE_TMP/input.3-初譯.2.zh-TW.srt"
        gui_resize 1200 760
        # 優先抽查在背景跑，可暫停再繼續。列出的句子選看，不進「想請你看」。
        kill -STOP "$MOCK_PID"
        click 200 580
        wait_event 'SMOKE_SPOT_STARTED 3'
        click 175 153
        wait_event 'SMOKE_FINAL_FILTER spot 0'
        screenshot 1200x760 spot-running
        click 1140 249
        wait_event SMOKE_SPOT_PAUSED
        kill -CONT "$MOCK_PID"
        click 1126 249
        wait_event 'SMOKE_SPOT_STARTED 3' 2
        wait_event 'SMOKE_SPOT_DONE 1'
        screenshot 1200x760 spot-found
        # 只挑語氣的預設收合，展開接在最後，換題照畫面順序走。
        click 1140 493
        wait_event 'SMOKE_SPOT_TONES true 2'
        wait_event 'SMOKE_FINAL_CUE 1'
        screenshot 1200x760 spot-tones
        click 1140 433
        wait_event 'SMOKE_SPOT_TONES false 1'
        gui_resize 980 660
        screenshot 980x660 spot-found-small
        click 65 153
        wait_event 'SMOKE_FINAL_FILTER disputed 0'
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_FINAL_PASS
        click 175 153
        wait_event 'SMOKE_FINAL_FILTER spot 1'
        xdotool key p
        wait_event 'SMOKE_FINAL_ANSWER 3 Keep'
        screenshot 980x660 spot-answered-small
        exit
    fi
    if [[ $CASE_KIND == deferred ]]; then
        wait_event 'SMOKE_REVIEW_DEFERRED ids=[1]'
        wait_event 'SMOKE_SMART_OUTCOME 3 3 0'
        wait_event 'SMOKE_JOURNEY_STAGE done'
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_JOB_ERROR
        [[ $(gui_event_count "$CASE_DIR/app.log" SMOKE_TRANSLATION_STARTED) == 1 ]]
        gui_require_event "$CASE_DIR/app.log" 'SMOKE_REVIEW_REASON 字幕 #1　智慧審校分流：模型回覆格式不符合要求'
        xdotool mousemove --window "$window" 895 110 click 1
        wait_event 'SMOKE_FLOW_MESSAGE open'
        screenshot 1200x760 deferred
        gui_resize 980 660
        screenshot 980x660 deferred-small
        exit
    fi
    if [[ $CASE_KIND == offline ]]; then
        wait_event 'SMOKE_SMART_OUTCOME 2 3 1'
        gui_sync
        gui_forbid_event "$CASE_DIR/app.log" SMOKE_REVIEW_DEFERRED
        gui_forbid_event "$CASE_DIR/app.log" 'SMOKE_JOURNEY_STAGE done'
        gui_require_event "$CASE_DIR/app.log" 'SMOKE_REVIEW_REASON 字幕 #1　智慧審校分流：模型回覆格式不符合要求'
        screenshot 1200x760 offline
        gui_resize 980 660
        screenshot 980x660 offline-small
        exit
    fi
    requests="$CASE_DIR/requests.log"
    pending='[1]'
    [[ $CASE_KIND != batch && $CASE_KIND != skip* ]] || pending='[1, 2, 3]'
    wait_event "SMOKE_REPAIR_PENDING ids=$pending"
    gui_repair_waits_for_review "$log" "$requests"
    if [[ $CASE_KIND != batch && $CASE_KIND != skip* ]]; then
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
    option_y=400
    skip_y=560
    [[ $height != 660 ]] || { option_y=425; skip_y=520; }
    gui_resize "$width" "$height"
    screenshot "$CASE_SIZE" pending
    cp "$requests" "$CASE_DIR/before-repair.log"
    if [[ $CASE_KIND == skip* ]]; then
        # 略過要一次套用三句綠色譯文，不重送初譯，直接送審一次。
        if [[ $CASE_KIND == skip-export* ]]; then
            click 190 "$((skip_y + 78))"
        else
            click 190 "$skip_y"
        fi
        wait_event 'SMOKE_REPAIR_SKIP ids=[1, 2, 3]'
        wait_event SMOKE_TRANSLATION_FINISHED 2
        [[ $(gui_event_count "$log" SMOKE_REPAIR_CONTINUE) == 1 ]]
        [[ $(gui_event_count "$log" SMOKE_SMART_OUTCOME) == 1 ]]
        gui_forbid_event "$log" SMOKE_REPAIR_RETRY
        if [[ $CASE_KIND == skip-export-offline ]]; then
            gui_require_event "$log" 'SMOKE_SMART_OUTCOME 2 3 1'
            gui_forbid_event "$log" SMOKE_REVIEW_DEFERRED
            gui_forbid_event "$log" SMOKE_PASSED_EXPORT
            gui_forbid_event "$log" SMOKE_COMPLETION
            [[ ! -e $SMOKE_TMP/input.zh-TW.srt ]]
            gui_only_clicks "$interactions" 1
            exit
        fi
        if [[ $CASE_KIND == skip-export-*deferred ]]; then
            gui_require_event "$log" 'SMOKE_REVIEW_DEFERRED ids=[1]'
            gui_require_event "$log" 'SMOKE_SMART_OUTCOME 3 3 0'
            if [[ $CASE_KIND == skip-export-voting-deferred ]]; then
                gui_require_event "$log" 'SMOKE_REVIEW_REASON 字幕 #1　智慧審校比較：模型回覆格式不符合要求'
                diff -u <(cat "$CASE_DIR/before-repair.log"
                    for round in 1 2 3; do printf '%s\n' review 'editing 1' 'voting 1'; done
                    echo 'probe ok') "$requests"
            else
                diff -u <(cat "$CASE_DIR/before-repair.log"; printf '%s\n' review review) "$requests"
            fi
        else
            diff -u <(cat "$CASE_DIR/before-repair.log"; printf '%s\n' review) "$requests"
        fi
        wait_event 'SMOKE_JOURNEY_STAGE done'
        if [[ $CASE_KIND == skip-export* ]]; then
            check_export
            expected=0
            [[ $CASE_KIND != skip-export-*deferred ]] || expected=1
            wait_event "SMOKE_COMPLETION guide $expected"
            gui_completion_after_export "$log" guide "$expected"
        else
            gui_forbid_event "$log" SMOKE_PASSED_EXPORT
            gui_forbid_event "$log" SMOKE_COMPLETION
            [[ ! -e $SMOKE_TMP/input.zh-TW.srt ]]
        fi
        screenshot "$CASE_SIZE" reviewed
        exit
    fi
    if [[ $CASE_KIND == choose ]]; then
        # 先選第二種，再改選第一種，兩次都不能自動送審。
        click "$((width - 300))" "$((option_y + 54))"
        wait_event 'SMOKE_REPAIR_CHOOSE 1 1'
        screenshot "$CASE_SIZE" chosen
        click "$((width - 300))" "$((option_y - 25))"
        wait_event 'SMOKE_REPAIR_CHOOSE 1 0'
        cmp "$CASE_DIR/before-repair.log" "$requests"
    fi
    if [[ $CASE_KIND != choose ]]; then
        click "$((width - 242))" "$row_y"
        wait_event 'SMOKE_REPAIR_CONTEXT 1'
        screenshot "$CASE_SIZE" context
        click "$((width - 242))" "$row_y"
        wait_event 'SMOKE_REPAIR_CONTEXT 1' 2
    fi
    started=1
    if [[ $CASE_KIND != single && $CASE_KIND != choose ]]; then
        click "$((width - 96))" "$row_y"
        wait_event 'SMOKE_INLINE edit'
        screenshot "$CASE_SIZE" editing
        if [[ $CASE_KIND == cancel ]]; then
            click "$((width - 171))" 590
            wait_event 'SMOKE_REPAIR_CANCEL_EDIT 1'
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
cases=(
    success:1200x760 direct-export:1200x760 failure:1200x760 manual:1200x760 manual:980x660
    cancel:1200x760 single:1200x760 batch:1200x760 choose:1200x760 choose:980x660 skip:1200x760
    skip:980x660 skip-export:1200x760 skip-export:980x660 skip-export-deferred:1200x760
    skip-export-deferred:980x660 skip-export-voting-deferred:1200x760
    skip-export-voting-deferred:980x660 skip-export-offline:1200x760 deferred:1200x760
    offline:1200x760 locked:1200x760 update:980x660
)
if [[ $# == 3 && $1 == --replay-project ]]; then
    [[ -f $2 && -r $2 ]] || { echo '無法讀取進度檔' >&2; exit 2; }
    stage=$(gui_replay_stage "$3" < "$2") || exit 2
    set -- --replay "$stage"
fi
if [[ $# == 2 && $1 == --replay ]]; then
    case "$2" in
        direct) cases=(direct-export:1200x760) ;;
        smart_voting) cases=(skip-export-voting-deferred:1200x760 skip-export-voting-deferred:980x660) ;;
        smart_screening) cases=(skip-export-deferred:1200x760 skip-export-deferred:980x660) ;;
        offline) cases=(skip-export-offline:1200x760) ;;
        *) echo '未知的重播案例' >&2; exit 2 ;;
    esac
elif [[ $# != 0 && ( $# != 1 || $1 != --mock-built ) ]]; then
    echo '用法：gui-repair-smoke.sh [--mock-built | --replay direct|smart_voting|smart_screening|offline | --replay-project 進度檔 字幕編號]' >&2
    exit 2
fi
source scripts/gui-run.sh
run_dir=$(gui_run_dir gui-repair-smoke)
export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
for icd in /usr/share/vulkan/icd.d/lvp_icd.json /usr/share/vulkan/icd.d/lvp_icd.x86_64.json; do
    if [[ -r $icd ]]; then export VK_DRIVER_FILES="$icd"; break; fi
done
[[ -r ${VK_DRIVER_FILES:-/nonexistent} ]]
if [[ ${1:-} != --mock-built ]]; then cargo build --example mock --locked --offline >"$run_dir/build-mock.log" 2>&1; fi
SMOKE_APP=$(gui_build_app "$run_dir/build-gui.log")
[[ -x $SMOKE_APP ]]
export SMOKE_APP
for spec in "${cases[@]}"; do
    export CASE_KIND=${spec%:*} CASE_SIZE=${spec#*:} CASE_DIR="$run_dir/${spec/:/-}"
    mkdir -p "$CASE_DIR"
    case_tmp=$(mktemp -d)
    mock=
    cleanup_case() {
        [[ -z $mock ]] || { kill "$mock" 2>/dev/null || true; kill -CONT "$mock" 2>/dev/null || true; wait "$mock" 2>/dev/null || true; }
        gui_remove_tmp "$case_tmp" || exit 1
    }
    trap cleanup_case EXIT
    mkdir -p "$case_tmp/bin" "$case_tmp/runtime"
    chmod 700 "$case_tmp/runtime"
    export XDG_RUNTIME_DIR="$case_tmp/runtime" SMOKE_TMP="$case_tmp" SMOKE_LOG="$CASE_DIR"
    cat > "$case_tmp/bin/zenity" <<'ZENITY'
#!/usr/bin/env bash
[[ $* != *--version* ]] || { echo 4.0; exit; }
if [[ -f $CASE_DIR/interactions.log ]]; then echo dialog >> "$CASE_DIR/interactions.log"; fi
case "$*" in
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
    if [[ $CASE_KIND == locked || $CASE_KIND == success ]]; then
        cp "$case_tmp/input.srt" "$case_tmp/original.srt"
    fi
    export SUBTRANS_MOCK_REPAIR_LOG="$CASE_DIR/requests.log" SUBTRANS_MOCK_FAST_FILE="$case_tmp/input.srt"
    export SUBTRANS_MOCK_REPAIR_ALLOW_FILE="$case_tmp/allow-repair"
    if [[ $CASE_KIND == choose || $CASE_KIND == skip* ]]; then unset SUBTRANS_MOCK_NO_OPTIONS; else export SUBTRANS_MOCK_NO_OPTIONS=1; fi
    if [[ $CASE_KIND == batch || $CASE_KIND == skip* ]]; then export SUBTRANS_MOCK_REPAIR_ALL=1; else unset SUBTRANS_MOCK_REPAIR_ALL; fi
    if [[ $CASE_KIND == success || $CASE_KIND == direct-export ]]; then export SUBTRANS_MOCK_REPAIR_SUCCESS=1; else unset SUBTRANS_MOCK_REPAIR_SUCCESS; fi
    unset SUBTRANS_MOCK_STUBBORN_REVIEW SUBTRANS_MOCK_PREVIEW_HOLD SUBTRANS_UPDATE_SMOKE
    [[ $CASE_KIND != update ]] || export SUBTRANS_UPDATE_SMOKE=idle
    if [[ $CASE_KIND == locked ]]; then
        export SUBTRANS_MOCK_PREVIEW_HOLD="$case_tmp/hold"
        touch "$SUBTRANS_MOCK_PREVIEW_HOLD" "$SUBTRANS_MOCK_REPAIR_ALLOW_FILE"
    fi
    if [[ $CASE_KIND == skip-export-* ]]; then
        export SUBTRANS_MOCK_STUBBORN_REVIEW=${CASE_KIND#skip-export-}
    elif [[ $CASE_KIND == deferred || $CASE_KIND == offline ]]; then
        export SUBTRANS_MOCK_STUBBORN_REVIEW=$CASE_KIND
        touch "$SUBTRANS_MOCK_REPAIR_ALLOW_FILE"
    fi
    target/debug/examples/mock 0 2>"$CASE_DIR/port" & mock=$!
    export MOCK_PID=$mock
    for n in {1..100}; do [[ -s $CASE_DIR/port ]] && break; sleep .1; done # wait: 輪詢
    export SUBTRANS_SMOKE_ENDPOINT="http://127.0.0.1:$(cat "$CASE_DIR/port")/v1/chat/completions"
    PATH="$case_tmp/bin:$PATH" TMPDIR="$case_tmp" timeout 240s xvfb-run -a -s '-screen 0 1540x980x24 -noreset' "$PWD/scripts/gui-repair-smoke.sh" --inside >"$CASE_DIR/session.log" 2>&1
    cleanup_case
    trap - EXIT
done
printf '補翻 GUI 驗收：%s\n' "$run_dir"
