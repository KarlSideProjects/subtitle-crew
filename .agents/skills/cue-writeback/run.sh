#!/usr/bin/env bash
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
root=$(cd "$(dirname "$0")/../../.." && pwd)
case "${1:-}" in ''|--bounded-only) ;; *) echo 'usage: run.sh [--bounded-only]' >&2; exit 2;; esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp "$root/Cargo.toml" "$root/Cargo.lock" "$tmp/"
cp -R "$root/src" "$tmp/src"
mkdir "$tmp/tests"
cp "$root/.agents/skills/cue-writeback/verifier.rs" "$tmp/tests/cue_writeback.rs"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/cue-writeback}"
cd "$tmp"
cargo test --locked --offline --no-default-features --test cue_writeback bounded -- --nocapture
cargo test --locked --offline --no-default-features --test cue_writeback normal_reload -- --nocapture
if [[ "${1:-}" != --bounded-only ]]; then
    cargo test --locked --offline --no-default-features --test cue_writeback boundary_reload -- --nocapture
    cargo test --locked --offline --no-default-features --test cue_writeback penultimate_reload -- --nocapture
fi
