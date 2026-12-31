#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/gui-assertions.sh
source scripts/gui-probe.sh
export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
if [[ ${1:-} == --inside ]]; then
    export SUBTRANS_HYBRID_SMOKE=1 SUBTRANS_SMOKE_ENDPOINT="http://127.0.0.1:$HYBRID_PORT/v1/chat/completions"
    unset WAYLAND_DISPLAY
    export GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11
    LD_PRELOAD="$HYBRID_TMP/redirect.so" "$SMOKE_APP" gui_tests::gui_smoke --ignored --exact --nocapture >"$HYBRID_LOG/app.log" 2>&1 &
    app=$!
    gui_probe_start "$HYBRID_LOG" "$HYBRID_LOG/app.log" "${0##*/}"
    trap 'gui_probe_exit "$?"; kill "$app" 2>/dev/null || true; if [[ -f "$HYBRID_TMP/child.pid" ]]; then kill -- -$(cat "$HYBRID_TMP/child.pid") 2>/dev/null || true; fi' EXIT
    wait_event() {
        gui_probe_wait "$1" "${2:-1}" "$((SECONDS + 60))"
        gui_sync
    }
    for n in {1..300}; do
        window=$(xwininfo -root -tree | awk '/1200x760/ {print $1; exit}')
        [[ -n ${window:-} ]] && break
        kill -0 "$app" 2>/dev/null || { cat "$HYBRID_LOG/app.log" >&2; exit 1; }
        sleep .2 # wait: 輪詢
    done
    [[ -n ${window:-} ]]
    xdotool windowsize "$window" 1200 760 windowmove "$window" 172 110
    capture() {
        local name=$1
        gui_probe_capture "$name"
        gui_sync
        ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$HYBRID_LOG/$name.png"
        gui_resize 980 660
        ffmpeg -y -loglevel error -f x11grab -video_size 980x660 -i "$DISPLAY+172,110" -frames:v 1 "$HYBRID_LOG/$name-small.png"
        gui_resize 1200 760
    }
    wait_event SMOKE_HYBRID_SETTINGS
    capture settings
    xdotool mousemove --window "$window" 300 540 click 1
    wait_event 'SMOKE_HYBRID_SELECTED true'
    capture selected
    xdotool mousemove --window "$window" 1120 32 click 1
    wait_event 'SMOKE_HYBRID_EVENT 0/1'
    capture route
    xdotool mousemove --window "$window" 825 50 click 1
    gui_sync
    capture journey
    xdotool mousemove --window "$window" 573 488 click 1
    wait_event 'SMOKE_METHOD prompt'
    wait_event 'SMOKE_HYBRID_PROMPT 合成驗收提示：逐句翻譯並保留原意。'
    grep -q 'SMOKE_HYBRID_PROMPT .*合成驗收第二段。 builtin=false' "$HYBRID_LOG/app.log"
    capture prompt
    xdotool mousemove --window "$window" 180 478 click 1
    wait_event 'SMOKE_HYBRID_FINISHED stopped=true error=false left=1'
    capture stopped
    gui_forbid_event "$HYBRID_LOG/app.log" SMOKE_HYBRID_REVIEW
    xdotool mousemove --window "$window" 180 478 click 1
    wait_event 'SMOKE_HYBRID_FINISHED stopped=false error=true left=1'
    gui_forbid_event "$HYBRID_LOG/app.log" SMOKE_HYBRID_REVIEW
    xdotool mousemove --window "$window" 180 478 click 1
    wait_event 'SMOKE_HYBRID_REVIEW smart left=0'
    wait_event 'SMOKE_HYBRID_REDIRECT'
    exit
fi
for icd in /usr/share/vulkan/icd.d/lvp_icd.json /usr/share/vulkan/icd.d/lvp_icd.x86_64.json; do
    if [[ -r $icd ]]; then export VK_DRIVER_FILES="$icd"; break; fi
done
[[ -n ${VK_DRIVER_FILES:-} ]]
source scripts/gui-run.sh
HYBRID_LOG=$(gui_run_dir gui-hybrid-smoke)
export HYBRID_LOG
HYBRID_TMP=$(mktemp -d)
export HYBRID_TMP
trap 'gui_remove_tmp "$HYBRID_TMP" || exit 1' EXIT
SMOKE_APP=$(gui_build_app "$HYBRID_LOG/build.log")
[[ -x $SMOKE_APP ]]
export SMOKE_APP
mkdir -m 700 "$HYBRID_TMP/runtime"
mkdir -p "$HYBRID_TMP/instructions"
export XDG_RUNTIME_DIR="$HYBRID_TMP/runtime" XAUTHORITY="$HYBRID_TMP/Xauthority"
cat >"$HYBRID_TMP/instructions/instructions.txt" <<'PROMPT'
### instructions
合成驗收提示：逐句翻譯並保留原意。

合成驗收第二段。
### retry_instructions
合成重試指令。
PROMPT
cat >"$HYBRID_TMP/subtrans" <<MOCK
#!/bin/sh
echo \$\$ > "$HYBRID_TMP/child.pid"
count=0
test ! -f "$HYBRID_TMP/count" || count=\$(cat "$HYBRID_TMP/count")
count=\$((count + 1))
echo \$count > "$HYBRID_TMP/count"
printf 'INFO: Translated batch 1.1: 0/1 lines (0%%)\\n'
if [ \$count -eq 1 ]; then sleep 50; fi # wait: 模擬翻譯卡住，等使用者取消
if [ \$count -eq 2 ]; then exit 1; fi
cat > "\$3" <<'SRT'
1
00:00:01,000 --> 00:00:03,000
合成測試字幕。
SRT
printf 'INFO: Translation status: completed (1/1 lines translated)\\n'
MOCK
chmod +x "$HYBRID_TMP/subtrans"
export SUBTRANS_CMD="$HYBRID_TMP/subtrans"
cargo build --example mock --locked --offline
target/debug/examples/mock 0 2>"$HYBRID_TMP/mock-port" &
mock=$!
trap 'kill "$mock" 2>/dev/null || true; gui_remove_tmp "$HYBRID_TMP" || exit 1' EXIT
for n in {1..100}; do [[ -s $HYBRID_TMP/mock-port ]] && break; kill -0 "$mock"; sleep .1; done # wait: 輪詢
HYBRID_PORT=$(cat "$HYBRID_TMP/mock-port")
[[ $HYBRID_PORT =~ ^[0-9]+$ ]]
(( HYBRID_PORT > 0 && HYBRID_PORT <= 65535 ))
export HYBRID_PORT
cat > "$HYBRID_TMP/redirect.c" <<'C'
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <stdio.h>
#include <sys/socket.h>
int connect(int fd, const struct sockaddr *addr, socklen_t len) {
    static int (*real_connect)(int, const struct sockaddr *, socklen_t);
    if (!real_connect) real_connect = dlsym(RTLD_NEXT, "connect");
    if (addr->sa_family == AF_INET && len >= sizeof(struct sockaddr_in)) {
        struct sockaddr_in local = *(const struct sockaddr_in *)addr;
        if (ntohl(local.sin_addr.s_addr) != INADDR_LOOPBACK) { errno = ECONNREFUSED; return -1; }
        if (ntohs(local.sin_port) == 8080) {
            local.sin_port = htons(MOCK_PORT);
            fprintf(stderr, "SMOKE_HYBRID_REDIRECT\n");
        }
        if (ntohs(local.sin_port) != MOCK_PORT) { errno = ECONNREFUSED; return -1; }
        return real_connect(fd, (const struct sockaddr *)&local, sizeof(local));
    }
    if (addr->sa_family == AF_INET6) { errno = ECONNREFUSED; return -1; }
    return real_connect(fd, addr, len);
}
C
cc -shared -fPIC -DMOCK_PORT="$HYBRID_PORT" -o "$HYBRID_TMP/redirect.so" "$HYBRID_TMP/redirect.c" -ldl
TMPDIR="$HYBRID_TMP" timeout 120s xvfb-run -a -s '-screen 0 1540x980x24 -noreset' bash "$0" --inside 2>&1 | tee "$HYBRID_LOG/session.log"
