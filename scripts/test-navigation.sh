#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
python3 - "${1:-.agents/skills/subtitle-crew-dev/SKILL.md}" <<'PY'
import re
import sys
from pathlib import Path

skill = Path(sys.argv[1]).read_text()
heading = "## 發佈與功能導覽"
section = skill.split(heading + "\n", 1)[1].split("\n## ", 1)[0]
rows = [line for line in section.splitlines() if line.startswith("|")]
entries = [entry for row in rows for entry in re.findall(r"`([^`]+)`", row)]
assert entries, "導覽沒有可驗證的路徑"
for entry in entries:
    path, _, symbol = entry.partition("#")
    source = Path(path)
    if not source.is_file():
        sys.exit(f"導覽引用的檔案不存在 {path}")
    if symbol and not re.search(rf"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:fn|struct)\s+{re.escape(symbol)}\b", source.read_text(), re.M):
        sys.exit(f"導覽引用的符號不存在 {entry}")
print("開發導覽路徑與符號通過")
PY

temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
mkdir -p "$temp/scripts" "$temp/bin"
cp scripts/update-code-index.sh "$temp/scripts/"
cat >"$temp/bin/codebase-memory-mcp" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
case "$2" in
    index_status) printf '{"root_path":"%s"}\n' "$INDEX_ROOT" ;;
    index_repository) touch indexed ;;
    check_index_coverage)
        if [[ -f indexed ]]; then
            printf '{"paths":[{"content_verified":true}]}\n'
        else
            printf '{"paths":[{"content_verified":false}]}\n'
        fi
        ;;
    search_graph)
        if [[ -f indexed ]]; then
            printf '{"groups":[{"file":"src/video.rs","rows":[["audio_command"]]}]}\n'
        else
            printf '{"groups":[]}\n'
        fi
        ;;
    *) exit 2 ;;
esac
STUB
chmod +x "$temp/bin/codebase-memory-mcp"

export PATH="$temp/bin:$PATH"
if INDEX_ROOT="$temp/other" "$temp/scripts/update-code-index.sh"; then
    echo '錯誤根目錄的索引竟然允許更新' >&2
    exit 1
fi
[[ ! -e "$temp/indexed" ]]
if INDEX_ROOT="$temp" "$temp/scripts/update-code-index.sh" --check; then
    echo '來源過期且缺少 audio_command 的索引竟然通過' >&2
    exit 1
fi
INDEX_ROOT="$temp" "$temp/scripts/update-code-index.sh"
INDEX_ROOT="$temp" "$temp/scripts/update-code-index.sh" --check
