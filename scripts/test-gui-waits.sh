#!/usr/bin/env bash
# A fixed wait hides a race until CI is slow. Every one must say what it waits for.
set -euo pipefail
cd "$(dirname "$0")/.."
unexplained() { grep -HnE '\bsleep\b *\(?[0-9.$]' "$@" | grep -vE '# wait: .+'; }
sample=$(mktemp)
trap 'rm -f "$sample"' EXIT
printf '%s\n' 'xdotool click 1' 'sleep 1' 'time.sleep(0.5)' 'sleep .2 # wait: 輪詢事件' > "$sample"
[[ $(unexplained "$sample" | wc -l) == 2 ]] || { echo '固定等待檢查未攔下反例' >&2; exit 1; }
if unexplained scripts/gui-*.sh scripts/check-model-buttons.py .agents/skills/verify/scripts/verify.sh; then
    echo '請改用 gui_sync 或等事件。確實需要等待時，在行尾寫「# wait: 原因」' >&2
    exit 1
fi
