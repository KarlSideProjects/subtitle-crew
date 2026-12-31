#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export PATH="$HOME/.cargo/bin:$PATH"
export LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"

usage() {
    printf '用法：%s [--no-gui | --asr | --settings | --loading | --crew | --preview | --ui | --slow | --windows]\n' "$0" >&2
    exit 2
}
(( $# <= 1 )) || usage

run=
log_phase() {
    if [[ -n $run ]]; then
        printf 'phase=%s elapsed=%ds status=%d\n' "$1" "$((SECONDS - $2))" "$3" >> "$run/phases.txt"
    fi
}

start_phase() {
    local name=$1 started=$SECONDS
    shift
    set -m
    (
        trap 'exit 143' TERM
        trap 'exit 130' INT
        trap 'log_phase "$name" "$started" "$?"' EXIT
        "$@"
    ) &
    phase_pid=$!
    set +m
}

check_phase() {
    start_phase "$@"
    wait "$phase_pid"
}

stop_checks() {
    trap '' INT TERM
    local status=$1 active attempt
    local -a groups
    active=$(jobs -p)
    if [[ -n $active ]]; then
        # GNU timeout and some GUI workers create their own process groups.
        mapfile -t groups < <(ps -eo pid=,ppid=,pgid= | awk -v active="$active" '
            BEGIN {
                split(active, roots, /[[:space:]]+/)
                for (i in roots) groups[roots[i]] = 1
            }
            { parent[$1] = $2; group[$1] = $3 }
            END {
                do {
                    changed = 0
                    for (pid in parent) {
                        if (pid in owned) continue
                        if (!(group[pid] in groups) && !(parent[pid] in owned)) continue
                        owned[pid] = 1
                        groups[group[pid]] = 1
                        changed = 1
                    }
                } while (changed)
                # Give the phase shell its signal before stopping its nested command.
                for (i in roots) if (roots[i] > 0) {
                    print "-" roots[i]
                    delete groups[roots[i]]
                }
                for (pgid in groups) if (pgid > 0) print "-" pgid
            }')
        kill -TERM -- "${groups[@]}" 2>/dev/null || true
        kill -CONT -- "${groups[@]}" 2>/dev/null || true
        for attempt in {1..20}; do
            kill -0 -- "${groups[@]}" 2>/dev/null || break
            sleep .1
        done
        kill -KILL -- "${groups[@]}" 2>/dev/null || true
        wait
    fi
    log_phase check 0 "$status" || true
    exit "$status"
}
trap 'stop_checks 130' INT
trap 'stop_checks 143' TERM

run_selected() {
    case $1 in
        --asr)
            python3 -B scripts/test_cohere_infer.py
            cargo test --locked --offline --bin subtitle-crew asr::tests
            cargo test --locked --offline --bin subtitle-crew video::tests
            ./scripts/gui-smoke.sh --asr-only
            ;;
        --settings)
            cargo test --locked --offline --lib -- tuning film::tests
            cargo test --locked --offline --bin subtitle-crew gui_settings::tests
            ./scripts/gui-smoke.sh --settings-only
            ;;
        --crew)
            cargo test --locked --offline --bin subtitle-crew gui_cat::tests
            ./scripts/gui-smoke.sh --crew-only
            ;;
        --loading) ./scripts/gui-smoke.sh --loading-only ;;
        --preview) ./scripts/capture-ui.sh ;;
        --ui)
            ./scripts/gui-smoke.sh --crew-only
            ./scripts/capture-ui.sh
            ./scripts/gui-smoke.sh
            ./scripts/gui-blind-smoke.sh
            ./scripts/gui-hybrid-smoke.sh
            ./scripts/gui-repair-smoke.sh --mock-built
            ;;
        --slow)
            # Crew and preview suites measure animation timing, so slowed redraws do not apply.
            export SUBTRANS_SMOKE_SLOW_MS=150
            ./scripts/gui-smoke.sh
            ./scripts/gui-blind-smoke.sh
            ./scripts/gui-hybrid-smoke.sh
            ./scripts/gui-repair-smoke.sh --mock-built
            ;;
        --windows)
            if [[ ${OS:-} == Windows_NT ]]; then
                powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/windows/Build.ps1
                powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/windows/Verify.ps1 -SkipWindow
            else
                pwsh -NoProfile -File scripts/windows/Build.ps1 -CrossBuilt
                (cd target && sha256sum --check --strict SubtitleCrew-Windows-x64.zip.sha256)
                printf '%s\n' 'SKIP: 原生 Windows 安裝驗收'
            fi
            ;;
        *) usage ;;
    esac
}

case ${1:-} in
    ''|--no-gui) ;;
    *) check_phase "${1#--}" run_selected "$1"; exit ;;
esac

preflight() {
    if [[ $(git rev-parse --show-toplevel 2>/dev/null || true) == "$PWD" ]]; then
        bash .githooks/pre-commit --tracked
    fi
    for tool in bash cargo rustfmt ffmpeg ffprobe python3; do
        if ! command -v "$tool" >/dev/null 2>&1; then
            printf '缺少必要工具：%s\n' "$tool" >&2
            exit 1
        fi
    done

    for script in start.sh scripts/*.sh; do
        bash -n "$script"
    done
    python3 -B .agents/skills/subtitle-crew-dev/scripts/test_gate27.py
    python3 -B scripts/test_benchmark.py
    python3 -B scripts/test_screen_cards.py
    python3 -B scripts/test_cohere_infer.py
    python3 -B scripts/test_film_manifest.py
    python3 -B scripts/test_film_job.py
    python3 -B scripts/test_film_report.py
    python3 -B scripts/test_graphify_sync.py
    python3 -B scripts/test_graphify_build.py
    ./scripts/test-hook.sh
    ./scripts/test-setup-subtrans.sh
    ./scripts/test-gui-assertions.sh
    ./scripts/test-gui-diagnostics.sh
    ./scripts/test-release.sh
    ./scripts/test-navigation.sh
    ./scripts/test-gpu-matrix.sh
    cargo fmt --all -- --check
    cargo build --locked --offline --no-default-features --examples
    cargo test --locked --offline --no-default-features --test acceptance
    cargo clippy --locked --all-targets -- -D warnings
}
check_phase preflight preflight

run_tests() {
    bash .agents/skills/cue-writeback/run.sh
    cargo test --locked --all-targets
    cargo test --locked --no-default-features --lib
    cargo build --locked
}

if [[ ${1:-} == --no-gui ]]; then
    check_phase core run_tests
    printf '%s\n' 'SKIP: GUI 測試（--no-gui）'
    exit 0
fi

# Do not accept a run directory from the caller.
mkdir -p target/gui-runs
run=$(mktemp -d "$PWD/target/gui-runs/run.XXXXXXXXXX")
GUI_RUN_ID=${run##*/}
export GUI_RUN_ID
printf 'GUI 驗收輪次：%s/target/gui-runs/%s\n' "$PWD" "$GUI_RUN_ID" >&2
if [[ -n ${GITHUB_OUTPUT:-} ]]; then printf 'gui_run_id=%s\n' "$GUI_RUN_ID" >> "$GITHUB_OUTPUT"; fi

# Both suites launch target/debug/examples/mock. Finish replacing it before either starts.
check_phase build-mock cargo build --example mock --locked --offline
start_phase gui-smoke ./scripts/gui-smoke.sh --mock-built
gui=$phase_pid
start_phase core run_tests
tests=$phase_pid
status=0
wait "$tests" || { status=$?; echo "核心驗收失敗 ($status)" >&2; }
wait "$gui" || { status=$?; echo "GUI 驗收失敗 ($status)，可單跑 ./scripts/gui-smoke.sh" >&2; }
check_phase gui-crew-smoke ./scripts/gui-smoke.sh --crew-only || { status=$?; echo "角色驗收失敗 ($status)，可單跑 ./scripts/check.sh --crew" >&2; }
check_phase gui-preview-smoke ./scripts/capture-ui.sh --suite || { status=$?; echo "預覽驗收失敗 ($status)，可單跑 ./scripts/check.sh --preview" >&2; }
check_phase gui-blind-smoke ./scripts/gui-blind-smoke.sh || { status=$?; echo "盲審 GUI 驗收失敗 ($status)，可單跑 ./scripts/gui-blind-smoke.sh" >&2; }
check_phase gui-hybrid-smoke ./scripts/gui-hybrid-smoke.sh || { status=$?; echo "混合初翻 GUI 驗收失敗 ($status)，可單跑 ./scripts/gui-hybrid-smoke.sh" >&2; }
check_phase gui-repair-smoke ./scripts/gui-repair-smoke.sh --mock-built || { status=$?; echo "補譯 GUI 驗收失敗 ($status)，可單跑 ./scripts/gui-repair-smoke.sh" >&2; }
exit "$status"
