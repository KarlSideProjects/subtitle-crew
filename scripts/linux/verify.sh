#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
archive=SubtitleCrew-Linux-x64.tar.gz
asr=(--without-asr)
case "${1:-}" in
    '') ;;
    --with-asr) asr=() ;;
    *) printf '用法：%s [--with-asr]\n' "$0" >&2; exit 2 ;;
esac
(( $# <= 1 )) || exit 2
(cd target && sha256sum --check --strict "$archive.sha256")

scratch=$(mktemp -d "$PWD/target/linux-verify.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
tar -xzf "target/$archive" -C "$scratch"
package="$scratch/SubtitleCrew-Linux-x64"
cmp LICENSE "$package/LICENSE"
cmp assets/logo.png "$package/assets/logo.png"
executable="$package/target/release/subtitle-crew"
strings "$executable" >"$scratch/executable-strings"
if grep -Eq '(/home/(karl|runner)/|/root/\.cargo/|Workspace/KarlSpace)' "$scratch/executable-strings"; then
    printf '%s\n' '發行版仍含建置帳號的路徑。' >&2
    exit 1
fi

export HOME="$scratch/測試 帳號"
export XDG_DATA_HOME="$HOME/data" XDG_CACHE_HOME="$HOME/cache" XDG_CONFIG_HOME="$HOME/config"
export XDG_RUNTIME_DIR="$HOME/runtime"
export SUBTITLE_CREW_ASR_DEVICE=cpu
mkdir -pm 700 -- "$XDG_RUNTIME_DIR"
app="$XDG_DATA_HOME/SubtitleCrew"
desktop="$XDG_DATA_HOME/applications/subtitle-crew.desktop"
bash "$package/Install.sh" --skip-system-tools "${asr[@]}"
cmp "$package/target/release/subtitle-crew" "$app/target/release/subtitle-crew"
cmp "$package/assets/logo.png" "$XDG_DATA_HOME/icons/hicolor/512x512/apps/subtitle-crew.png"
grep -Fx 'Name=字幕小隊' "$desktop"
grep -Fx 'Icon=subtitle-crew' "$desktop"
if command -v desktop-file-validate >/dev/null; then desktop-file-validate "$desktop"; fi

printf '1\n00:00:01,000 --> 00:00:03,000\nThis is a synthetic subtitle.\n' >"$HOME/合成 字幕.srt"
cp -- "$HOME/合成 字幕.srt" "$scratch/original.srt"
mkdir -p -- "$XDG_CACHE_HOME/SubtitleCrew"
touch -- "$XDG_CACHE_HOME/SubtitleCrew/preserve" "$app/preserve"
bash "$package/Install.sh" --skip-system-tools "${asr[@]}"
test -f "$XDG_CACHE_HOME/SubtitleCrew/preserve"
test -f "$app/preserve"
if (( ${#asr[@]} == 0 )); then test -x "$app/asr/bin/python3"; fi

for icd in /usr/share/vulkan/icd.d/lvp*.json; do
    if [[ -f $icd ]]; then export VK_DRIVER_FILES="$icd"; break; fi
done
unset WAYLAND_DISPLAY
export GDK_BACKEND=x11 XDG_SESSION_TYPE=x11
timeout 40s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24' bash -s -- "$app" "$HOME/合成 字幕.srt" <<'INNER'
set -euo pipefail
"$1/start.sh" "$2" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for ((i = 0; i < 120; i++)); do
    if xwininfo -root -tree | grep -E '字幕小隊.*1200x760' >/dev/null; then
        exit 0
    fi
    kill -0 "$pid" 2>/dev/null || exit 1
    sleep .2
done
printf '%s\n' '安裝後未能開出字幕小隊主視窗。' >&2
exit 1
INNER
cmp "$HOME/合成 字幕.srt" "$scratch/original.srt"
printf '%s\n' 'Linux 安裝、重裝、圖示和合成字幕開窗通過。'
if (( ${#asr[@]} > 0 )); then printf '%s\n' '跳過 ASR 依賴下載，可用 --with-asr 驗證。'; fi
