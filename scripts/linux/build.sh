#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
if (( $# != 0 )); then
    printf '用法：%s\n' "$0" >&2
    exit 2
fi

binary=target/release/subtitle-crew
archive=SubtitleCrew-Linux-x64.tar.gz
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
(cd -- "$scratch" && sha256sum "$archive" >"$archive.sha256")
mv -f -- "$scratch/$archive" "$scratch/$archive.sha256" target/
printf '已打包 target/%s（glibc %s）\n' "$archive" "$glibc"
