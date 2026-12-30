#!/usr/bin/env bash
# Only synthetic data from the preview smoke test is recorded.
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD/target/gui-runs"
[[ ! -L target && ! -L $root ]] || exit 2
case "$#:${1:-}" in
    0:)
        mkdir -p "$root"
        run=$(mktemp -d "$root/run.XXXXXXXXXX")
        export GUI_RUN_ID="${run##*/}"
        ;;
    1:--suite) run="$root/${GUI_RUN_ID:?}" ;;
    2:--verify) run="$root/$2"; GUI_RUN_ID=$2 ;;
    *) echo '用法：./scripts/capture-ui.sh [--verify run.輪次]' >&2; exit 2 ;;
esac
[[ $GUI_RUN_ID =~ ^run\.[A-Za-z0-9]+$ && -d $run && ! -L $run ]] || exit 2
dir="$run/gui-preview-smoke"
if [[ ${1:-} == --verify ]]; then
    python3 -B scripts/preview_report.py verify "$dir"
else
    python3 -B assets/cat/check_preview.py --self-test
    python3 -B scripts/test_preview_report.py
    ./scripts/gui-smoke.sh --preview-only
    python3 -B scripts/preview_report.py check "$dir"
    for name in preview preview-small; do
        ffmpeg -nostdin -v error -n -i "$dir/$name.mp4" \
            -filter_complex 'fps=12,scale=800:-2:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse=dither=bayer' \
            -loop 0 "$dir/$name.gif"
    done
fi
python3 -B assets/cat/check_preview.py "$dir"
if [[ ${1:-} != --verify ]]; then
    python3 -B scripts/preview_report.py seal "$dir"
fi
printf '雙語預覽驗收通過：%s\n' "$dir"
