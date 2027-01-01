#!/usr/bin/env bash
set -euo pipefail

root=$(dirname -- "$(realpath -- "${BASH_SOURCE[0]}")")
app="${XDG_DATA_HOME:-"$HOME/.local/share"}/SubtitleCrew"
runtime="$app/asr"
if (( EUID == 0 )); then
    printf '%s\n' '請從一般使用者的應用程式選單開啟字幕小隊。' >&2
    exit 1
fi

setup_asr() (
    umask 077
    if ! mkdir -p -- "$app" || ! exec 9>"$app/install.lock" || ! flock 9; then
        zenity --error --title='字幕小隊' --text='無法儲存語音辨識工具。你仍可開啟字幕小隊。' || true
        return
    fi
    marker="$app/asr-install.sha256"
    stamp=$(sha256sum "$root/install-asr.sh")
    stamp=${stamp%% *}
    if [[ -x $runtime/bin/python3 && -f $marker && $(<"$marker") == "$stamp" ]]; then
        return
    fi
    while true; do
        if {
            if bash "$root/install-asr.sh" "$app" >"$app/asr-install.log" 2>&1; then
                printf '%s\n' "$stamp" >"$marker" || exit 1
                printf '100\n'
            else
                printf '100\n'
                exit 1
            fi
        } | zenity --progress --pulsate --auto-close --no-cancel --title='字幕小隊' \
                --text='正在準備語音辨識工具。GPU 版本可能需要下載數 GB，時間依網路速度而定。'; then
            return
        fi
        if ! zenity --question --title='字幕小隊' --ok-label='重試' --cancel-label='先開啟' \
                --text='語音辨識工具安裝失敗。你可以重試，或先開啟字幕小隊，下次啟動再安裝。'; then
            return
        fi
    done
)

setup_asr
if [[ -x $runtime/bin/python3 ]]; then
    export PATH="$runtime/bin:$PATH"
fi
SUBTITLE_CREW_SYSTEM_LAUNCH=1 exec "$root/subtitle-crew" "$@"
