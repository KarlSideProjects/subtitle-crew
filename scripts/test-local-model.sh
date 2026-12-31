#!/usr/bin/env bash
set -euo pipefail

usage() {
    printf '用法：%s [--server <llama-server> --model <GGUF 檔案> [--alias <模型名稱>]]\n' "${0##*/}"
    printf '預設使用已啟動的 127.0.0.1:8080 服務。指定兩個檔案時會暫時啟動 CPU 服務。\n'
}
fail() {
    printf '%s\n' "$*" >&2
    exit 1
}
argument_error() {
    printf '%s\n' "$*" >&2
    usage >&2
    exit 2
}

server= model= alias=
while (( $# )); do
    case $1 in
        -h|--help) usage; exit 0 ;;
        --server|--model|--alias)
            [[ -n ${2:-} && $2 != --* ]] || argument_error "缺少 $1 的值。"
            name=${1#--}
            [[ -z ${!name} ]] || argument_error "$1 只能指定一次。"
            printf -v "$name" '%s' "$2"
            shift 2
            ;;
        *) argument_error "未知參數：$1" ;;
    esac
done
if [[ -n $server || -n $model || -n $alias ]]; then
    [[ -n $server && -n $model ]] || argument_error '請同時指定 --server 和 --model。'
    [[ -f $server && -x $server ]] || argument_error 'llama-server 檔案不存在或無法執行。'
    [[ -f $model && -r $model && $model == *.gguf ]] || argument_error 'GGUF 檔案不存在或無法讀取。'
    [[ $server == /* ]] || server="$PWD/$server"
    [[ $model == /* ]] || model="$PWD/$model"
    alias=${alias:-${model##*/}}
    # Keep the supplied symlink path so llama-server can find adjacent shards.
fi

cd "$(dirname "$0")/.."
source scripts/gui-run.sh
export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
export CARGO_TARGET_DIR="$PWD/target"
export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
for name in $(compgen -e); do
    case $name in
        *_API_KEY|*_API_TOKEN|*_AUTH_TOKEN|SUBTRANS_TOKEN|LLAMA_ARG_*) unset "$name" ;;
    esac
done
for cmd in python3 cargo dbus-run-session timeout xvfb-run Xvfb xauth xwininfo xdotool ffmpeg xclip; do
    command -v "$cmd" >/dev/null || fail "缺少驗收工具：$cmd"
done

query_model() {
    python3 -B - <<'PY'
import http.client
import json
import sys

conn = http.client.HTTPConnection("127.0.0.1", 8080, timeout=2)
try:
    conn.request("GET", "/v1/models")
    response = conn.getresponse()
    if not 200 <= response.status < 300:
        raise ValueError(f"服務回傳 HTTP {response.status}")
    limit = 1024 * 1024
    body = response.read(limit + 1)
    if len(body) > limit:
        raise ValueError("模型清單超過 1 MiB")
    data = json.loads(body)["data"]
    if not isinstance(data, list) or any(not isinstance(item, dict) for item in data):
        raise ValueError("模型清單格式無效")
    loaded = []
    for item in data:
        status = item.get("status")
        if (
            status is None
            or status == "loaded"
            or (isinstance(status, dict) and status.get("value") == "loaded")
        ):
            loaded.append(item)
    if len(loaded) != 1:
        raise ValueError(f"需要恰好一個已載入模型，目前有 {len(loaded)} 個")
    model_id = loaded[0].get("id")
    if not isinstance(model_id, str) or not model_id.strip() or "\n" in model_id or "\r" in model_id:
        raise ValueError("模型識別無效")
except (http.client.HTTPException, OSError, ValueError, KeyError, TypeError) as error:
    sys.exit(f"無法使用 127.0.0.1:8080 的模型：{error}")
finally:
    conn.close()
print(model_id)
PY
}

umask 077
unset GUI_RUN_ID
logdir=$(gui_run_dir gui-local-model-smoke)
tmp=$(mktemp -d)
server_pid= desktop_pid=
cleanup() {
    for pid in "$desktop_pid" "$server_pid"; do
        [[ -n $pid ]] || continue
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
    if ! awk -v dir="$tmp/" 'index($5, dir) == 1 { found = 1 } END { exit !found }' /proc/self/mountinfo; then
        rm -rf -- "$tmp"
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [[ -n $server ]]; then
    python3 -B - <<'PY'
import socket
import sys

with socket.socket() as listener:
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        listener.bind(("127.0.0.1", 8080))
    except OSError as error:
        sys.exit(f"無法啟動暫時服務，127.0.0.1:8080 無法綁定：{error}")
PY
    LD_LIBRARY_PATH="${server%/*}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$server" \
        --host 127.0.0.1 --port 8080 --model "$model" --alias "$alias" \
        -ngl 0 -c 4096 -np 1 -t 8 >"$logdir/server.log" 2>&1 &
    server_pid=$!
    deadline=$((SECONDS + 240))
    until model_id=$(query_model 2>"$logdir/model-query.log"); do
        if ! kill -0 "$server_pid" 2>/dev/null || (( SECONDS >= deadline )); then
            cat "$logdir/model-query.log" >&2
            fail "本機模型啟動失敗，請查看 $logdir/server.log"
        fi
        sleep 1
    done
    kill -0 "$server_pid" 2>/dev/null && [[ $model_id == "$alias" ]] ||
        fail "服務程序或模型名稱不符，請查看 $logdir/server.log"
else
    model_id=$(query_model) || exit 1
fi
printf '已載入模型：%s\n' "$model_id"

cargo build --locked --offline --bin subtitle-crew >"$logdir/build.log" 2>&1 ||
    fail "本機測試版建置失敗，請查看 $logdir/build.log"
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" XDG_RUNTIME_DIR="$tmp/runtime" XDG_STATE_HOME="$tmp/state"
mkdir "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME"
unset WAYLAND_DISPLAY SUBTRANS_SMOKE_ENDPOINT SUBTRANS_SMOKE_FILE SUBTRANS_JOURNEY_LEGACY
export GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_SESSION_TYPE=x11
for icd in /usr/share/vulkan/icd.d/lvp_icd.json /usr/share/vulkan/icd.d/lvp_icd.x86_64.json; do
    if [[ -r $icd ]]; then
        export VK_DRIVER_FILES="$icd"
        break
    fi
done

TMPDIR="$tmp" timeout --kill-after=5s 240s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' \
    bash -s -- "$logdir" "$model_id" >"$logdir/session.log" 2>&1 <<'BASH' &
set -euo pipefail
logdir=$1 model_id=$2
target/debug/subtitle-crew >"$logdir/app.log" 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || true; wait "$app" 2>/dev/null || true' EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

deadline=$((SECONDS + 30))
while :; do
    window=$(xwininfo -root -tree | awk '/1200x760/ && !id {id=$1} END {print id}')
    [[ -n $window ]] && break
    kill -0 "$app" 2>/dev/null && (( SECONDS < deadline )) ||
        { echo '找不到字幕小隊視窗。' >&2; exit 1; }
    sleep .2
done
xdotool windowsize "$window" 1200 760 windowmove "$window" 172 110

# X11 can report a window before its first interactive frame.
deadline=$((SECONDS + 30))
while :; do
    ffmpeg -y -loglevel error -f x11grab -video_size 1200x760 -i "$DISPLAY+172,110" -frames:v 1 "$logdir/home.png"
    pixel=$(ffmpeg -loglevel error -i "$logdir/home.png" -vf crop=1:1:100:535 -pix_fmt rgb24 -f rawvideo - | od -An -tx1)
    [[ ${pixel// /} == ad452a ]] && break
    kill -0 "$app" 2>/dev/null && (( SECONDS < deadline )) ||
        { echo '首頁選影片按鈕未就緒。' >&2; exit 1; }
    sleep .2
done
xdotool windowfocus --sync "$window" mousemove --window "$window" 1130 32 click 1
python3 -B scripts/check-model-buttons.py "$window" "$logdir" --real "$model_id"
BASH
desktop_pid=$!
wait "$desktop_pid" || fail "本機模型介面驗收失敗，請查看 $logdir/session.log 和 app.log"
desktop_pid=
printf '本機模型介面驗收通過。日誌位於 %s\n' "$logdir"
