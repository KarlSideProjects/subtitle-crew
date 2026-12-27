#!/usr/bin/env bash
set -euo pipefail

fail() {
    local message="$1 請從應用程式選單重新開啟字幕小隊。"
    if declare -F cleanup >/dev/null; then
        cleanup
        trap - EXIT
    fi
    printf '%s\n' "$message" >&2
    zenity --error --title='字幕小隊更新' --text="$message" || true
    exit 1
}

[[ $# == 4 ]] || fail '更新參數不完整。'
pid=$1
package=$2
expected=$3
executable=$4
directory=$(dirname -- "${BASH_SOURCE[0]}")
directory=$(realpath -e -- "$directory") || fail '找不到更新暫存資料夾。'
case $package in
    "$directory/SubtitleCrew-Linux-x64.deb"|"$directory/SubtitleCrew-Linux-x64.tar.gz") ;;
    *) fail '更新檔位置不正確。' ;;
esac
if [[ ! ${directory##*/} =~ ^subtitle-crew-update-[[:alnum:]]+$ ||
      $(stat -c '%u:%a' -- "$directory") != "$EUID:700" ||
      ${BASH_SOURCE[0]} != "$directory/update.sh" ||
      -L $directory/update.sh || -L $package ]]; then
    fail '更新暫存資料夾無法確認。'
fi

unpacked=
cleanup() {
    if [[ -n $unpacked ]]; then rm -rf -- "$unpacked"; fi
    rm -f -- "$package" "$directory/update.sh"
    rmdir -- "$directory" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

if [[ ! $pid =~ ^[1-9][0-9]{0,6}$ || $pid == 1 ||
      ! $expected =~ ^[0-9a-f]{64}$ ||
      $executable != /* || ! -x $executable || ! -f $package ]]; then
    fail '更新參數不正確。'
fi

# 以啟動時間辨認同一個程序，避免繼續等重用同一 PID 的程序。
process_start() {
    local stat
    local -a fields
    stat=$(cat "/proc/$pid/stat" 2>/dev/null) || return 1
    read -ra fields <<< "${stat##*) }"
    [[ ${fields[0]} != Z ]] || return 1
    printf '%s\n' "${fields[19]}"
}
if start=$(process_start); then
    deadline=$((SECONDS + 30))
    while [[ $(process_start) == "$start" ]]; do
        (( SECONDS < deadline )) || fail '舊版還在執行，更新已停止。'
        sleep .2
    done
fi

digest=$(sha256sum <"$package") || fail '無法檢查更新檔。'
[[ ${digest%% *} == "$expected" ]] || fail '更新檔校驗失敗。'

cache="${XDG_CACHE_HOME:-$HOME/.cache}/SubtitleCrew/updates"
cached="$cache/${package##*/}"
save_retry() (
    umask 077
    [[ $cache = /* && ! -L $cache ]] || exit 1
    mkdir -p -- "$cache" || exit 1
    tmp=$(mktemp "$cache/.retry.XXXXXXXX") || exit 1
    trap 'rm -f -- "$tmp"' EXIT
    cp -- "$package" "$tmp" && mv -fT -- "$tmp" "$cached"
)

case $package in
    *.deb)
        [[ $executable == */lib/subtitle-crew/subtitle-crew ]] || fail '找不到系統版啟動器。'
        launcher="${executable%/lib/subtitle-crew/subtitle-crew}/bin/subtitle-crew"
        if ! pkexec /usr/bin/apt-get install -y --no-remove "$package" >/dev/null 2>&1; then
            if save_retry; then
                fail '授權取消或安裝失敗。已保留安裝包，重試同一版本時會重新驗證。'
            fi
            fail '未能安裝或保留更新檔，請檢查系統授權和可用空間。'
        fi
        if [[ $cache = /* && ! -L $cache && -f $cached && ! -L $cached ]]; then
            rm -f -- "$cached" || true
        fi
        ;;
    *.tar.gz)
        [[ $executable == */target/release/subtitle-crew ]] || fail '找不到使用者版啟動器。'
        launcher="${executable%/target/release/subtitle-crew}/start.sh"
        unpacked=$(mktemp -d "$directory/unpacked.XXXXXXXX") || fail '無法準備更新資料夾。'
        tar -xzf "$package" -C "$unpacked" >/dev/null 2>&1 || fail '無法解開更新檔。'
        bash "$unpacked/SubtitleCrew-Linux-x64/Install.sh" --without-asr >/dev/null 2>&1 ||
            fail '未能安裝更新。'
        ;;
esac

cleanup
trap - EXIT
unset -f cleanup
[[ -x $launcher ]] || fail '更新後找不到啟動器。'
shopt -s execfail
exec "$launcher" </dev/null >/dev/null 2>&1 || fail '更新後無法重新開啟。'
