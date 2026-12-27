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
deb=SubtitleCrew-Linux-x64.deb
(cd target && sha256sum --strict -c "$deb.sha256")
test "$(dpkg-deb -f "target/$deb" Package)" = subtitle-crew
test "$(dpkg-deb -f "target/$deb" Architecture)" = amd64
test "$(dpkg-deb -f "target/$deb" Version)" = "$(awk -F'"' '/^version = / {print $2;exit}' Cargo.toml)"
dpkg-deb -x "target/$deb" "$scratch/deb"
usr="$scratch/deb/usr"
entry=share/applications/org.karlsideprojects.SubtitleCrew.desktop
cmp "$executable" "$usr/lib/subtitle-crew/subtitle-crew"
cmp assets/logo.png "$usr/share/icons/hicolor/512x512/apps/subtitle-crew.png"
grep -Fx 'Exec=/usr/bin/subtitle-crew %f' "$usr/$entry"
grep -Fx 'Terminal=false' "$usr/$entry"
if command -v desktop-file-validate >/dev/null; then desktop-file-validate "$usr/$entry"; fi
if [[ ${TEST_INSTALLED_DEB:-0} == 1 ]]; then
    cmp "$usr/$entry" "/usr/$entry"
    cmp "$usr/lib/subtitle-crew/launch" /usr/bin/subtitle-crew
    timeout 900s dbus-run-session -- xvfb-run -a bash -s -- "/usr/$entry" "$app" <<'INNER'
set -eu
unset WAYLAND_DISPLAY
export GDK_BACKEND=x11 XDG_SESSION_TYPE=x11
gio launch "$1"
until xwininfo -root -tree | grep -q '字幕小隊.*1200x760'; do
    sleep 1
done
test -x "$2/asr/bin/python3"
test -s "$2/asr-install.sha256"
INNER
fi

# 在解包副本模擬斷線、略過、重試與再次啟動，避免碰到使用者的安裝。
(
    export XDG_DATA_HOME="$scratch/模擬 安裝"
    export PATH="$usr/bin:$PATH"
    lib="$usr/lib/subtitle-crew"
    cat >"$lib/install-asr.sh" <<'MOCK'
echo attempt >>"$1/attempts"
[[ $(wc -l <"$1/attempts") -ge 3 ]] || exit 1
mkdir -p "$1/asr/bin"
ln -s /usr/bin/python3 "$1/asr/bin/python3"
MOCK
    cat >"$usr/bin/zenity" <<'MOCK'
#!/bin/bash
case $1 in
    --progress) cat >/dev/null ;;
    --question) [[ ${RETRY:-0} == 1 ]] ;;
    *) exit 2 ;;
esac
MOCK
    printf '#!/bin/bash\necho "$1" >>"$XDG_DATA_HOME/opened"\n' >"$lib/subtitle-crew"
    chmod +x "$usr/bin/zenity"
    timeout 10s "$usr/bin/subtitle-crew" 略過
    test ! -e "$XDG_DATA_HOME/SubtitleCrew/asr-install.sha256"
    RETRY=1 timeout 10s "$usr/bin/subtitle-crew" 重試
    timeout 10s "$usr/bin/subtitle-crew" 再開
    test "$(wc -l <"$XDG_DATA_HOME/SubtitleCrew/attempts")" = 3
    diff <(printf '%s\n' 略過 重試 再開) "$XDG_DATA_HOME/opened"
)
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
