#!/usr/bin/env bash
set -euo pipefail
repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../llm-subtrans" && pwd)"
data="${XDG_DATA_HOME:-${HOME}/.local/share}"
case "$data" in /*) ;; *) printf '%s\n' 'XDG_DATA_HOME 必須是絕對路徑。' >&2; exit 1;; esac
commit=84e99de6b300d7f3d14573b48b37ab43aa45231a
if ! git -C "$repo" cat-file -e "$commit^{commit}"; then
    printf '%s\n' '找不到已驗證的 llm-subtrans 1.9.0 版本 84e99de。' >&2
    exit 1
fi
base="$data/subtitle-crew/llm-subtrans"
install="$base/$commit"
mkdir -p "$base"
if [[ ! -d "$install" ]]; then
    tmp=$(mktemp -d "$base/.install.XXXXXXXX")
    trap 'rm -rf -- "$tmp"' EXIT
    git -C "$repo" archive "$commit" PySubtrans scripts instructions pyproject.toml locales | tar -x -C "$tmp"
    mkdir "$tmp/deps"
    uv pip install --python "$repo/envsubtrans/bin/python" --target "$tmp/deps" 'httpx2[socks]'
    mv "$tmp" "$install"
    trap - EXIT
fi
tmp=$(mktemp -d "$base/.check.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
{
    printf '%s\n' '#!/usr/bin/env bash' 'export PYTHON_DOTENV_DISABLED=true' 'export PYTHONDONTWRITEBYTECODE=1'
    printf 'export PYTHONPATH=%q\n' "$install/deps:$install"
    printf 'cd -- %q\n' "$install"
    printf 'exec %q %q "$@"\n' "$repo/envsubtrans/bin/python" "$install/scripts/llm-subtrans.py"
} > "$tmp/subtrans"
chmod 700 "$tmp/subtrans"
printf '1\n00:00:00,000 --> 00:00:01,000\nHello.\n\n' > "$tmp/input.srt"
if ! (cd "$tmp" && env -i HOME="$tmp" PATH=/usr/bin:/bin LANG=C.UTF-8 "$tmp/subtrans" "$tmp/input.srt" -o "$tmp/output.srt" -s http://127.0.0.1:8080 -e /v1/chat/completions --chat --systemmessages -m preview --temperature 0.2 -l 'Traditional Chinese (Taiwan)' --configpath "$tmp/config" --project --preview > "$tmp/preview.log" 2>&1) || ! grep -Fxq 'INFO: Translation status: preview completed (no translation was requested)' "$tmp/preview.log" || grep -Eq '^(ERROR:|Traceback \(most recent call last\):)' "$tmp/preview.log"; then
    printf '%s\n' '原版翻譯器預覽測試失敗。' >&2
    exit 1
fi
mv -f "$tmp/subtrans" "$install/subtrans"
ln -sfn "$commit/subtrans" "$base/subtrans"
printf '已安裝：%s\n' "$base/subtrans"
