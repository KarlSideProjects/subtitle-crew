#!/usr/bin/env bash
# Drive one isolated, synthetic instance of the real window. See ../SKILL.md.
set -euo pipefail
self=$(realpath "${BASH_SOURCE[0]}")
cd "$(dirname "$self")/../../../.."
source scripts/gui-assertions.sh
source scripts/gui-probe.sh

name=${VERIFY_NAME:-default}
[[ $name =~ ^[a-z0-9-]+$ ]] || { echo 'VERIFY_NAME 只能用小寫英數和連字號' >&2; exit 2; }
home="$PWD/target/verify/$name"
run="$home/current"

die() { printf '%s\n' "$*" >&2; exit 1; }
source_id() { find src assets examples scripts/cohere_*.py Cargo.toml Cargo.lock build.rs -type f -print0 2>/dev/null | sort -z | xargs -0 sha256sum | sha256sum | cut -c1-16; }
# A reused PID must never be mistaken for our session.
alive() { [[ -s $run/group ]] && { tr '\0' ' ' < "/proc/$(cat "$run/group")/cmdline"; } 2>/dev/null | grep -qF "$self __serve"; }

serve() {
    export PATH="$VERIFY_TMP/bin:$PATH" GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11 GIO_USE_VFS=local
    unset WAYLAND_DISPLAY
    SUBTRANS_MOCK_MODELS_FILE="$VERIFY_TMP/models" SUBTRANS_MOCK_JOURNEY_FILE="$VERIFY_TMP/smart" SUBTRANS_MOCK_FAST_FILE="$VERIFY_TMP/fast" \
        target/debug/examples/mock 0 2> "$VERIFY_TMP/port" &
    mock=$!
    for _ in {1..100}; do [[ -s $VERIFY_TMP/port ]] && break; sleep .1; done
    port=$(cat "$VERIFY_TMP/port")
    export SUBTRANS_JOURNEY_SMOKE=1 SUBTRANS_SMOKE_ENDPOINT="http://127.0.0.1:$port/v1/chat/completions"
    "$VERIFY_APP" gui_tests::gui_smoke --ignored --exact --nocapture > "$run/app.log" 2>&1 &
    app=$!
    for _ in {1..150}; do
        window=$(xwininfo -root -tree | awk '/1200x760/ {print $1; exit}')
        [[ -n $window ]] && break
        kill -0 "$app" 2>/dev/null || die '程式在開窗前結束'
        sleep .2
    done
    [[ -n ${window:-} ]] || die '30 秒內沒有開窗'
    xdotool windowsize "$window" 1200 760 windowmove "$window" 172 110
    declare -p DISPLAY XAUTHORITY VERIFY_TMP app mock port window | sed 's/^declare -[-x]* //' > "$run/state.tmp"
    mv "$run/state.tmp" "$run/state"
    wait "$app"
}

launch() {
    alive && die "「$name」已在執行。先 stop，或換一個 VERIFY_NAME"
    for cmd in Xvfb xvfb-run xdotool ffmpeg dbus-run-session xwininfo xclip jq ss fusermount3 setsid; do command -v "$cmd" >/dev/null || die "缺少工具 $cmd"; done
    unset VK_DRIVER_FILES
    for icd in /usr/share/vulkan/icd.d/lvp_icd{,.x86_64}.json; do [[ -r $icd ]] && export VK_DRIVER_FILES=$icd && break; done
    [[ -n ${VK_DRIVER_FILES:-} ]] || die '缺少 Mesa lavapipe Vulkan ICD'
    export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
    mkdir -p "$home"
    local dir
    dir=$(mktemp -d "$home/run.XXXXXX")
    ln -sfn "$dir" "$run"
    mkdir "$dir/out"
    source_id > "$dir/source"
    cargo build --example mock --locked --offline 2> "$dir/build.log" || die "建置失敗，見 $dir/build.log"
    VERIFY_APP=$(cargo test --bin subtitle-crew --locked --offline --no-run --message-format=json 2>> "$dir/build.log" |
        jq -r 'select(.reason == "compiler-artifact" and .profile.test and .target.name == "subtitle-crew") | .executable // empty')
    [[ -x $VERIFY_APP ]] || die "建置失敗，見 $dir/build.log"
    VERIFY_TMP=$(mktemp -d)
    export VERIFY_APP VERIFY_TMP VERIFY_NAME="$name" VERIFY_RUN="$dir"
    printf '%s\n' "$VERIFY_TMP" > "$dir/tmp"
    mkdir -p "$VERIFY_TMP/bin" "$VERIFY_TMP/data" "$VERIFY_TMP/cache"
    mkdir -m 700 "$VERIFY_TMP/runtime"
    export XDG_RUNTIME_DIR="$VERIFY_TMP/runtime" XDG_DATA_HOME="$VERIFY_TMP/data" XDG_CACHE_HOME="$VERIFY_TMP/cache" TMPDIR="$VERIFY_TMP"
    cat > "$VERIFY_TMP/bin/zenity" <<'ZENITY'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$VERIFY_RUN/dialogs.log"
[[ $* != *--version* ]] || { echo 4.0; exit; }
answer=$(cat "$VERIFY_TMP/answer" 2>/dev/null) || answer=
[[ $answer != cancel ]] || exit 1
case " $* " in
  *' --question '*) [[ -n $answer ]] || exit 1; [[ $answer == ok ]] || echo "$answer" ;;
  *' --save '*)
    for arg; do case $arg in --filename=*) file=${arg#--filename=} ;; --title=*) title=${arg#--title=} ;; esac; done
    echo "$VERIFY_RUN/out/$(basename -- "${file:-$title.json}")" ;;
  *' --file-selection '*) cat "$VERIFY_TMP/pick" 2>/dev/null || exit 1 ;;
  *) exit 1 ;;
esac
ZENITY
    printf '%s\n' '#!/usr/bin/env bash' 'printf "xdg-open %s\n" "$*" >> "$VERIFY_RUN/dialogs.log"' > "$VERIFY_TMP/bin/xdg-open"
    chmod +x "$VERIFY_TMP/bin/"*
    : > "$dir/dialogs.log"
    printf '%d\n00:00:0%d,000 --> 00:00:0%d,000\n%s\n\n' \
        1 1 2 'This is the first synthetic line.' 2 3 4 'This is another synthetic line.' 3 5 6 'This is the final synthetic line.' > "$dir/sample.srt"
    printf '%s\n' "$dir/sample.srt" > "$VERIFY_TMP/pick"
    # shortcut: sessions end after two hours; raise it if one drive needs longer.
    setsid timeout 2h dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24' "$self" __serve > "$dir/session.log" 2>&1 < /dev/null &
    echo $! > "$dir/group"
    for _ in {1..200}; do [[ -s $dir/state ]] && break; kill -0 "$!" 2>/dev/null || break; sleep .2; done
    if ! { [[ -s $dir/state ]] && attach && wait_new 'SMOKE_JOURNEY home'; }; then
        tail -n 20 "$dir/session.log" "$dir/app.log" >&2 || true
        stop
        die "啟動失敗，紀錄在 $dir"
    fi
    printf '就緒：%s\n' "$dir"
}

attach() {
    alive || die "「$name」沒有在執行，先 launch"
    source "$run/state"
    export DISPLAY XAUTHORITY
    gui_probe_log="$run/app.log"
    mark=$(cat "$run/mark" 2>/dev/null || echo 0)
}
new_events() { tail -n "+$((mark + 1))" "$gui_probe_log" | grep -oE 'SMOKE_[A-Z0-9_]+.*' | awk '$0 != "SMOKE_SYNC" && !seen[$0]++' || true; }
act() { wc -l < "$gui_probe_log" > "$run/mark"; mark=$(cat "$run/mark"); printf '%s\n' "$verb" >> "$run/actions.log"; }
wait_new() {
    local deadline=$((SECONDS + ${VERIFY_TIMEOUT:-40}))
    until new_events | grep -F -- "$1" > /dev/null; do
        kill -0 "$app" 2>/dev/null || die '程式已結束'
        (( SECONDS < deadline )) || { new_events >&2; die "等不到事件：$1"; }
        sleep .1
    done
    gui_sync
}

doctor() {
    local bad=0
    check() { if "${@:2}" > /dev/null 2>&1; then printf '通過 %s\n' "$1"; else printf '失敗 %s\n' "$1"; bad=1; fi; }
    attach
    owned() { ss -ltnpH "sport = :$port" | grep -qF "pid=$mock,"; }
    current() { [[ $(source_id) == "$(cat "$run/source")" ]]; }
    check '程式執行中' kill -0 "$app"
    check "模擬服務的連接埠 $port 屬於本次執行" owned
    check '程式與目前原始碼相同' current
    check '畫面有回應' gui_sync
    return "$bad"
}

stop() {
    local group tmp
    if alive; then
        group=$(cat "$run/group")
        kill -TERM -- "-$group" 2>/dev/null || true
        kill -CONT -- "-$group" 2>/dev/null || true
        for _ in {1..50}; do pgrep -g "$group" > /dev/null || break; sleep .1; done
        ! pgrep -g "$group" > /dev/null || kill -KILL -- "-$group"
    fi
    if [[ -s $run/tmp ]]; then
        tmp=$(cat "$run/tmp")
        [[ $tmp == /*/tmp.* ]] || die "暫存目錄名稱不符，未清理：$tmp"
        # The desktop portal leaves a FUSE mount here; deleting through it is unsafe.
        mounts() { awk -v dir="$tmp/" 'index($5, dir) == 1 {print $5}' /proc/self/mountinfo; }
        while read -r mount; do [[ -z $mount ]] || fusermount3 -uz -- "$mount" || true; done <<< "$(mounts)"
        [[ -z $(mounts) ]] || die "仍有掛載，未清理：$tmp"
        rm -rf --one-file-system -- "$tmp"
    fi
    [[ ! -e $run ]] || printf '已停止，證據保留在 %s\n' "$(realpath "$run")"
}

verb="$*"
case ${1:-} in
    launch) launch ;;
    __serve) serve ;;
    doctor) doctor ;;
    stop) stop ;;
    click) attach; act; gui_sync mousemove --window "$window" "$2" "$3" click "${4:-1}"; new_events ;;
    key) attach; act; gui_sync windowfocus "$window" key "${@:2}"
        sleep .1 # The app ignores a second P within 50 ms, so a held key cannot approve unread cues.
        new_events ;;
    type) attach; act; xdotool windowfocus "$window" type --delay 25 -- "$2"; gui_sync; new_events ;;
    wait) attach; wait_new "$2"; new_events ;;
    events) attach; mark=0; new_events ;;
    size) attach; gui_resize "$2" "$3" ;;
    shot)
        attach
        [[ ${2:-} =~ ^[a-z0-9-]+$ ]] || die '截圖名稱只能用小寫英數和連字號'
        gui_sync
        geometry=$(xdotool getwindowgeometry --shell "$window" | awk -F= '/WIDTH/ {w=$2} /HEIGHT/ {h=$2} END {print w "x" h}')
        ffmpeg -y -loglevel error -f x11grab -video_size "$geometry" -i "$DISPLAY+172,110" -frames:v 1 "$run/$2.png"
        realpath "$run/$2.png" ;;
    pick) attach; realpath -e -- "$2" > "$VERIFY_TMP/pick" ;;
    answer) attach; printf '%s\n' "${2:-}" > "$VERIFY_TMP/answer" ;;
    clipboard) attach; gui_sync; xclip -selection clipboard -o ;;
    mock)
        attach
        case ${2:-} in
            pause) kill -STOP "$mock" ;;
            resume) kill -CONT "$mock" ;;
            smart|fast) touch "$VERIFY_TMP/$2" ;;
            models) printf '%s\n' "$3" > "$VERIFY_TMP/models" ;;
            *) die 'mock 用法：pause、resume、smart、fast、models <模式>' ;;
        esac ;;
    *) die '用法：verify.sh launch|doctor|click X Y [鍵]|key 鍵…|type 文字|wait 事件|events|size 寬 高|shot 名稱|pick 檔案|answer 回答|clipboard|mock …|stop' ;;
esac
