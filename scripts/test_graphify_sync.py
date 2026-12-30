"""Synthetic git tree, no model, network or Graphify installation."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import graphify_sync as graph


class Sync(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.git("init", "-q")
        for path in ("src", "target", "docs", "assets/crew", "private"):
            (self.root / path).mkdir(parents=True)
        self.out = self.root / "graphify-out"
        self.src = self.root / "src/gui_demo.rs"
        self.src.write_text('fn a() { call(); }\n.child("原文")\n')
        self.git("add", "src")
        mock = patch.object(graph, "rebuild", side_effect=self.build)
        self.builds = mock.start()
        self.addCleanup(mock.stop)
        graph.sync(self.root)

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.root, check=True)

    def build(self, root, stage):
        (stage / "graph.json").write_text(json.dumps({
            "nodes": [{"id": "a"}, {"id": "b"}], "links": [{"source": "a", "target": "b"}]}))
        (stage / "graph.html").write_text("new vis.Network()")
        (stage / "GRAPH_REPORT.md").write_text("ok")

    def test_trivia_and_one_line_call(self):
        self.src.write_text('// 註解\n    fn a() { call(); }\n\n.child("譯文")\n')
        graph.sync(self.root)
        self.assertEqual(self.builds.call_count, 1)
        self.src.write_text(self.src.read_text().replace("call()", "other()"))
        graph.sync(self.root)
        graph.sync(self.root)
        self.assertEqual(self.builds.call_count, 2)
        graph.sync(self.root, force=True)
        self.assertEqual(self.builds.call_count, 3)

    def test_batch_and_deleted_sources(self):
        for i in range(10):
            (self.root / f"src/new{i}.rs").write_text("fn x() {}")
        graph.sync(self.root)
        self.assertEqual(self.builds.call_count, 2)
        self.src.unlink()
        graph.sync(self.root)
        self.assertEqual(self.builds.call_count, 3)

    def test_retry_and_race(self):
        state = self.out / ".sync-state.json"
        old = state.read_bytes()
        self.src.write_text("fn changed() {}")
        def broken(root, stage):
            self.build(root, stage)
            (stage / "graph.json").write_text('{"nodes": [], "links": []}')
        self.builds.side_effect = broken
        with self.assertRaises(ValueError):
            graph.sync(self.root)
        def race(root, stage):
            self.build(root, stage)
            self.src.write_text("fn later() {}")
        self.builds.side_effect = race
        with self.assertRaises(RuntimeError):
            graph.sync(self.root)
        self.assertEqual(state.read_bytes(), old)
        graph.validate(self.out)
        self.builds.side_effect = self.build
        graph.sync(self.root)
        self.assertNotEqual(state.read_bytes(), old)

    def test_semantics_and_private(self):
        for p in ("private/secret.md", "src/.env.rs", "src/movie.srt"):
            (self.root / p).write_text("ignored")
        graph.sync(self.root)
        self.assertEqual(self.builds.call_count, 1)
        paths = ["docs/test.md", "assets/crew/test.svg"]
        for p in paths:
            (self.root / p).write_text("synthetic")
        self.git("add", *paths)
        with self.assertRaises(ValueError):
            graph.sync(self.root, reviewed=True)
        graph.sync(self.root)
        def pending():
            return json.loads((self.out / ".sync-state.json").read_text())["pending"]
        self.assertEqual(pending(), sorted(paths))
        graph.sync(self.root, reviewed=True)
        self.assertEqual(pending(), [])

    def test_publish_rollback(self):
        stage = self.root / "stage"
        stage.mkdir()
        (stage / "graph.html").write_text("partial")
        (stage / "graph.json").write_text("partial")
        original = Path.replace
        def fail(path, dst):
            if path == stage / "graph.json":
                raise OSError("test")
            return original(path, dst)
        with patch.object(Path, "replace", fail), self.assertRaises(OSError):
            graph.publish(stage, self.out)
        graph.validate(self.out)

    def test_debounce(self):
        self.git("config", "subtitlecrew.graphify", "true")
        marker = self.root / "target/graphify.request"
        marker.touch()
        start = marker.stat().st_mtime
        def event(seconds):
            if seconds == 30:
                import os
                os.utime(marker, (start + 5, start + 5))
        with patch.object(graph, "ROOT", self.root), patch("sys.argv", ["sync", "--wait"]), \
                patch("time.time", side_effect=[start, start + 30, start + 35]), \
                patch("time.sleep", side_effect=event) as sleep:
            graph.main()
        self.assertEqual([c.args[0] for c in sleep.call_args_list], [30, 5])
        self.assertEqual(self.builds.call_count, 1)

    def test_real_hooks(self):
        shutil.copytree(graph.ROOT / ".githooks", self.root / ".githooks")
        (self.root / "scripts").mkdir()
        (self.root / "scripts/graphify_sync.py").write_text(
            'import sys\nassert sys.argv[1:] == ["--hook"]\nopen("events", "a").write("x")')
        self.git("config", "core.hooksPath", ".githooks")
        self.git("hook", "run", "post-merge", "--", "0")
        self.assertFalse((self.root / "events").exists())
        self.git("config", "subtitlecrew.graphify", "true")
        for event, args in (("post-checkout", ["a", "b", "0"]), ("post-checkout", ["a", "b", "1"]),
                            ("post-merge", ["0"]), ("post-rewrite", ["rebase"])):
            self.git("hook", "run", event, "--", *args)
        self.assertEqual((self.root / "events").read_text(), "xxx")


if __name__ == "__main__":
    unittest.main()
