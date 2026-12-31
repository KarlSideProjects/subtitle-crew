#!/usr/bin/env bash
# Exercise check.sh's exit statuses without starting Cargo or a desktop.
set -euo pipefail
unset GITHUB_OUTPUT
# Window timeouts must never include a wait for Cargo's shared build lock.
if grep -nE 'cargo test .*gui_tests::gui_smoke -- ' "$(dirname "$0")"/gui-*.sh; then
    echo '視窗測試必須直接啟動已建置的 SMOKE_APP' >&2
    exit 1
fi
# Xvfb resets when its last client leaves and signals xvfb-run again. During cleanup that
# makes dash report a failed command's own status for rm: exit 5 and an orphaned Xvfb.
if git -C "$(dirname "$0")/.." grep -nE 'xvfb-run -a' -- '*.sh' ':!scripts/test-check.sh' | grep -v -- '-noreset'; then
    echo 'xvfb-run 必須加上 -noreset' >&2
    exit 1
fi
"$(dirname "$0")/test-gui-waits.sh"
# Every stop that waits for a person must say why the program cannot continue by itself.
check_stops() {
    python3 - "$@" <<'PY'
import re
import sys

missing = []
for path in sys.argv[1:]:
    lines = open(path, encoding="utf-8").read().splitlines()
    for number, line in enumerate(lines):
        if re.search(r"this\.(flow\.error = Some\(|job_error = true)", line):
            if not any(re.search(r"// stop: \S", near) for near in lines[max(0, number - 8):number]):
                missing.append(f"停下來等使用者時要寫 // stop: 原因　{path}:{number + 1}")
sys.exit("\n".join(missing) or 0)
PY
}
check_stops "$(dirname "$0")"/../src/*.rs
if check_stops <(echo 'this.flow.error = Some("停".into());') 2>/dev/null; then
    echo '停頓檢查未攔下反例' >&2
    exit 1
fi
# The Windows updater must stay inside the app, and nothing it runs may wait forever.
check_updater() {
    python3 - "$@" <<'PY'
import re
import sys

rules = (
    (r"CREATE_NEW_CONSOLE|creation_flags\(0x0*10\)", "更新不得開啟終端機視窗"),
    (r"&\s+(\"?\$(bin|smi|amdDir)\b|\"\$runtime\\)", "檢查工具要經 Invoke-Tool 設時間上限"),
    (r"Get-CimInstance(?!.*-OperationTimeoutSec)", "系統查詢要設 -OperationTimeoutSec"),
    (r"\.WaitForExit\(\)", "等待程序結束要設時間上限"),
    (r"Start-Process.*-Wait\b(?!.*# watchdog: \S)", "沒有時間上限的等待要寫 # watchdog: 原因"),
)
found = [
    f"{message}　{path}:{number}"
    for path in sys.argv[1:]
    for number, line in enumerate(open(path, encoding="utf-8-sig"), 1)
    for pattern, message in rules
    if re.search(pattern, line)
]
sys.exit("\n".join(found) or 0)
PY
}
check_updater "$(dirname "$0")"/windows/{Install,InstallAmd,Update}.ps1 "$(dirname "$0")"/../src/{gui_update,update_install}.rs
for bad in 'cmd.creation_flags(0x00000010);' '& "$bin\ffmpeg.exe" -version' '$a = & $smi --query-gpu=x' '& "$runtime\python.exe" -I' \
    'Get-CimInstance -ClassName Win32_Processor' '$process.WaitForExit()' 'Start-Process a.exe -Wait'; do
    if check_updater <(printf '%s\n' "$bad") 2>/dev/null; then
        printf '更新檢查未攔下反例：%s\n' "$bad" >&2
        exit 1
    fi
done
"$(dirname "$0")/test-gui-assertions.sh"
"$(dirname "$0")/test-gui-diagnostics.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/scripts" "$tmp/.cargo/bin" "$tmp/.agents/skills/"{cue-writeback,subtitle-crew-dev/scripts}
cp "$(dirname "$0")/"{check.sh,gui-run.sh} "$tmp/scripts/"
cd "$tmp"
export HOME=$PWD
touch start.sh scripts/test_cohere_infer.py .agents/skills/subtitle-crew-dev/scripts/test_gate27.py
touch scripts/test_graphify_build.py
printf '%s\n' 'import os, sys' 'sys.exit(int(os.environ.get("GRAPH_TEST", "0")))' > scripts/test_graphify_sync.py
printf '%s\n' 'import os, sys' 'sys.exit(int(os.environ.get("BENCHMARK", "0")))' > scripts/test_benchmark.py
printf '%s\n' 'import os, sys' 'sys.exit(int(os.environ.get("CARDS", "0")))' > scripts/test_screen_cards.py
for test in manifest job report; do
    printf '%s\n' 'import os, sys' "sys.exit(int(os.environ.get('FILM_${test^^}', '0')))" > "scripts/test_film_${test}.py"
done
printf '%s\n' '#!/bin/bash' 'exit "${HOOK:-0}"' > scripts/test-hook.sh
chmod +x scripts/test-hook.sh
printf '%s\n' '#!/bin/bash' 'exit "${SETUP:-0}"' > scripts/test-setup-subtrans.sh
chmod +x scripts/test-setup-subtrans.sh
printf '%s\n' '#!/bin/bash' 'exit "${GUI_ASSERTIONS:-0}"' > scripts/test-gui-assertions.sh
chmod +x scripts/test-gui-assertions.sh
for name in gui-diagnostics release navigation gpu-matrix; do
    printf '%s\n' '#!/bin/bash' 'exit "${EXTRA_CHECK:-0}"' > "scripts/test-$name.sh"
    chmod +x "scripts/test-$name.sh"
done
cat > .cargo/bin/cargo <<'SH'
#!/bin/bash
printf 'cargo %s\n' "$*" >> calls
SH
chmod +x .cargo/bin/cargo
printf '%s\n' '#!/bin/bash' 'printf "powershell %s\n" "$*" >> calls' > .cargo/bin/powershell.exe
chmod +x .cargo/bin/powershell.exe
ln -s /bin/true .cargo/bin/rustfmt
cat > scripts/block-phase.sh <<'SH'
#!/bin/bash
case " ${BLOCK_PHASES:-} " in
    *" $1 "*)
        timeout 30s bash -c 'echo "$$" > "$1"; exec sleep 30' bash "pid.$1"
        ;;
esac
SH
printf '%s\n' 'bash scripts/block-phase.sh core' 'exit "$CORE"' > .agents/skills/cue-writeback/run.sh
printf '%s\n' '#!/bin/bash' 'source scripts/gui-run.sh' 'if [[ ${1:-} == --crew-only ]]; then gui_run_dir gui-crew-smoke >/dev/null || exit 2; echo crew >> calls; exit "${CREW:-0}"; fi' 'log=$(gui_run_dir gui-smoke)' 'printf "gui %s%s\n" "${1:-}" "${SUBTRANS_SMOKE_SLOW_MS:+ slow=$SUBTRANS_SMOKE_SLOW_MS}" >> calls' 'bash scripts/block-phase.sh gui-smoke' 'exit "$GUI"' > scripts/gui-smoke.sh
printf '%s\n' '#!/bin/bash' 'source scripts/gui-run.sh' 'log=$(gui_run_dir gui-blind-smoke)' 'bash scripts/block-phase.sh gui-blind-smoke' 'exit "${BLIND:-0}"' > scripts/gui-blind-smoke.sh
printf '%s\n' '#!/bin/bash' 'source scripts/gui-run.sh' 'log=$(gui_run_dir gui-hybrid-smoke)' 'touch hybrid-ran' 'exit "${HYBRID:-0}"' > scripts/gui-hybrid-smoke.sh
printf '%s\n' '#!/bin/bash' 'source scripts/gui-run.sh' 'log=$(gui_run_dir gui-repair-smoke)' 'touch repair-ran' '[[ ${1:-} == --mock-built ]] || exit 2' 'exit "${REPAIR:-0}"' > scripts/gui-repair-smoke.sh
cat > scripts/capture-ui.sh <<'SH'
#!/bin/bash
source scripts/gui-run.sh
gui_run_dir gui-preview-smoke >/dev/null || exit 2
echo preview >> calls
exit "${PREVIEW:-0}"
SH
chmod +x scripts/capture-ui.sh scripts/gui-smoke.sh scripts/gui-blind-smoke.sh scripts/gui-hybrid-smoke.sh scripts/gui-repair-smoke.sh

check_status() {
    local status=0
    CORE=$1 GUI=$2 ./scripts/check.sh "${@:4}" || status=$?
    [[ $status == "$3" ]] || { echo "Expected $3, got $status" >&2; exit 1; }
}
check_status 0 0 0
[[ $(grep -cx crew calls) == 1 ]]
CREW=18 check_status 0 0 18
PREVIEW=17 check_status 0 0 17
check_status 7 0 7
check_status 0 3 3
status=0
BLIND=4 CORE=0 GUI=0 ./scripts/check.sh || status=$?
[[ $status == 4 ]] || { echo "Expected blind GUI failure 4, got $status" >&2; exit 1; }
status=0
HYBRID=5 CORE=0 GUI=0 ./scripts/check.sh || status=$?
[[ $status == 5 ]] || { echo "Expected hybrid GUI failure 5, got $status" >&2; exit 1; }
status=0
REPAIR=6 CORE=0 GUI=0 ./scripts/check.sh || status=$?
[[ $status == 6 ]] || { echo "Expected repair GUI failure 6, got $status" >&2; exit 1; }
rm hybrid-ran repair-ran
PREVIEW=17 check_status 0 3 0 --no-gui
[[ ! -e hybrid-ran && ! -e repair-ran ]] || { echo '--no-gui ran hybrid GUI' >&2; exit 1; }
check_status 0 0 2 --bad
check_status 0 0 2 --ui --settings

mv target/gui-runs target/full-runs
for mode in asr settings; do
    : > calls
    check_status 99 0 0 "--$mode"
    if [[ $mode == asr ]]; then
        expected=$(printf '%s\n' 'cargo test --locked --offline --bin subtitle-crew asr::tests' \
            'cargo test --locked --offline --bin subtitle-crew video::tests' 'gui --asr-only')
    else
        expected=$(printf '%s\n' 'cargo test --locked --offline --lib -- tuning film::tests' \
            'cargo test --locked --offline --bin subtitle-crew gui_settings::tests' 'gui --settings-only')
    fi
    [[ $(cat calls) == "$expected" ]]
    rm -r target/gui-runs
done

: > calls
CREW=19 check_status 99 3 19 --crew
[[ $(cat calls) == $'cargo test --locked --offline --bin subtitle-crew gui_cat::tests\ncrew' ]]
rm -r target/gui-runs

: > calls
check_status 99 3 3 --loading
[[ $(cat calls) == 'gui --loading-only' ]]
rm -r target/gui-runs

: > calls
PREVIEW=17 check_status 99 0 17 --preview
[[ $(cat calls) == preview ]]
rm -r target/gui-runs
: > calls
check_status 99 0 0 --ui
[[ $(cat calls) == $'crew\npreview\ngui ' && -e hybrid-ran && -e repair-ran ]]
rm -r target/gui-runs

rm hybrid-ran repair-ran
: > calls
check_status 99 0 0 --slow
[[ $(cat calls) == 'gui  slow=150' && -e hybrid-ran && -e repair-ran ]]
rm -r target/gui-runs

: > calls
OS=Windows_NT check_status 99 77 0 --windows
[[ $(cat calls) == "$(printf '%s\n' \
    'powershell -NoProfile -ExecutionPolicy Bypass -File scripts/windows/Build.ps1' \
    'powershell -NoProfile -ExecutionPolicy Bypass -File scripts/windows/Verify.ps1 -SkipWindow')" ]]
EXTRA_CHECK=13 check_status 0 0 13 --no-gui
mv target/full-runs target/gui-runs
status=0
GRAPH_TEST=13 CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
[[ $status == 13 ]] || exit 1
status=0
HOOK=9 CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
[[ $status == 9 ]] || { echo "Expected hook failure 9, got $status" >&2; exit 1; }
status=0
BENCHMARK=8 CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
[[ $status == 8 ]] || { echo "Expected benchmark failure 8, got $status" >&2; exit 1; }
status=0
CARDS=6 CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
[[ $status == 6 ]] || { echo "Expected screen cards failure 6, got $status" >&2; exit 1; }
status=0
SETUP=10 CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
[[ $status == 10 ]] || { echo "Expected setup failure 10, got $status" >&2; exit 1; }
status=0
GUI_ASSERTIONS=12 CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
[[ $status == 12 ]] || { echo "Expected GUI assertion failure 12, got $status" >&2; exit 1; }

for test in MANIFEST JOB REPORT; do
    status=0
    env "FILM_${test}=11" CORE=0 GUI=0 ./scripts/check.sh --no-gui || status=$?
    [[ $status == 11 ]] || { echo "Expected film $test failure 11, got $status" >&2; exit 1; }
done

# Concurrent checks get separate runs, and all suites in each share that run.
mkdir -p target/gui-runs
before=$(find target/gui-runs -mindepth 1 -maxdepth 1 -type d | wc -l)
CORE=0 GUI=0 ./scripts/check.sh & first=$!
CORE=0 GUI=0 ./scripts/check.sh & second=$!
wait "$first"
wait "$second"
after=$(find target/gui-runs -mindepth 1 -maxdepth 1 -type d | wc -l)
[[ $((after - before)) == 2 ]]
for run in target/gui-runs/run.*; do
    grep -qE '^phase=gui-smoke elapsed=[0-9]+s status=[03]$' "$run/phases.txt"
    for suite in gui-smoke gui-crew-smoke gui-preview-smoke gui-blind-smoke gui-hybrid-smoke gui-repair-smoke; do
        [[ -d $run/$suite ]] || { echo "Missing $suite in $run" >&2; exit 1; }
    done
done
source scripts/gui-run.sh
unset GUI_RUN_ID
one=$(gui_run_dir gui-smoke)
two=$(gui_run_dir gui-smoke)
[[ $one != "$two" && -d $one && -d $two ]]
GUI_RUN_ID=../../outside
if gui_run_dir gui-smoke; then echo 'Accepted invalid run ID' >&2; exit 1; fi
GUI_RUN_ID=${one%/*}; GUI_RUN_ID=${GUI_RUN_ID##*/}
if gui_run_dir gui-smoke; then echo 'Overwrote existing suite' >&2; exit 1; fi
unset GUI_RUN_ID

check_interrupt() {
    local signal=$1 expected=$2 check started_file run_dir attempt phase pid state status=0
    shift 2
    set -m
    BLOCK_PHASES="$*" CORE=0 GUI=0 ./scripts/check.sh > interrupt.log 2>&1 &
    check=$!
    set +m
    for phase; do
        started_file="pid.$phase"
        for attempt in {1..100}; do
            [[ ! -s $started_file ]] || break
            kill -0 "$check"
            sleep .05
        done
        [[ -s $started_file ]]
    done
    kill "-$signal" "$check"
    wait "$check" || status=$?
    [[ $status == "$expected" ]] || { echo "Expected $signal exit $expected, got $status" >&2; exit 1; }
    run_dir=$(sed -n 's/^GUI 驗收輪次：//p' interrupt.log)
    grep -qE "^phase=check elapsed=[0-9]+s status=$expected$" "$run_dir/phases.txt"
    for phase; do
        grep -qE "^phase=$phase elapsed=[0-9]+s status=143$" "$run_dir/phases.txt"
        pid=$(cat "pid.$phase")
        state=$(ps -p "$pid" -o stat= || true)
        [[ ! $state || $state == Z* ]] || { echo "Process $pid survived $signal during $phase" >&2; exit 1; }
        rm "pid.$phase"
    done
    [[ ! -d $run_dir/gui-hybrid-smoke && ! -d $run_dir/gui-repair-smoke ]]
}
check_interrupt TERM 143 gui-smoke core
check_interrupt INT 130 gui-blind-smoke
