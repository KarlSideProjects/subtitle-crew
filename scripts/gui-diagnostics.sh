#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/gui-probe.sh
run=${1:-}
[[ $# == 1 && $run =~ ^run\.[A-Za-z0-9]+$ ]] || exit 2
input="target/gui-runs/$run"
output="target/gui-diagnostics/$run"
[[ -d $input && ! -L $input && ! -L target/gui-runs && ! -L target && ! -L target/gui-diagnostics ]]
mkdir -p target/gui-diagnostics
mkdir "$output"
if [[ -f $input/phases.txt && ! -L $input/phases.txt ]]; then
    grep -E '^phase=[a-z-]+ elapsed=[0-9]+s status=[0-9]+$' "$input/phases.txt" > "$output/phases.txt" || true
fi
while IFS= read -r -d '' trace; do
    folder=${trace%/*}
    relative=${folder#"$input/"}
    [[ $relative =~ ^gui-[a-z0-9-]+(/[a-z0-9-]+)?$ ]] || continue
    dest="$output/$relative"
    mkdir -p "$dest"
    grep -E '^(event=SMOKE_[A-Z0-9_]+ expected=[0-9]+ observed=[0-9]+ elapsed=[0-9]+s status=[0-9]+|frame=[a-z0-9-]+ elapsed=[0-9]+s|app_exit=[0-9]+|script=gui-[a-z-]+\.sh line=[0-9]+ elapsed=[0-9]+s status=[0-9]+)$' \
        "$trace" > "$dest/trace.txt" || true
    if [[ -f $folder/observed.txt && ! -L $folder/observed.txt ]]; then
        grep -E '^SMOKE_[A-Z0-9_]+$' "$folder/observed.txt" > "$dest/observed.txt" || true
    fi
    if [[ -f $folder/crash.txt && ! -L $folder/crash.txt ]]; then
        cp "$folder/crash.txt" "$dest/"
    fi
    if [[ -f $folder/failure.png && ! -L $folder/failure.png ]]; then
        cp "$folder/failure.png" "$dest/"
    fi
    find "$folder" -maxdepth 1 -type f -regextype posix-extended -regex '.*/model-buttons-failed-[0-9]+x[0-9]+\.png' -exec cp {} "$dest/" \;
    find "$folder" -maxdepth 1 -type f -name '*session.log' -print0 | sort -z | while IFS= read -r -d '' session; do
        gui_failure_reasons "$session"
    done > "$dest/reasons.txt"
done < <(find "$input" -maxdepth 3 -type f -name trace.txt -print0)
# A runner may fail before opening a display.
printf 'GUI run %s\n' "$run" > "$output/run.txt"
