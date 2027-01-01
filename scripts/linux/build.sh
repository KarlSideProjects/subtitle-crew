#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
if (( $# != 0 )); then
    printf '用法：%s\n' "$0" >&2
    exit 2
fi

binary=target/release/subtitle-crew
archive=SubtitleCrew-Linux-x64.tar.gz
deb=SubtitleCrew-Linux-x64.deb
version=$(awk -F'"' '/^version = "/ { print $2; exit }' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo 'Cargo.toml 版號格式不符' >&2; exit 1; }
if [[ ! -x $binary ]]; then
    printf '%s\n' '請先執行 cargo build --locked --release。' >&2
    exit 1
fi
header=$(LC_ALL=C readelf -h "$binary")
if [[ $header != *ELF64* || $header != *X86-64* ]]; then
    printf '%s\n' '需要 Linux x64 執行檔。' >&2
    exit 1
fi
glibc=$(readelf --version-info "$binary" | sed -nE 's/.*Name: GLIBC_([.0-9]+).*/\1/p' | sort -V | tail -1)
if [[ -z $glibc || $(printf '%s\n' "$glibc" 2.39 | sort -V | tail -1) != 2.39 ]]; then
    printf '執行檔需要 glibc %s，請在 Ubuntu 24.04 建置。\n' "${glibc:-未知}" >&2
    exit 1
fi

scratch=$(mktemp -d "$PWD/target/linux-build.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
stage="$scratch/SubtitleCrew-Linux-x64"
install -Dm755 "$binary" "$stage/target/release/subtitle-crew"
install -Dm755 scripts/linux/launch.sh "$stage/start.sh"
install -Dm755 scripts/linux/install.sh "$stage/Install.sh"
install -Dm755 scripts/linux/install-asr.sh "$stage/scripts/install-asr.sh"
install -Dm755 scripts/install-desktop.sh "$stage/scripts/install-desktop.sh"
install -Dm644 assets/logo.png "$stage/assets/logo.png"
install -Dm644 LICENSE "$stage/LICENSE"
install -Dm644 docs/GPUI-LICENSE-APACHE "$stage/GPUI-LICENSE-APACHE"
install -Dm644 scripts/linux/README.md "$stage/README.md"
tar -czf "$scratch/$archive" -C "$scratch" SubtitleCrew-Linux-x64
deb_stage="$scratch/deb"
install -d "$deb_stage/DEBIAN" "$deb_stage/usr/bin" "$deb_stage/usr/share/applications"
install -Dm755 "$binary" "$deb_stage/usr/lib/subtitle-crew/subtitle-crew"
install -Dm755 scripts/linux/deb-launch.sh "$deb_stage/usr/lib/subtitle-crew/launch"
install -Dm755 scripts/linux/install-asr.sh "$deb_stage/usr/lib/subtitle-crew/install-asr.sh"
ln -s ../lib/subtitle-crew/launch "$deb_stage/usr/bin/subtitle-crew"
install -Dm644 assets/logo.png "$deb_stage/usr/share/icons/hicolor/512x512/apps/subtitle-crew.png"
install -Dm644 LICENSE "$deb_stage/usr/share/doc/subtitle-crew/copyright"
install -Dm644 docs/GPUI-LICENSE-APACHE "$deb_stage/usr/share/doc/subtitle-crew/GPUI-LICENSE-APACHE"
cat >"$deb_stage/DEBIAN/control" <<CONTROL
Package: subtitle-crew
Version: $version
Section: video
Priority: optional
Architecture: amd64
Maintainer: KarlSideProjects
Depends: bash, ca-certificates, libc6 (>= 2.39), libgcc-s1, libxcb1, libxcb-xkb1, libxkbcommon0, libxkbcommon-x11-0, libvulkan1, mesa-vulkan-drivers, ffmpeg, zenity, pkexec, tesseract-ocr, tesseract-ocr-eng, fonts-noto-cjk, python3-venv, util-linux
Homepage: https://github.com/KarlSideProjects/subtitle-crew
Description: Subtitle Crew desktop subtitle workflow
 Open subtitles, transcribe video audio and review translations.
CONTROL
cat >"$deb_stage/usr/share/applications/org.karlsideprojects.SubtitleCrew.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=字幕小隊（系統版）
Exec=/usr/bin/subtitle-crew %f
Icon=subtitle-crew
StartupWMClass=org.karlsideprojects.SubtitleCrew
Terminal=false
Categories=AudioVideo;
DESKTOP
dpkg-deb --root-owner-group -Zgzip --build "$deb_stage" "$scratch/$deb"

(cd -- "$scratch" && sha256sum "$archive" >"$archive.sha256" && sha256sum "$deb" >"$deb.sha256")
mv -f -- "$scratch/$archive" "$scratch/$archive.sha256" "$scratch/$deb" "$scratch/$deb.sha256" target/
printf '已打包 target/%s 和 target/%s（glibc %s）\n' "$deb" "$archive" "$glibc"
