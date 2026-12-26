#!/usr/bin/env bash
# Exercise check.sh's exit statuses without starting Cargo or a desktop.
set -euo pipefail
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/scripts" "$tmp/.cargo/bin" "$tmp/.agents/skills/"{cue-writeback,subtitle-crew-dev/scripts}
cp "$(dirname "$0")/check.sh" "$tmp/scripts/"
cd "$tmp"
export HOME=$PWD
touch start.sh .agents/skills/subtitle-crew-dev/scripts/test_gate27.py
printf '%s\n' 'import os, sys' 'sys.exit(int(os.environ.get("BENCHMARK", "0")))' > scripts/test_benchmark.py
for test in manifest job report; do
    printf '%s\n' 'import os, sys' "sys.exit(int(os.environ.get('FILM_${test^^}', '0')))" > "scripts/test_film_${test}.py"
done
printf '%s\n' '#!/bin/bash' 'exit "${HOOK:-0}"' > scripts/test-hook.sh
chmod +x scripts/test-hook.sh
ln -s /bin/true .cargo/bin/cargo
ln -s /bin/true .cargo/bin/rustfmt
echo 'exit "$CORE"' > .agents/skills/cue-writeback/run.sh
printf '%s\n' '#!/bin/bash' 'exit "$GUI"' > scripts/gui-smoke.sh
chmod +x scripts/gui-smoke.sh

check_status() {
    local status=0
    CORE=$1 GUI=$2 ./scripts/check.sh "${@:4}" || status=$?
    [[ $status == "$3" ]] || { echo "Expected $3, got $status" >&2; exit 1; }
}
check_status 0 0 0
check_status 7 0 7
check_status 0 3 3
check_status 0 3 0 --no-gui
check_status 0 0 2 --bad
status=0
HOOK=9 CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
[[ $status == 9 ]] || { echo "Expected hook failure 9, got $status" >&2; exit 1; }
status=0
BENCHMARK=8 CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
[[ $status == 8 ]] || { echo "Expected benchmark failure 8, got $status" >&2; exit 1; }

for test in MANIFEST JOB REPORT; do
    status=0
    env "FILM_${test}=11" CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
    [[ $status == 11 ]] || { echo "Expected film $test failure 11, got $status" >&2; exit 1; }
done
