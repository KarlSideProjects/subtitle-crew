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
mkdir -p .githooks scripts
cp "$root/.githooks/pre-commit" .githooks/pre-commit
cp "$root/scripts/check.sh" scripts/check.sh
printf 'fn main() {}\n' > good.rs
printf '#!/bin/bash\ntrue\n' > good.sh
mkdir -p nested/private-notes
printf 'synthetic\n' > nested/private-notes/movie.srt.txt
git add good.rs good.sh nested/private-notes/movie.srt.txt
./.githooks/pre-commit
git commit -qm 'Synthetic baseline'
printf 'fn main( {\n' > good.rs
./.githooks/pre-commit
printf 'fn main( {\n' > bad.rs
git add bad.rs
if ./.githooks/pre-commit >/dev/null 2>&1; then echo 'Invalid staged Rust accepted' >&2; exit 1; fi
git reset -q -- bad.rs
printf 'if then\n' > bad.sh
git add bad.sh
if ./.githooks/pre-commit >/dev/null 2>&1; then echo 'Invalid staged shell accepted' >&2; exit 1; fi
git reset -q -- bad.sh
printf 'trailing \n' > whitespace.txt
git add whitespace.txt
if ./.githooks/pre-commit >/dev/null 2>&1; then echo 'Staged whitespace accepted' >&2; exit 1; fi
git reset -q -- whitespace.txt
./.githooks/pre-commit --tracked
for path in .env sample.srt private/result.json secret.pem nested/MOVIE.SRT nested/.ENV.local nested/PRIVATE/result.json; do
    mkdir -p "$(dirname "$path")"
    printf 'synthetic\n' > "$path"
    git add -f "$path"
    if ./.githooks/pre-commit >/dev/null 2>&1; then echo "Protected path accepted: $path" >&2; exit 1; fi
    if ./.githooks/pre-commit --tracked >/dev/null 2>&1; then echo "Tracked protected path accepted: $path" >&2; exit 1; fi
    if ./scripts/check.sh --no-gui >"$tmp/check.log" 2>&1; then echo "CI accepted protected path: $path" >&2; exit 1; fi
    if ! grep -Fq "禁止提交私人資料或金鑰：$path" "$tmp/check.log"; then echo "CI failed for another reason: $path" >&2; exit 1; fi
    git reset -q -- "$path"
done
printf '%s\n' 'Staged hook checks passed'
