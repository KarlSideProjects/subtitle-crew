#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
[[ $# == 0 || ( $# == 1 && "$1" == --check ) ]] || exit 2

if ! command -v codebase-memory-mcp >/dev/null; then
    echo '未安裝 codebase-memory-mcp，略過索引更新。' >&2
    [[ ${1:-} != --check ]]
    exit
fi

root=$(pwd -P)
status_rc=0
status=$(codebase-memory-mcp cli index_status --project subtitle-crew --format json 2>/dev/null) || status_rc=$?
if ! python3 - "$root" "$status" "$status_rc" <<'PY'
import json
import pathlib
import sys

root, raw, status_rc = sys.argv[1:]
try:
    status = json.loads(raw)
    if status_rc == "0":
        assert pathlib.Path(status["root_path"]).resolve() == pathlib.Path(root)
    else:
        assert status["error"] == "project not found or not indexed"
except (ValueError, KeyError, TypeError, OSError, AssertionError):
    sys.exit("索引來源無法核對，保留既有索引。")
PY
then
    exit 1
fi

if [[ ${1:-} != --check ]]; then
    codebase-memory-mcp cli index_repository --repo-path "$root" --name subtitle-crew
fi
codebase-memory-mcp cli search_graph --project subtitle-crew --name-pattern '^audio_command$' --format json |
    python3 -c 'import json,sys; found=json.load(sys.stdin)["groups"]; sys.exit(0 if any(hit["file"] == "src/video.rs" and any(row[0] == "audio_command" for row in hit["rows"]) for hit in found) else "索引找不到 src/video.rs 的 audio_command，請更新索引。")'
codebase-memory-mcp cli check_index_coverage '{"project":"subtitle-crew","paths":["src/video.rs","src/asr.rs","src/gui_files.rs","src/gui_settings.rs","src/gui_edit.rs","src/model.rs","src/provider.rs"],"format":"json"}' |
    python3 -c 'import json,sys; paths=json.load(sys.stdin)["paths"]; sys.exit(0 if paths and all(row["content_verified"] for row in paths) else "導覽的程式碼已改動，請更新索引。")'
