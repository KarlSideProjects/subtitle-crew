"""Check the seven production cards in a fresh X11 process at each size."""
import os
from pathlib import Path
import subprocess
import time

LIMIT = 8.0  # Includes GUI startup, decoding all seven sheets and a screen capture.
LOG = Path(os.environ["SMOKE_LOG"])


def actors(rgb, width):
    for i in range(7):
        x = i % 4 * 240 + 8
        y = i // 4 * 200 + 6
        # Red channel of the art only, excluding shadow, text and border.
        start = (y * width + x) * 3
        yield b"".join(rgb[p:p + 160 * 3:3]
                       for p in range(start, start + 128 * width * 3, width * 3))


def visible(frame):
    return frame.count(255) > 2000 and sum(value < 150 for value in frame) >= 200


def moved(first, later):
    return sum(abs(a - b) > 35 for a, b in zip(first, later)) >= 100


def capture(size, width, height, app, start):
    window = None
    while time.monotonic() - start < LIMIT:
        if app.poll() is not None:
            raise SystemExit(f"角色視窗提前關閉，請看 {LOG}/{size}.log")
        tree = subprocess.check_output(["xwininfo", "-root", "-tree"], text=True)
        window = next((line.split()[0] for line in tree.splitlines() if "1200x760" in line), None)
        if window:
            break
        time.sleep(.05)
    if not window:
        raise SystemExit("找不到角色視窗")
    subprocess.run(["xdotool", "windowsize", "--sync", window, str(width), str(height),
                    "windowmove", window, "0", "0", "mousemove", "950", "600"], check=True)
    geometry = subprocess.check_output(["xdotool", "getwindowgeometry", "--shell", window], text=True)
    if not {f"WIDTH={width}", f"HEIGHT={height}"} <= set(geometry.splitlines()):
        raise SystemExit(f"視窗未切換至 {size}")
    first = [None] * 7
    times = [None] * 7
    moving = set()
    while True:
        raw = subprocess.check_output(["ffmpeg", "-loglevel", "error", "-f", "x11grab",
            "-video_size", size, "-i", os.environ["DISPLAY"], "-frames:v", "1",
            "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
        elapsed = time.monotonic() - start
        if len(raw) != width * height * 3:
            raise SystemExit("角色截圖不完整")
        for i, frame in enumerate(actors(raw, width)):
            if not visible(frame):
                if first[i] is not None:
                    raise SystemExit(f"{size} 第 {i+1} 站角色消失")
            elif first[i] is None:
                first[i], times[i] = frame, elapsed
            elif moved(first[i], frame):
                moving.add(i)
        if (len(moving) == 7 and elapsed - max(times) >= .75) or elapsed > LIMIT + 3 or (elapsed > LIMIT and None in times):
            subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt",
                "rgb24", "-video_size", size, "-i", "-", "-frames:v", "1", str(LOG / f"{size}.png")],
                input=raw, check=True)
            check(times, moving, size)
            timing = " ".join(f"{t:.2f}" for t in times)
            print(size, "各站首次顯示秒數", timing)
            (LOG / f"{size}.txt").write_text(timing + "\n")
            return
        time.sleep(.12)


def check(times, moving, size):
    for i, delay in enumerate(times):
        if delay is None or delay > LIMIT:
            raise ValueError(f"{size} 第 {i+1} 站未在 {LIMIT} 秒內出現")
        if i not in moving:
            raise ValueError(f"{size} 第 {i+1} 站沒有動作")


def self_test():
    blank = bytes([255]) * (160 * 128)
    art = bytes(500) + blank[500:]
    if visible(bytes(len(blank))) or visible(blank) or not visible(art) or moved(art, art) or not moved(art, blank):
        raise AssertionError("角色像素判斷有誤")
    for i in range(7):
        for value in (None, LIMIT + .01, 1):
            times = [1] * 7
            times[i] = value
            try:
                check(times, set(range(7)) - ({i} if value == 1 else set()), "反例")
            except ValueError:
                continue
            raise AssertionError("未攔截空白、遲到或靜止的角色")


if __name__ == "__main__":
    self_test()
    for width, height in [(1200, 760), (980, 660)]:
        size = f"{width}x{height}"
        with (LOG / f"{size}.log").open("w") as log:
            start = time.monotonic()
            with subprocess.Popen([os.environ["SMOKE_APP"], "gui_tests::gui_smoke",
                    "--ignored", "--exact", "--nocapture"], stdout=log, stderr=log) as app:
                try:
                    capture(size, width, height, app, start)
                finally:
                    app.kill()
