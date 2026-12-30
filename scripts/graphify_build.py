"""Rebuild the local Graphify files in a caller-owned staging directory."""

import base64
from collections import Counter
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory


TEXT_SUFFIXES = {".cmd", ".css", ".html", ".js", ".json", ".lock", ".md", ".ps1", ".py", ".rc", ".rs", ".sh", ".svg", ".toml", ".yaml", ".yml"}
CONFIG_NAMES = {".gitignore", ".graphifyignore", ".graphifyrc", "LICENSE", "GPUI-LICENSE-APACHE", "Makefile"}
PRIVATE_DIRS = {".git", ".ssh", "credentials", "graphify-out", "private", "private-acceptance", "secrets", "target", "私人驗收"}
SOURCE_DIRS = {".agents", ".githooks", ".github", "docs", "examples", "scripts", "src", "tests"}
SECRET_NAME = re.compile(r"(?:^|[._-])(?:credential|passwd|password|secret|token)s?(?:$|[._-])|(?:^|[._-])(?:api|private)[_-]key(?:$|[._-])", re.I)
VIS_SCRIPT = re.compile(rb'<script src="https://unpkg\.com/vis-network@[^"\s]+/standalone/umd/vis-network\.min\.js"\s+integrity="(sha384-[A-Za-z0-9+/=]+)"\s+crossorigin="anonymous"></script>')


def git(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args])


def sources(root: Path) -> list[str]:
    """List safe working-tree inputs without opening them or following symlinks."""
    root = root.resolve()
    tracked = set(git(root, "ls-files", "-z", "--cached").split(b"\0"))
    untracked = set(git(root, "ls-files", "-z", "--others", "--exclude-standard").split(b"\0"))
    paths = []
    for name in tracked | untracked:
        if not name:
            continue
        relative = Path(os.fsdecode(name))
        parts = relative.parts
        if any(part.lower() in PRIVATE_DIRS or part.lower().startswith(".env") for part in parts):
            continue
        if SECRET_NAME.search(relative.stem):
            continue
        if relative.suffix.lower() not in TEXT_SUFFIXES and relative.name not in CONFIG_NAMES and parts[0] != ".githooks":
            continue
        if name not in tracked and parts[0] not in SOURCE_DIRS and relative not in {Path(".graphifyignore"), Path(".graphifyrc")}:
            continue
        if name not in tracked and relative.suffix.lower() in {".json", ".lock", ".svg"}:
            continue
        path = root / relative
        try:
            if path.resolve() == path and path.is_file():
                paths.append(relative.as_posix())
        except (OSError, RuntimeError):
            continue
    return sorted(paths)


def read_json(path, *, optional=False):
    if path.is_symlink():
        raise ValueError(f"圖譜檔案不可為符號連結：{path.name}")
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        if optional:
            return {}
        raise


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False), encoding="utf-8")


def inline_vis(path, old_html, local_js):
    html = path.read_bytes()
    script = VIS_SCRIPT.search(html)
    if script is None:
        if re.search(rb'<(?:script|link)\b[^>]*(?:src|href)\s*=\s*["\'](?:https?:)?//', html, re.I):
            raise ValueError("Graphify 網頁含未支援的外部程式資源")
        return
    body = b""
    if old_html.is_file() and not old_html.is_symlink():
        existing = re.search(rb'<script>\n(.*?)\n</script>', old_html.read_bytes(), re.S)
        if existing:
            body = existing[1].replace(b"<\\/script>", b"</script>")

    def verified(data):
        return b"sha384-" + base64.b64encode(hashlib.sha384(data).digest()) == script[1]

    if not verified(body) and local_js.is_file() and local_js.resolve() == local_js:
        body = local_js.read_bytes()
    if not verified(body):
        raise ValueError("找不到符合 Graphify 完整性校驗的本機 vis-network")
    offline = b"<script>\n" + body.replace(b"</script>", b"<\\/script>") + b"\n</script>"
    path.write_bytes(html[:script.start()] + offline + html[script.end():])


def source_key(row, root):
    source = row.get("source_file")
    if not source:
        return ""
    path = Path(source)
    if path.is_absolute():
        try:
            path = path.relative_to(root)
        except ValueError:
            return None
    return path.as_posix()


def edge_key(edge):
    return tuple(edge.get(key) for key in ("source", "target", "relation", "source_file", "source_location"))


def merge_extraction(ast, semantic, previous, saved_graph, source_paths, root):
    nodes = {}
    manual_edges = {}
    hyperedges = {}
    for data in (semantic, previous, saved_graph):
        for node in data.get("nodes", []):
            if data is not semantic and node.get("_origin") in {"ast", "semantic"}:
                continue
            source = source_key(node, root)
            if source in source_paths or source == "" and not node.get("external"):
                nodes.setdefault(node["id"], dict(node, source_file=source))
        for edge in data.get("edges", data.get("links", [])):
            if data is not semantic and edge.get("_origin") in {"ast", "semantic"}:
                continue
            source = source_key(edge, root)
            if source == "" or source in source_paths:
                edge = dict(edge, source_file=source)
                manual_edges.setdefault(edge_key(edge), edge)
        for edge in data.get("hyperedges", []):
            if data is not semantic and edge.get("_origin") in {"ast", "semantic"}:
                continue
            source = source_key(edge, root)
            if source == "" or source in source_paths:
                hyperedges.setdefault(edge["id"], dict(edge, source_file=source))
    nodes.update((node["id"], node) for node in ast["nodes"])
    return {"nodes": list(nodes.values()), "edges": ast["edges"] + list(manual_edges.values()), "hyperedges": list(hyperedges.values())}


def portable(value, snapshot, root):
    if isinstance(value, list):
        return [portable(item, snapshot, root) for item in value]
    if isinstance(value, dict):
        return {key: portable(item, snapshot, root) for key, item in value.items()}
    if isinstance(value, str) and (value == str(snapshot) or value.startswith(str(snapshot) + os.sep)):
        return str(root) + value[len(str(snapshot)):]
    return value


def save_ast_cache(staged, destination):
    if destination.resolve() != destination:
        return
    for src in staged.glob("*/*.json"):
        dst = destination / src.relative_to(staged)
        if dst.parent.resolve() != dst.parent:
            continue
        dst.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.link(src, dst)
        except FileExistsError:
            continue


def build(root: Path, out: Path) -> None:
    from graphify.analyze import god_nodes, suggest_questions, surprising_connections
    from graphify.build import build_from_json, finalize_raw_graph_endpoints
    from graphify.cluster import cluster, score_all
    from graphify.detect import detect, save_manifest
    from graphify.export import to_html, to_json
    from graphify.extract import extract
    from graphify.paths import GRAPHIFY_OUT
    from graphify.report import generate

    root, out = root.resolve(), out.resolve()
    previous = root / "graphify-out"
    if GRAPHIFY_OUT != "graphify-out" or previous.is_symlink():
        raise ValueError("Graphify 必須使用獨立的暫存輸出路徑")
    if out == previous or previous in out.parents or any(out.iterdir()):
        raise ValueError("Graphify 重建需要空白的暫存資料夾")
    semantic = read_json(previous / ".graphify_semantic.json", optional=True)
    saved_extract = read_json(previous / ".graphify_extract.json", optional=True)
    saved_graph = read_json(previous / "graph.json", optional=True)
    saved_manifest = read_json(previous / "manifest.json", optional=True)
    with TemporaryDirectory(dir=out) as work:
        work = Path(work)
        snapshot = work / root.name
        snapshot.mkdir()
        for name in sources(root):
            copy = snapshot / name
            copy.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(root / name, copy)
        # A snapshot keeps cross-file resolvers and Markdown traversal within the safe inputs.
        cache = previous / "cache" / "ast"
        staged_cache = work / GRAPHIFY_OUT / "cache" / "ast"
        if cache.is_dir() and cache.resolve() == cache:
            shutil.copytree(cache, staged_cache, ignore=lambda folder, entries: [e for e in entries if (Path(folder) / e).is_symlink()])
        detected = detect(snapshot, follow_symlinks=False, google_workspace=False, cache_root=work, gitignore=False)
        files = detected["files"]
        paths = [Path(name) for name in files["code"]]
        paths.extend(Path(name) for name in files["document"] if Path(name).suffix.lower() == ".md")
        ast = extract(sorted(paths), root=snapshot, cache_root=work, parallel=False)
        if ast["failed_sources"] or not ast["nodes"]:
            raise ValueError("Graphify AST 抽取未完整完成")

        # Preserve native semantic stamps only for unchanged bytes.
        all_files = {name for paths in files.values() for name in paths}
        source_paths = {Path(name).relative_to(snapshot).as_posix() for name in all_files}
        source_paths.update(name for name in ("LICENSE", "docs/GPUI-LICENSE-APACHE", "benchmarks/history.json", "scripts/cohere-model.json") if (snapshot / name).is_file())
        manifest = out / "manifest.json"
        write_json(manifest, {name: saved_manifest[name] for name in source_paths if name in saved_manifest})
        save_manifest(files, manifest_path=str(manifest), kind="ast", root=snapshot, scan_corpus=all_files, ast_empty=set(ast["skipped_sources"]))
        merged = merge_extraction(ast, semantic, saved_extract, saved_graph, source_paths, root)
        detected = portable(detected, snapshot, root)
        ast = portable(ast, snapshot, root)
        merged = portable(merged, snapshot, root)

        graph = build_from_json(deepcopy(merged), root=root, directed=False)
        communities = cluster(graph)
        labels = {}
        for group, ids in communities.items():
            name = Counter(Path(graph.nodes[node].get("source_file") or "").name for node in ids).most_common(1)[0][0]
            top = max(ids, key=lambda node: graph.degree(node))
            labels[group] = " · ".join(filter(None, (name, graph.nodes[top].get("label", top))))
        cohesion = score_all(graph, communities)
        gods = god_nodes(graph)
        surprises = surprising_connections(graph, communities)
        questions = suggest_questions(graph, communities, labels)
        revision = git(root, "rev-parse", "HEAD").decode().strip()
        if not to_json(graph, communities, str(out / "graph.json"), built_at_commit=revision, community_labels=labels):
            raise ValueError("Graphify 無法輸出 graph.json")
        html = out / "graph.html"
        if not to_html(graph, communities, str(html), community_labels=labels):
            raise ValueError("Graphify 無法輸出 graph.html")
        inline_vis(html, previous / "graph.html", root / "target/graphify/vis-network.min.js")
        report = generate(graph, communities, cohesion, labels, gods, surprises, detected, {"input": 0, "output": 0}, str(root), suggested_questions=questions, built_at_commit=revision)
        report += "\n## 圖譜範圍\n\n本機重建更新程式結構與 Markdown 標題。既有文件語意沿用快取，文件內容變更後需要重新驗證。圖示中的同一對端點可代表多種關係，原始關係見 `.graphify_extract.json`。\n"
        (out / "GRAPH_REPORT.md").write_text(report, encoding="utf-8")
        finalize_raw_graph_endpoints(merged)
        write_json(out / ".graphify_ast.json", ast)
        write_json(out / ".graphify_extract.json", merged)
        write_json(out / ".graphify_detect.json", detected)
        write_json(out / ".graphify_labels.json", labels)
        write_json(out / ".graphify_analysis.json", dict(communities=communities, cohesion=cohesion, gods=gods, surprises=surprises, questions=questions))
        try:
            save_ast_cache(staged_cache, cache)
        except OSError as exc:
            print(f"Graphify 無法保存可重建的 AST 快取（{exc.strerror}）", file=sys.stderr)
