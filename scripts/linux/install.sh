#!/usr/bin/env bash
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
system_tools=true
asr=true
for arg in "$@"; do
    case $arg in
        --skip-system-tools) system_tools=false ;;
        --without-asr) asr=false ;;
        *) printf '用法：%s [--skip-system-tools] [--without-asr]\n' "$0" >&2; exit 2 ;;
    esac
done
[[ $(uname -s) == Linux && $(uname -m) == x86_64 ]] || {
    printf '%s\n' '此安裝包需要 Linux x64。' >&2
    exit 1
}
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
[[ $data = /* && $data != *$'\r'* && $data != *$'\n'* ]] || {
    printf '%s\n' 'XDG_DATA_HOME 須為沒有換行符號的絕對路徑。' >&2
    exit 1
}
app="$data/SubtitleCrew"
mkdir -p -- "$app"
exec 9>"$app/install.lock"
flock 9

if $system_tools; then
    packages=(ca-certificates ffmpeg fonts-noto-cjk libxcb1 libxcb-xkb1 libxkbcommon0
        libxkbcommon-x11-0 libvulkan1 libgcc-s1 mesa-vulkan-drivers zenity
        tesseract-ocr tesseract-ocr-eng)
    if $asr; then packages+=(python3-venv); fi

    missing=()
    for package in "${packages[@]}"; do
        if ! dpkg-query -W -f='${Architecture} ${db:Status-Status}\n' "$package" 2>/dev/null |
            grep -Ex '(amd64|all) installed' >/dev/null; then
            missing+=("$package")
        fi
    done
    if (( ${#missing[@]} )); then
        printf '從系統 APT 套件來源安裝缺少的工具。\n'
        if (( EUID == 0 )); then
            elevate=()
        elif [[ -t 0 ]] && command -v sudo >/dev/null; then
            elevate=(sudo)
        elif command -v pkexec >/dev/null; then
            elevate=(pkexec)
        else
            printf '%s\n' '找不到 sudo 或 pkexec，請先透過系統安裝工具補齊套件。' >&2
            exit 1
        fi
        "${elevate[@]}" /usr/bin/apt-get update
        "${elevate[@]}" /usr/bin/apt-get install -y --no-remove --no-upgrade --no-install-recommends "${missing[@]}"
    fi
fi

libraries=$(ldd "$root/target/release/subtitle-crew" 2>&1) || {
    printf '%s\n' "$libraries" >&2
    exit 1
}
if [[ $libraries == *'not found'* ]]; then
    printf '%s\n' "$libraries" >&2
    exit 1
fi
for tool in ffmpeg ffprobe ffplay zenity tesseract; do
    if ! command -v "$tool" >/dev/null; then
        printf '缺少 %s，請補齊後重跑安裝。\n' "$tool" >&2
        exit 1
    fi
done
if $asr; then
    bash "$root/scripts/install-asr.sh" "$app"
fi

if [[ $root != "$app" ]]; then
    stage=$(mktemp -d "$app/install.XXXXXXXX")
    trap 'rm -rf -- "$stage"' EXIT
    install -Dm755 "$root/target/release/subtitle-crew" "$stage/subtitle-crew"
    install -d -- "$app/target/release"
    install -Dm755 "$root/start.sh" "$app/start.sh"
    install -Dm755 "$root/scripts/install-desktop.sh" "$app/scripts/install-desktop.sh"
    install -Dm644 "$root/assets/logo.png" "$app/assets/logo.png"
    install -Dm644 "$root/LICENSE" "$app/LICENSE"
    install -Dm644 "$root/GPUI-LICENSE-APACHE" "$app/GPUI-LICENSE-APACHE"
    mv -fT -- "$stage/subtitle-crew" "$app/target/release/subtitle-crew"
fi
"$app/scripts/install-desktop.sh"
printf '已安裝。請從應用程式選單開啟「字幕小隊」，也可執行 %s/start.sh。\n' "$app"
