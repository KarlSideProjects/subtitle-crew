#!/usr/bin/env bash

script_dir=$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd) || exit 1
if [[ -z "${SUBTRANS_CMD+x}" && -x "$script_dir/target/hybrid-tools/subtitle-crew/llm-subtrans/subtrans" ]]; then
    export SUBTRANS_CMD="$script_dir/target/hybrid-tools/subtitle-crew/llm-subtrans/subtrans"
fi
binary="$script_dir/target/release/subtitle-crew"
if [[ ! -x "$binary" ]]; then
    binary="$script_dir/target/debug/subtitle-crew"
fi
if [[ ! -x "$binary" ]]; then
    printf '%s\n' '找不到已建置的字幕小隊執行檔。' >&2
    exit 1
fi

check_libraries() {
    libraries=$(ldd "$binary") || {
        printf '%s\n' '無法檢查執行檔的動態函式庫。' >&2
        return 1
    }
}

check_libraries || exit 1
packages=()
while read -r library; do
    case "$library" in
        libxcb.so.1) packages+=(libxcb1) ;;
        libxkbcommon.so.0) packages+=(libxkbcommon0) ;;
        libxkbcommon-x11.so.0) packages+=(libxkbcommon-x11-0) ;;
        libxcb-xkb.so.1) packages+=(libxcb-xkb1) ;;
        libXau.so.6) packages+=(libxau6) ;;
        libXdmcp.so.6) packages+=(libxdmcp6) ;;
        *) printf '缺少未支援自動安裝的函式庫：%s\n' "$library" >&2; exit 1 ;;
    esac
done < <(printf '%s\n' "$libraries" | awk '$2 == "=>" && $3 == "not" && $4 == "found" { print $1 }')

if (( ${#packages[@]} )); then
    printf '%s\n' '需要系統授權來安裝缺少的執行環境。' >&2
    if ! /usr/bin/pkexec /usr/bin/apt-get install -y --no-remove --no-upgrade --no-install-recommends "${packages[@]}"; then
        printf '%s\n' '安裝相依套件失敗或未獲授權，請確認套件來源與系統設定。' >&2
        exit 1
    fi
    check_libraries || exit 1
    if [[ "$libraries" == *'not found'* ]]; then
        printf '%s\n' '安裝後仍有缺少的函式庫，請檢查系統環境。' >&2
        exit 1
    fi
fi
exec "$binary" "$@"
