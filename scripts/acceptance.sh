#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
export PATH="$HOME/.cargo/bin:$PATH"
cargo run --manifest-path "$root/Cargo.toml" --locked --offline --no-default-features --example acceptance -- "$@"
(
    cd "$2"
    files=(project.json translated.srt report.json terms.json review.json)
    if [[ -f final-tw.json && -f final-tw.srt ]]; then
        files+=(final-tw.json final-tw.srt)
    fi
    if [[ -f v11-state.json ]]; then files+=(identity.json v11-state.json v11-records.json draft.srt); fi
    if [[ -f glossary-audit.json ]]; then files+=(glossary-audit.json); fi
    sha256sum "${files[@]}" > SHA256SUMS
)
