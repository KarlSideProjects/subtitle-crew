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
python3 -B scripts/test_film_manifest.py
python3 -B scripts/test_film_job.py
python3 -B scripts/test_film_report.py
./scripts/test-hook.sh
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
exit "$status"
