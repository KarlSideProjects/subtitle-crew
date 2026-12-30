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
mkdir -p src
printf 'pub mod hybrid;\n' > src/lib.rs
git add src/lib.rs
if ./.githooks/pre-commit >/dev/null 2>&1; then echo 'Missing staged module accepted' >&2; exit 1; fi
printf 'pub fn example() {}\n' > src/hybrid.rs
git add src/hybrid.rs
if ./.githooks/pre-commit >/dev/null 2>&1; then echo 'Missing hybrid setup accepted' >&2; exit 1; fi
printf '#!/bin/bash\ntrue\n' > scripts/setup-subtrans.sh
git add scripts/setup-subtrans.sh
./.githooks/pre-commit
git commit -qm 'Synthetic hybrid'
git rm -q scripts/setup-subtrans.sh
if ./.githooks/pre-commit >/dev/null 2>&1; then echo 'Deleted hybrid setup accepted' >&2; exit 1; fi
git reset -q HEAD -- scripts/setup-subtrans.sh
git checkout -- scripts/setup-subtrans.sh
printf '#!/bin/bash\n./scripts/gui-hybrid-smoke.sh\n' > scripts/check.sh
git add scripts/check.sh
if ./.githooks/pre-commit >/dev/null 2>&1; then echo 'Missing staged smoke script accepted' >&2; exit 1; fi
printf '#!/bin/bash\ntrue\n' > scripts/gui-hybrid-smoke.sh
git add scripts/gui-hybrid-smoke.sh
rm scripts/gui-hybrid-smoke.sh
./.githooks/pre-commit
git reset -q HEAD -- scripts/check.sh scripts/gui-hybrid-smoke.sh
cp "$root/scripts/check.sh" scripts/check.sh
printf 'pub mod missing;\n' > src/main.rs
git add src/main.rs
printf 'pub fn example() {}\n' > src/missing.rs
if ./.githooks/pre-commit >/dev/null 2>&1; then echo 'Unstaged module accepted' >&2; exit 1; fi
git reset -q HEAD -- src/main.rs
mkdir -p src/nested assets/crew
asset=assets/crew/test-thumbnail-with-a-long-name-to-keep-the-macro-on-separate-lines.png
cat > src/nested/thumbnail.rs <<'RS'
// include_bytes!("missing-comment.png")
pub const EXAMPLE: &str = r#"include_bytes!("missing-literal.png")"#;
pub const THUMBNAIL: &[u8] = include_bytes!(
    "../../assets/crew/test-thumbnail-with-a-long-name-to-keep-the-macro-on-separate-lines.png",
);
RS
printf 'synthetic thumbnail\n' > "$asset"
git add src/nested/thumbnail.rs
check_missing_thumbnail() {
    if ./.githooks/pre-commit >"$tmp/hook.log" 2>&1 ||
        ! grep -Fq "src/nested/thumbnail.rs：缺少 include_bytes! 引用的 $asset" "$tmp/hook.log"; then
        cat "$tmp/hook.log" >&2
        echo 'Missing staged thumbnail was not reported' >&2
        exit 1
    fi
}
check_missing_thumbnail
git add -N "$asset"
check_missing_thumbnail
git add "$asset"
mv "$asset" "$tmp/thumbnail.png"
./.githooks/pre-commit
mv "$tmp/thumbnail.png" "$asset"
git commit -qm 'Synthetic thumbnail'
git rm --cached -q "$asset"
check_missing_thumbnail
git reset -q HEAD -- "$asset"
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
