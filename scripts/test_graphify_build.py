import base64
import hashlib
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from graphify_build import git, inline_vis, merge_extraction, save_ast_cache, sources


class GraphifyBuildTests(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def write(self, name, data=b""):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def test_sources_only_include_safe_git_worktree_files(self):
        git(self.root, "init", "-q")
        tracked = ["Cargo.lock", ".githooks/post-commit", "assets/logo.svg", "docs/舊標題.md"]
        for name in tracked + ["docs/私人驗收/cues.md", "scripts/.env.example"]:
            self.write(name)
            git(self.root, "add", "--", name)
        for name in (
            ".graphifyignore", "scripts/new.py", "docs/標題.md", "assets/cat/old.py",
            "docs/私人驗收/cues.py", "scripts/credentials.json", "scripts/secret.py",
            "scripts/subtitle.srt", "notes.md",
        ):
            self.write(name)
        (self.root / "scripts/link.py").symlink_to(self.root / "docs/標題.md")
        (self.root / "docs/舊標題.md").unlink()
        self.assertEqual(sources(self.root), sorted(tracked[:-1] + [
            ".graphifyignore", "scripts/new.py", "docs/標題.md",
        ]))

    def test_current_semantics_replace_stale_records_and_keep_manual_links(self):
        def node(identifier, path, origin):
            return dict(id=identifier, label=identifier, source_file=path, _origin=origin)

        def link(source, target, path, origin=None):
            edge = dict(source=source, target=target, source_file=path, relation="references")
            if origin is not None:
                edge["_origin"] = origin
            return edge

        kept = node("kept", "docs/current.md", "semantic")
        stale = node("stale", "docs/current.md", "semantic")
        target = node("target", "src/main.rs", "ast")
        automated = link("stale", "target", "docs/current.md", "semantic")
        removed_edge = link("kept", "target", "docs/current.md", "semantic")
        manual = link("target", "kept", "src/main.rs")
        unrelated = link("kept", "target", "private/data.md")
        ast = {"nodes": [target], "edges": []}
        cached = {"nodes": [kept], "edges": []}
        previous = {"nodes": [stale], "edges": [automated, removed_edge, manual, unrelated]}
        merged = merge_extraction(ast, cached, previous, {}, {"docs/current.md", "src/main.rs"}, self.root)
        self.assertEqual(merged["nodes"], [kept, target])
        self.assertEqual(merged["edges"], [manual])

    def test_vis_is_embedded_only_after_integrity_check(self):
        body = b"// vis\r\nfunction demo() { return '</script>'; }\n"
        digest = base64.b64encode(hashlib.sha384(body).digest())
        template = (
            b'<script src="https://unpkg.com/vis-network@9.1.6/standalone/umd/vis-network.min.js" '
            b'integrity="sha384-' + digest + b'" crossorigin="anonymous"></script>'
        )
        generated = self.write("graph.html", template)
        cached = self.write("vis-network.min.js", body)
        old_html = self.root / "old.html"
        inline_vis(generated, old_html, cached)
        expected = b"<script>\n" + body.replace(b"</script>", b"<\\/script>") + b"\n</script>"
        self.assertEqual(generated.read_bytes(), expected)
        old_html.write_bytes(expected)
        generated.write_bytes(template)
        cached.write_bytes(b"corrupt")
        inline_vis(generated, old_html, cached)
        self.assertEqual(generated.read_bytes(), expected)
        old_html.unlink()
        generated.write_bytes(template)
        with self.assertRaises(ValueError):
            inline_vis(generated, old_html, cached)
        self.assertEqual(generated.read_bytes(), template)

    def test_ast_cache_adds_entries_without_replacing_previous_ones(self):
        self.write("stage/v1/one.json", b"new one")
        self.write("stage/v1/two.json", b"new two")
        previous = self.write("cache/v1/one.json", b"old one")
        save_ast_cache(self.root / "stage", self.root / "cache")
        self.assertEqual(previous.read_bytes(), b"old one")
        self.assertEqual((previous.parent / "two.json").read_bytes(), b"new two")


if __name__ == "__main__":
    unittest.main()
