"""Exercise the model settings buttons in the isolated X11 GUI smoke session."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import time


def capture(x, y, width, height, path=None):
    display = os.environ["DISPLAY"]
    output = ["-f", "rawvideo", "-pix_fmt", "rgb24", "-"] if path is None else [str(path)]
    return subprocess.check_output(
        [
            "ffmpeg", "-y", "-loglevel", "error", "-f", "x11grab", "-draw_mouse", "0",
            "-framerate", "60", "-probesize", "32", "-video_size", f"{width}x{height}",
            "-i", f"{display}+{172 + x},{110 + y}", "-frames:v", "1", "-threads", "1",
            *output,
        ],
        timeout=5,
    )


def wait_for(read, matches, label):
    deadline = time.monotonic() + 4
    while time.monotonic() < deadline:
        value = read()
        if matches(value):
            return value
        time.sleep(0.05)  # wait: 輪詢
    raise AssertionError(label)


def pixel(frame, width, x, y):
    start = (y * width + x) * 3
    return frame[start:start + 3]


def notice_has_model(frame):
    # Compare the visible suffix of the current model and the last words of the notice.
    # Normalizing the text colors allows the same glyphs to be compared on either line.
    width = 802
    notice = bytes.fromhex("6b584e")
    hits = [
        divmod(match.start() // 3, width)
        for match in re.finditer(re.escape(notice), frame)
        if match.start() % 3 == 0
    ]
    if len(hits) < 12:
        return False
    last_y = hits[-1][0]
    first_x = min(x for y, x in hits if y > last_y - 18)
    green = frame[1::3]

    def suffix(left, right, bottom, threshold):
        points = [
            (x, y)
            for y in range(max(0, bottom - 18), bottom + 1)
            for x in range(left, right)
            if green[y * width + x] < threshold
        ]
        if not points:
            return set()
        rightmost = max(x for x, _ in points)
        lowest = max(y for x, y in points if rightmost - x < 29)
        return {(rightmost - x, lowest - y) for x, y in points if rightmost - x < 29}

    current = suffix(0, first_x - 4 if last_y < 34 else width, 32, 149)
    shown = suffix(first_x, width, min(last_y + 4, 53), 171)
    return bool(current and shown) and max(
        len({(x + dx, y + dy) for x, y in current} & shown)
        for dx in (-1, 0, 1)
        for dy in (-1, 0, 1)
    ) >= 0.6 * max(len(current), len(shown))


def wait_clipboard(expected, label):
    # The app copies asynchronously, and xclip exits nonzero while the clipboard is empty.
    wait_for(
        lambda: subprocess.run(["xclip", "-selection", "clipboard", "-o"],
                               stdout=subprocess.PIPE, timeout=3).stdout.decode(),
        lambda value: value == expected,
        label,
    )


def exercise(window, output, real):
    model = real or "mock-alt"
    expected_endpoint = ("http://127.0.0.1:8080/v1/chat/completions"
                         if real else os.environ["SUBTRANS_SMOKE_ENDPOINT"])

    def xdo(*args):
        subprocess.run(["xdotool", *(str(arg) for arg in args)], check=True, timeout=5)

    def click(x, y, *then):
        xdo("mousemove", "--window", window, x, y, "click", 1, *then)

    def check_editor(field_x, expected_current, choose):
        left = field_x - 35
        wait_for(
            lambda: capture(left, 330, 4, 42),
            lambda frame: bytes.fromhex("dacabd") in frame,
            "模型編輯器未顯示可用模型清單",
        )
        click(field_x, 180, "key", "ctrl+a", "ctrl+c")
        wait_clipboard(expected_endpoint, "編輯器未載入本機服務網址")
        click(field_x, 268, "key", "ctrl+a", "ctrl+c")
        wait_clipboard(expected_current, "編輯器的目前模型不符")
        if choose:
            xdo("key", "BackSpace")
            # 空欄按複製會保留剪貼簿內容，先用服務網址替換舊模型名稱。
            click(field_x, 180, "key", "ctrl+a", "ctrl+c")
            wait_clipboard(expected_endpoint, "未能清除剪貼簿中的舊模型名稱")
            click(field_x, 352)
            click(field_x, 268, "key", "ctrl+a", "ctrl+c")
            wait_clipboard(model, "清單選取未填入實際模型名稱")

    def resize(width, height):
        xdo("windowsize", "--sync", window, width, height)
        # --sync only waits for X11; clicks still hit the old layout until GPUI redraws the card.
        card = (width - 850) // 2
        wait_for(
            lambda: capture(card - 2, 342, 6, 1),
            lambda frame: pixel(frame, 6, 0, 0) == bytes.fromhex("faf3e7")
            and pixel(frame, 6, 5, 0) == bytes.fromhex("fffdf9"),
            f"{width}x{height} 設定頁未依新尺寸重畫",
        )

    xdo("windowfocus", "--sync", window)
    try:
        for width, height in ((1200, 760), (980, 660)):
            resize(width, height)
            left = (width - 850) // 2 + 24
            field_x = (width - 820) // 2 + 55
            label = f"{width}x{height}"
            # Center, each edge, and three near-corners in the painted button bounds.
            positions = ((0.5, 21), (0.03, 21), (0.97, 21), (0.5, 4),
                         (0.5, 37), (0.04, 4), (0.96, 4), (0.96, 37))
            for attempt, (fraction, dy) in enumerate(positions, 1):
                edit_x = left + int(168 * fraction)
                local_x = left + 176 + int(120 * fraction)
                y = 321 + dy
                click(edit_x, y)
                expected = "mock" if not real and width == 1200 and attempt == 1 else model
                check_editor(field_x, expected, choose=True)
                if attempt in (1, 8):
                    capture(0, 0, width, height, output / f"model-editor-{label}-{attempt}.png")
                xdo("key", "Escape")

                def model_row():
                    return capture(left, 339, 802, 82)

                wait_for(
                    model_row,
                    lambda frame: pixel(frame, 802, 4, 3) == bytes.fromhex("faf3e7")
                    and bytes.fromhex("6b584e") not in frame[802 * 3 * 34:],
                    f"{label} 第 {attempt} 次未回到沒有提示的設定頁",
                )
                click(local_x, y)
                wait_for(
                    model_row,
                    lambda frame: pixel(frame, 802, 4, 3) == bytes.fromhex("faf3e7")
                    and notice_has_model(frame[802 * 3 * 28:]),
                    f"{label} 第 {attempt} 次本機模型按鈕未顯示成功提示",
                )
                if attempt in (1, 8):
                    capture(0, 0, width, height, output / f"model-local-{label}-{attempt}.png")
                print(f"{label} {attempt}/8 設定 ({edit_x},{y})、本機 ({local_x},{y}) 通過", flush=True)

            # Verify the final click's model result, including saving and reopening in the real build.
            click(left + 84, 342)
            check_editor(field_x, model, choose=bool(real))
            xdo("key", "ctrl+Return" if real else "Escape")
            if real:
                wait_for(
                    lambda: capture(left, 342, 6, 1),
                    lambda frame: bytes.fromhex("faf3e7") in frame,
                    f"{label} 儲存後未回到設定頁",
                )
                click(left + 84, 342)
                check_editor(field_x, model, choose=False)
                capture(0, 0, width, height, output / f"model-reopened-{label}.png")
                xdo("key", "Escape")
        resize(1200, 760)
    except (AssertionError, subprocess.SubprocessError):
        capture(0, 0, width, height, output / f"model-buttons-failed-{label}.png")
        raise
    finally:
        xdo("windowsize", "--sync", window, 1200, 760)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("window")
    parser.add_argument("output", type=Path)
    parser.add_argument("--real", metavar="MODEL_ID")
    arguments = parser.parse_args()
    exercise(arguments.window, arguments.output, arguments.real)
