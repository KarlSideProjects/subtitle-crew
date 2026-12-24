#!/usr/bin/env bash
# Test staged content in a disposable repository without starting the desktop.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
git init -q "$tmp"
cd "$tmp"
git config user.name Test
git config user.email test@example.invalid
cp "$root/.githooks/pre-commit" hook
printf 'fn main() {}\n' > good.rs
printf '#!/bin/bash\ntrue\n' > good.sh
git add good.rs good.sh
./hook
printf 'fn main( {\n' > good.rs
./hook
printf 'fn main( {\n' > bad.rs
git add bad.rs
if ./hook >/dev/null 2>&1; then echo 'Invalid staged Rust accepted' >&2; exit 1; fi
git reset -q -- bad.rs
printf 'if then\n' > bad.sh
git add bad.sh
if ./hook >/dev/null 2>&1; then echo 'Invalid staged shell accepted' >&2; exit 1; fi
git reset -q -- bad.sh
printf 'trailing \n' > whitespace.txt
git add whitespace.txt
if ./hook >/dev/null 2>&1; then echo 'Staged whitespace accepted' >&2; exit 1; fi
git reset -q -- whitespace.txt
for path in .env sample.srt private/result.json secret.pem; do
    mkdir -p "$(dirname "$path")"
    printf 'synthetic\n' > "$path"
    git add -f "$path"
    if ./hook >/dev/null 2>&1; then echo "Protected path accepted: $path" >&2; exit 1; fi
    git reset -q -- "$path"
done
printf '%s\n' 'Staged hook checks passed'
