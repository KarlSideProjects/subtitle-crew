#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export PATH="$HOME/.cargo/bin:$PATH"
export LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"

if (( $# > 1 )) || { (( $# == 1 )) && [[ "$1" != --no-gui ]]; }; then
    printf '用法：%s [--no-gui]\n' "$0" >&2
    exit 2
fi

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
./scripts/test-hook.sh
./scripts/test-setup-subtrans.sh
./scripts/test-gui-assertions.sh
cargo fmt --all -- --check
cargo build --locked --offline --no-default-features --examples
cargo test --locked --offline --no-default-features --test acceptance
cargo clippy --locked --all-targets -- -D warnings

run_tests() {
    bash .agents/skills/cue-writeback/run.sh
    cargo test --locked --all-targets
    cargo test --locked --no-default-features --lib
    cargo build --locked
}

if [[ ${1:-} == --no-gui ]]; then
    run_tests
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
cargo build --example mock --locked --offline
set -m
./scripts/gui-smoke.sh --mock-built &
gui=$!
run_tests &
tests=$!
set +m
stop_checks() {
    kill -TERM -- "-$gui" "-$tests" 2>/dev/null || true
    wait
}
trap 'stop_checks; exit 130' INT
trap 'stop_checks; exit 143' TERM
status=0
wait "$tests" || { status=$?; echo "核心驗收失敗 ($status)" >&2; }
wait "$gui" || { status=$?; echo "GUI 驗收失敗 ($status)" >&2; }
./scripts/gui-blind-smoke.sh || { status=$?; echo "盲審 GUI 驗收失敗 ($status)" >&2; }
./scripts/gui-hybrid-smoke.sh || { status=$?; echo "混合初翻 GUI 驗收失敗 ($status)" >&2; }
./scripts/gui-repair-smoke.sh --mock-built || { status=$?; echo "補譯 GUI 驗收失敗 ($status)" >&2; }
exit "$status"
