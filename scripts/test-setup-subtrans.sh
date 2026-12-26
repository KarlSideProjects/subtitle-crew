#!/usr/bin/env bash
set -euo pipefail
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
mkdir -p "$root/crew/scripts" "$root/llm-subtrans/envsubtrans/bin" "$root/bin" "$root/archive"/{PySubtrans,scripts,instructions,locales}
cp "$(dirname "$0")/setup-subtrans.sh" "$root/crew/scripts/"
touch "$root/archive/pyproject.toml"
cat > "$root/bin/git" <<'EOF'
#!/usr/bin/env bash
case "$3" in
    cat-file) exit 0 ;;
    archive) tar -C "${TEST_ROOT}/archive" -cf - PySubtrans scripts instructions pyproject.toml locales ;;
    *) exit 1 ;;
esac
EOF
cat > "$root/bin/uv" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
cat > "$root/llm-subtrans/envsubtrans/bin/python" <<'EOF'
#!/usr/bin/env bash
repo=$(cd "$(dirname "$0")/../.." && pwd)
if [[ -e "$repo/error" ]]; then echo 'ERROR: synthetic failure' >&2; fi
if [[ ! -e "$repo/missing" ]]; then echo 'INFO: Translation status: preview completed (no translation was requested)'; fi
EOF
chmod +x "$root/bin/git" "$root/bin/uv" "$root/llm-subtrans/envsubtrans/bin/python"
export TEST_ROOT="$root" XDG_DATA_HOME="$root/data" PATH="$root/bin:$PATH"
setup="$root/crew/scripts/setup-subtrans.sh"
link="$XDG_DATA_HOME/subtitle-crew/llm-subtrans/subtrans"
touch "$root/llm-subtrans/error"
if bash "$setup" > /dev/null 2>&1; then echo '報錯的預覽不應成功' >&2; exit 1; fi
[[ ! -e "$link" ]]
rm "$root/llm-subtrans/error"
touch "$root/llm-subtrans/missing"
if bash "$setup" > /dev/null 2>&1; then echo '缺少完成訊息的預覽不應成功' >&2; exit 1; fi
[[ ! -e "$link" ]]
rm "$root/llm-subtrans/missing"
bash "$setup" > /dev/null
[[ -x "$link" ]]
before=$(sha256sum "$link")
touch "$root/llm-subtrans/error"
if bash "$setup" > /dev/null 2>&1; then echo '報錯的預覽不應覆蓋安裝' >&2; exit 1; fi
[[ $(sha256sum "$link") == "$before" ]]
echo '安裝預覽合成驗收通過'
