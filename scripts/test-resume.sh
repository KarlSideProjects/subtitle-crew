#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
./scripts/test-gui-assertions.sh
for name in resume_work_conservation_2500 cancellation_keeps_manual_edit_and_stops_dispatch; do
    cargo test --locked --offline --test resume_work_conservation "$name" -- --list | grep -F "$name: test" >/dev/null
    cargo test --locked --offline --test resume_work_conservation "$name"
done
for name in resume_after_restart_preserves_completed_work failure_events_have_deterministic_reason_codes; do
    cargo test --locked --offline --lib "$name" -- --list | grep -F "$name: test" >/dev/null
    cargo test --locked --offline --lib "$name"
done
cargo test --locked --offline --bin subtitle-crew workflow_state_matrix -- --list | grep -F 'workflow_state_matrix: test' >/dev/null
cargo test --locked --offline --bin subtitle-crew workflow_state_matrix
