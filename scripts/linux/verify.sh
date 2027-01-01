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
dpkg-deb -f "target/$deb" Depends | grep -Eq '(^|, )pkexec(,|$)'
dpkg-deb -x "target/$deb" "$scratch/deb"
usr="$scratch/deb/usr"
entry=share/applications/org.karlsideprojects.SubtitleCrew.desktop
cmp "$executable" "$usr/lib/subtitle-crew/subtitle-crew"
cmp assets/logo.png "$usr/share/icons/hicolor/512x512/apps/subtitle-crew.png"
grep -Fx 'Exec=/usr/bin/subtitle-crew %f' "$usr/$entry"
grep -Fx 'Icon=subtitle-crew' "$usr/$entry"
grep -Fx "StartupWMClass=$(basename -- "$entry" .desktop)" "$usr/$entry"
grep -Fx 'Terminal=false' "$usr/$entry"
if command -v desktop-file-validate >/dev/null; then desktop-file-validate "$usr/$entry"; fi
if [[ ${TEST_INSTALLED_DEB:-0} == 1 ]]; then
    cmp "$usr/$entry" "/usr/$entry"
    cmp "$usr/lib/subtitle-crew/launch" /usr/bin/subtitle-crew
    timeout 900s dbus-run-session -- xvfb-run -a -s '-screen 0 1280x1024x24 -noreset' bash -s -- "/usr/$entry" "$app" <<'INNER'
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
    mock_usr="$scratch/mock-deb/usr"
    export PATH="$mock_usr/bin:$PATH"
    lib="$mock_usr/lib/subtitle-crew"
    install -Dm755 "$usr/lib/subtitle-crew/launch" "$lib/launch"
    mkdir -p "$mock_usr/bin"
    cp -P "$usr/bin/subtitle-crew" "$mock_usr/bin/"
    cat >"$lib/install-asr.sh" <<'MOCK'
echo attempt >>"$1/attempts"
[[ $(wc -l <"$1/attempts") -ge 3 ]] || exit 1
mkdir -p "$1/asr/bin"
ln -s /usr/bin/python3 "$1/asr/bin/python3"
MOCK
    cat >"$mock_usr/bin/zenity" <<'MOCK'
#!/bin/bash
case $1 in
    --progress) cat >/dev/null ;;
    --question) [[ ${RETRY:-0} == 1 ]] ;;
    *) exit 2 ;;
esac
MOCK
    printf '#!/bin/bash\ntest "$SUBTITLE_CREW_SYSTEM_LAUNCH" = 1 || exit 2\necho "$1" >>"$XDG_DATA_HOME/opened"\n' >"$lib/subtitle-crew"
    chmod +x "$mock_usr/bin/zenity" "$lib/subtitle-crew"
    timeout 10s "$mock_usr/bin/subtitle-crew" 略過
    test ! -e "$XDG_DATA_HOME/SubtitleCrew/asr-install.sha256"
    RETRY=1 timeout 10s "$mock_usr/bin/subtitle-crew" 重試
    timeout 10s "$mock_usr/bin/subtitle-crew" 再開
    test "$(wc -l <"$XDG_DATA_HOME/SubtitleCrew/attempts")" = 3
    diff <(printf '%s\n' 略過 重試 再開) "$XDG_DATA_HOME/opened"
)
bash "$package/Install.sh" --skip-system-tools "${asr[@]}"
cmp "$package/target/release/subtitle-crew" "$app/target/release/subtitle-crew"
cmp "$package/assets/logo.png" "$XDG_DATA_HOME/icons/hicolor/512x512/apps/subtitle-crew.png"
grep -Fx 'Name=字幕小隊' "$desktop"
grep -Fx 'Icon=subtitle-crew' "$desktop"
grep -Fx "StartupWMClass=$(basename -- "$desktop" .desktop)" "$desktop"
if command -v desktop-file-validate >/dev/null; then desktop-file-validate "$desktop"; fi

printf '1\n00:00:01,000 --> 00:00:03,000\nThis is a synthetic subtitle.\n' >"$HOME/合成 字幕.srt"
cp -- "$HOME/合成 字幕.srt" "$scratch/original.srt"
mkdir -p -- "$XDG_CACHE_HOME/SubtitleCrew"
touch -- "$XDG_CACHE_HOME/SubtitleCrew/preserve" "$app/preserve"
bash "$package/Install.sh" --skip-system-tools "${asr[@]}"
test -f "$XDG_CACHE_HOME/SubtitleCrew/preserve"
test -f "$app/preserve"
if (( ${#asr[@]} == 0 )); then test -x "$app/asr/bin/python3"; fi

# 使用實際壓縮包的 Install.sh，套件管理員與重啟改用本機替身。
(
    export UPDATE_TEST="$scratch/update-test"
    mkdir -p -- "$UPDATE_TEST/bin" "$UPDATE_TEST/SubtitleCrew-Linux-x64"
    export PATH="$UPDATE_TEST/bin:$PATH"
    cat >"$UPDATE_TEST/bin/pkexec" <<'MOCK'
#!/bin/bash
set -eu
[[ $# == 5 && $1 == /usr/bin/apt-get && $2 == install && $3 == -y &&
   $4 == --no-remove && -f $5 && $5 == *.deb ]] || exit 2
test -f "$UPDATE_TEST/old-exited"
touch "$UPDATE_TEST/apt"
[[ ${UPDATE_APT_ERROR:-0} == 0 ]]
MOCK
    cat >"$UPDATE_TEST/bin/zenity" <<'MOCK'
#!/bin/bash
printf '%s\n' "$*" >"$UPDATE_TEST/dialog"
MOCK
    cat >"$UPDATE_TEST/restart" <<'MOCK'
#!/bin/bash
touch "$UPDATE_TEST/restarted"
MOCK
    printf '#!/bin/bash\nprintf "i386 installed\\namd64 installed\\n"\n' >"$UPDATE_TEST/bin/dpkg-query"
    chmod +x "$UPDATE_TEST/bin/"* "$UPDATE_TEST/restart"
    old_exe="$UPDATE_TEST/usr/lib/subtitle-crew/subtitle-crew"
    install -Dm755 -- /bin/false "$old_exe"
    install -Dm755 -- "$UPDATE_TEST/restart" "$UPDATE_TEST/usr/bin/subtitle-crew"

    prepare_update() {
        update_dir=$(mktemp -d "$UPDATE_TEST/subtitle-crew-update-XXXXXXXX")
        update_file="$update_dir/SubtitleCrew-Linux-x64.$1"
        cp -- scripts/linux/update.sh "$update_dir/update.sh"
    }

    prepare_update deb
    printf '合成安裝檔\n' >"$update_file"
    hash=$(sha256sum <"$update_file")
    printf '保留\n' >"$UPDATE_TEST/preserve"
    (sleep .5; touch "$UPDATE_TEST/old-exited") &
    old=$!
    timeout 10s bash "$update_dir/update.sh" "$old" "$update_file" "${hash%% *}" "$old_exe"
    wait "$old"
    test -f "$UPDATE_TEST/apt"
    test -f "$UPDATE_TEST/restarted"
    test ! -e "$update_dir"

    cached="$XDG_CACHE_HOME/SubtitleCrew/updates/SubtitleCrew-Linux-x64.deb"
    for failure in hash apt; do
        rm -f -- "$UPDATE_TEST/restarted" "$UPDATE_TEST/apt"
        prepare_update deb
        printf '安裝檔\n' >"$update_file"
        hash=$(sha256sum <"$update_file")
        if [[ $failure == hash ]]; then
            printf '校驗後遭改寫\n' >>"$update_file"
        fi
        status=0
        UPDATE_APT_ERROR=1 timeout 10s bash "$update_dir/update.sh" "$old" "$update_file" "${hash%% *}" "$old_exe" || status=$?
        test "$status" = 1
        test ! -e "$UPDATE_TEST/restarted"
        test ! -e "$update_dir"
        grep -q '重新開啟字幕小隊' "$UPDATE_TEST/dialog"
        if [[ $failure == hash ]]; then
            test ! -e "$UPDATE_TEST/apt"
            test ! -e "$cached"
        else
            test -f "$UPDATE_TEST/apt"
            grep -q '已保留安裝包' "$UPDATE_TEST/dialog"
            prepare_update deb
            cp -- "$cached" "$update_file"
            timeout 10s bash "$update_dir/update.sh" "$old" "$update_file" "${hash%% *}" "$old_exe"
            test ! -e "$cached"
            test -f "$UPDATE_TEST/restarted"
        fi
    done

    prepare_update deb
    ln -s -- "$UPDATE_TEST/preserve" "$update_file"
    hash=$(sha256sum <"$update_file")
    status=0
    timeout 10s bash "$update_dir/update.sh" "$old" "$update_file" "${hash%% *}" "$old_exe" || status=$?
    test "$status" = 1
    test -L "$update_file"
    test -f "$UPDATE_TEST/preserve"
    grep -q '更新暫存資料夾無法確認' "$UPDATE_TEST/dialog"

    prepare_update tar.gz
    cp -a -- "$package/." "$UPDATE_TEST/SubtitleCrew-Linux-x64"
    install -m755 -- /bin/true "$UPDATE_TEST/SubtitleCrew-Linux-x64/target/release/subtitle-crew"
    install -m755 -- "$UPDATE_TEST/restart" "$UPDATE_TEST/SubtitleCrew-Linux-x64/start.sh"
    tar -czf "$update_file" -C "$UPDATE_TEST" SubtitleCrew-Linux-x64
    hash=$(sha256sum <"$update_file")
    mkdir -p "$app/asr"
    touch "$app/asr/preserve"
    timeout 10s bash "$update_dir/update.sh" "$old" "$update_file" "${hash%% *}" "$app/target/release/subtitle-crew"
    test -f "$UPDATE_TEST/restarted"
    cmp /bin/true "$app/target/release/subtitle-crew"
    test -f "$app/asr/preserve"
    test -f "$app/preserve"
    test -f "$UPDATE_TEST/preserve"
    test ! -e "$update_dir"
    install -m755 -- "$executable" "$app/target/release/subtitle-crew"
    install -m755 -- "$package/start.sh" "$app/start.sh"
)
printf '%s\n' 'Linux 更新通過套件安裝模擬、校驗失敗、授權失敗、暫存路徑防護與清理及壓縮版重新安裝。'

for icd in /usr/share/vulkan/icd.d/lvp*.json; do
    if [[ -f $icd ]]; then export VK_DRIVER_FILES="$icd"; break; fi
done
unset WAYLAND_DISPLAY
unset SUBTITLE_CREW_SYSTEM_LAUNCH
export GDK_BACKEND=x11 XDG_SESSION_TYPE=x11
deb_data="$scratch/deb-data"
deb_app="$deb_data/SubtitleCrew"
mkdir -p "$deb_app/asr/bin"
ln -s /usr/bin/python3 "$deb_app/asr/bin/python3"
stamp=$(sha256sum "$usr/lib/subtitle-crew/install-asr.sh")
printf '%s\n' "${stamp%% *}" >"$deb_app/asr-install.sha256"
timeout 60s dbus-run-session -- xvfb-run -a -s '-screen 0 1540x980x24 -noreset' bash -s -- \
    "$app/start.sh" "$desktop" "$usr/bin/subtitle-crew" "$usr/$entry" "$HOME/合成 字幕.srt" "$deb_data" <<'INNER'
set -euo pipefail
check_window() (
    expected_class=$(basename -- "$2" .desktop)
    "$1" "$3" &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
    for ((i = 0; i < 120; i++)); do
        window=$(xwininfo -root -tree | awk '/字幕小隊.*1200x760/ && !found { print $1; found=1 }')
        if [[ -n $window ]] &&
            xprop -id "$window" -notype WM_CLASS | grep -Fx "WM_CLASS = \"$expected_class\", \"$expected_class\"" &&
            xprop -id "$window" -notype -len 16 -f _NET_WM_ICON 32c ' = $0x$1\n' _NET_WM_ICON |
                grep -Fx '_NET_WM_ICON = 512x512'; then
            exit 0
        fi
        kill -0 "$pid" 2>/dev/null || break
        sleep .2
    done
    printf '無法驗證 %s 的主視窗識別與圖示。\n' "$expected_class" >&2
    exit 1
)
check_window "$1" "$2" "$5"
XDG_DATA_HOME="$6" check_window "$3" "$4" "$5"
INNER
cmp "$HOME/合成 字幕.srt" "$scratch/original.srt"
printf '%s\n' 'Linux 安裝、重裝、圖示和合成字幕開窗通過。'
if (( ${#asr[@]} > 0 )); then printf '%s\n' '跳過 ASR 依賴下載，可用 --with-asr 驗證。'; fi
