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

# Claude Code only loads .claude/skills; reads of longer documents get cut off.
for skill in .agents/skills/*/; do
    link=".claude/skills/$(basename "$skill")"
    [[ $link/SKILL.md -ef $skill/SKILL.md ]] || { printf 'Claude Code 看不到技能，請建立連結 %s\n' "$link" >&2; exit 1; }
done
check_documents() {
    python3 - "$@" <<'PY'
import re
import sys
from pathlib import Path
from urllib.parse import unquote

LIMIT = 48 * 1024


def slug(heading):
    return "".join(c for c in heading.strip().lower().replace(" ", "-") if c.isalnum() or c in "-_")


def prose(path):
    return re.sub(r"^```.*?^```", "", path.read_text(), flags=re.M | re.S)


problems = []
for name in sys.argv[1:]:
    path = Path(name)
    if path.name != "README.md" and path.stat().st_size > LIMIT:
        problems.append(f"文件超過 {LIMIT // 1024} KB，請按主題拆開 {path}")
    for link in re.findall(r"\]\(([^)\s]+)\)", prose(path)):
        if re.match(r"[a-z]+:", link):
            continue
        target, _, anchor = unquote(link).partition("#")
        target = path.parent / target if target else path
        if not target.exists():
            problems.append(f"連結的檔案不存在 {path} → {link}")
        elif anchor and target.suffix == ".md":
            anchors = {slug(h) for h in re.findall(r"^#+ (.+)$", prose(target), re.M)}
            if slug(anchor) not in anchors:
                problems.append(f"連結的標題不存在 {path} → {link}")
sys.exit("\n".join(problems) or 0)
PY
}
mapfile -d '' documents < <(find README.md AGENTS.md docs .agents -name '*.md' -print0)
check_documents "${documents[@]}"

temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
printf '# 標題\n[壞連結](#不存在)\n' > "$temp/link.md"
python3 -c 'print("字" * 20000)' > "$temp/long.md"
for sample in link long; do
    if check_documents "$temp/$sample.md" 2>/dev/null; then echo "文件檢查未攔下反例 $sample" >&2; exit 1; fi
done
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
