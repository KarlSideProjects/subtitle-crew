import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from preview_report import check_order, report, SIZES


def sample(size, anchors):
    lines = [f"PREVIEW_RECORD {size} start"]
    for anchor in anchors:
        rows = " ".join(f"{i}:0:{j*48}:360:40" for j, i in enumerate(range(anchor-3, anchor+1)))
        lines.append(f"PREVIEW_SMOKE layout {anchor} 0 0 0 360 184 {rows}")
    lines.extend([f"PREVIEW_RECORD {size} end", "PREVIEW_SMOKE collapsed",
                  "PREVIEW_SMOKE layout 44 0 0 0 360 184", "PREVIEW_SMOKE cancelling",
                  "PREVIEW_SMOKE cancelled", "PREVIEW_SMOKE layout 44 0 0 0 360 184",
                  f"PREVIEW_CANCEL {size} finished"])
    return "\n".join(lines) + "\n"


class PreviewReport(unittest.TestCase):
    def test_order(self):
        for anchors in ([4, 4], [4, 6], [5, 4]):
            with self.assertRaisesRegex(ValueError, "停滯"):
                check_order(sample("980x660", anchors), "980x660")
        log = sample("980x660", [4, 5])
        with self.assertRaisesRegex(ValueError, "前文"):
            check_order(log.replace("2:0:", "8:0:"), "980x660")
        with self.assertRaisesRegex(ValueError, "間隔"):
            check_order(log.replace(":48:360", ":40:360"), "980x660")
        with self.assertRaisesRegex(ValueError, "取消後"):
            check_order(log.replace("cancelled\nPREVIEW_SMOKE layout 44 0", "cancelled\nPREVIEW_SMOKE layout 44 1"), "980x660")
        with self.assertRaisesRegex(ValueError, "取消"):
            check_order(log.replace("finished", ""), "980x660")

    def test_mixed_runs(self):
        with TemporaryDirectory() as temp:
            for run in ("run.first", "run.second"):
                folder = Path(temp) / run / "gui-preview-smoke"
                folder.mkdir(parents=True)
                (folder / "journey.log").write_text("".join(sample(s, [4, 5]) for s in SIZES.values()))
                subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=s=16x16",
                                "-frames:v", "1", "-metadata", f"comment={run}", folder / "preview.mp4"],
                               check=True)
                for name in SIZES:
                    for ext in ("png", "gif"):
                        (folder / f"{name}.{ext}").write_bytes(run.encode())
                (folder / "preview-small.mp4").write_bytes((folder / "preview.mp4").read_bytes())
                report("seal", folder)
                report("verify", folder)
            (folder / "preview.gif").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "manifest"):
                report("verify", folder)
            (folder / "preview.mp4").write_bytes((Path(temp) / "run.first/gui-preview-smoke/preview.mp4").read_bytes())
            with self.assertRaisesRegex(ValueError, "其他輪次"):
                report("check", folder)


if __name__ == "__main__":
    unittest.main()
