"""Check the two captured layouts during a simulated fourth-station review."""

import argparse
from contextlib import closing
from pathlib import Path
import subprocess


BORDER = (234, 217, 200)
BADGES = [(23, 107, 85)] * 3 + [(173, 69, 42)] + [(113, 89, 75)] * 3
CHECK_FILL = (242, 251, 246)
CHECK_EDGE = (147, 201, 182)


class PreviewError(Exception):
    pass


def require(condition, message):
    if not condition:
        raise PreviewError(message)


def near(pixel, color, tolerance=8):
    return all(abs(value - expected) <= tolerance for value, expected in zip(pixel, color))


class Frame:
    def __init__(self, data, width, height):
        self.data = data
        self.width = width
        self.height = height

    def pixel(self, x, y):
        start = (y * self.width + x) * 3
        return self.data[start:start + 3]


def frames(path, width, height, count):
    info = subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=width,height,r_frame_rate,avg_frame_rate", "-of", "csv=p=0", str(path),
    ], text=True).strip().split(",")
    require(info[:2] == [str(width), str(height)], f"尺寸不符：{info[:2]}")
    require(count == 1 or info[2:] == ["15/1", "15/1"], f"錄影幀率須為 15 fps：{info[2:]}")
    command = [
        "ffmpeg", "-v", "error", "-i", str(path), "-map", "0:v:0", "-fps_mode", "passthrough",
        "-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-",
    ]
    with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as decoder:
        try:
            for _ in range(count):
                data = decoder.stdout.read(width * height * 3)
                require(len(data) == width * height * 3, f"畫面不足 {count} 格")
                yield Frame(data, width, height)
            require(not decoder.stdout.read(1) and decoder.wait() == 0, f"須恰有 {count} 格完整畫面")
        finally:
            if decoder.poll() is None:
                decoder.terminate()


def relay(frame):
    left, width = (449, 710) if frame.width == 1200 else (374, 565)
    positions = []
    for station, color in enumerate(BADGES):
        center = round(left + (station + .5) * width / 7)
        x = center - 21
        badge = [(u, v) for v in range(159, 186) for u in range(x - 9, x + 10)
                 if near(frame.pixel(u, v), color)]
        require(len(badge) >= 95, f"第 {station + 1} 站號碼底色缺失")
        bx, by = zip(*badge)
        y = (min(by) + max(by)) / 2
        digit = sum(min(frame.pixel(u, v)) >= 215 for v in range(int(y) - 6, int(y) + 7)
                    for u in range(x - 4, x + 5))
        require(digit >= 7, f"第 {station + 1} 站號碼筆畫缺失")
        positions.append((min(bx), max(bx), min(by), max(by)))

        mark = [(u, v) for v in range(194, 211) for u in range(center + 22, center + 38)
                if near(frame.pixel(u, v), CHECK_FILL) and frame.pixel(u, v)[0] < 248]
        if station >= 3:
            require(len(mark) < 30, f"第 {station + 1} 站出現完成勾")
            continue
        require(len(mark) >= 36, f"第 {station + 1} 站缺少完成勾底")
        edge = [u for v in range(194, 211) for u in range(center + 21, center + 38)
                if near(frame.pixel(u, v), CHECK_EDGE, 15)]
        tick = [(u, v) for v in range(197, 208) for u in range(center + 25, center + 35)
                if (p := frame.pixel(u, v))[0] < 145 and p[1] > p[0] + 30]
        require(len(tick) >= 8 and len({u for u, _ in tick}) >= 4
                and len({v for _, v in tick}) >= 5, f"第 {station + 1} 站勾的筆畫不完整")
        actor = [u for v in range(192, 210) for u in range(center - 16, center + 22)
                 if max(frame.pixel(u, v)) < 160]
        require(edge and actor and min(edge) - max(actor) >= 3, f"第 {station + 1} 站勾與角色缺少留白")
    return positions


def number_motion(positions):
    for station, samples in enumerate(zip(*positions)):
        xs = {(left, right) for left, right, _, _ in samples}
        heights = [top for _, _, top, _ in samples]
        spread = max(heights) - min(heights)
        if station == 3:
            require(len(xs) == 1 and 3 <= spread <= 6, f"第 4 站號碼上下位移異常：{spread}px")
        else:
            require(len(set(samples)) == 1, f"第 {station + 1} 站號碼移動")


def dark(pixel):
    return max(pixel) < 200


def button(frame, expected=None):
    right = 398 if frame.width == 1200 else 323
    samples = range(56, right - 12, 10)

    def horizontal(y):
        return all(near(frame.pixel(x, y), BORDER) for x in samples)

    if expected is None:
        rows = [y for y in range(380, frame.height - 140) if horizontal(y)]
        candidates = [y for y in rows if y + 43 in rows]
        require(len(candidates) == 1, "找不到完整的取消任務按鈕外框")
        expected = candidates[0]
    require(horizontal(expected) and horizontal(expected + 43)
            and all(near(frame.pixel(x, y), BORDER) for x in (41, right)
                    for y in range(expected + 10, expected + 34)),
            "取消任務按鈕外框被遮擋")
    require(sum(dark(frame.pixel(x, y)) for x in range(56, 131)
                for y in range(expected + 8, expected + 35)) >= 75,
            "取消任務按鈕文字缺失")
    return expected


def button_interior(frame, top):
    right = 394 if frame.width == 1200 else 319
    return b"".join(frame.data[(y * frame.width + 46) * 3:(y * frame.width + right) * 3]
                    for y in range(top + 6, top + 38))


def lines(frame, button_top):
    # The synthetic capture uses subtitles short enough for one visible row per language.
    compact = frame.height == 660
    label_end, body_start = (73, 81) if compact else (77, 85)
    start = button_top + 75
    end = start + (140 if compact else 184)
    spans = []
    for y in range(start, end):
        label = [frame.pixel(x, y) for x in range(49, label_end)]
        ink = [p for p in label if dark(p)]
        if len(ink) < 2:
            continue
        green = sum(p[1] > p[0] + 12 for p in ink)
        if spans and y - spans[-1][1] <= 2:
            spans[-1][1] = y
            spans[-1][2] += green
            spans[-1][3] += len(ink)
        else:
            spans.append([y, y, green, len(ink)])
    result = []
    for top, bottom, green, ink in spans:
        if bottom - top < (7 if compact else 9):
            continue
        body = 0
        for y in range(top, bottom + 1):
            for x in range(body_start, body_start + 100):
                if dark(frame.pixel(x, y)):
                    body |= 1 << ((y - top) * 100 + x - body_start)
        if body.bit_count() >= 30:
            result.append((top, bottom, green * 3 > ink, body))
    return result


def spacing(frame, lines_found):
    require(len(lines_found) == 8, f"靜止畫面須有 4 組完整雙語，目前有 {len(lines_found)} 列")
    compact = frame.height == 660
    step, pair = (36, 14) if compact else (48, 18)
    first = lines_found[0][0]
    for index, (top, bottom, translated, _) in enumerate(lines_found):
        require(translated == (index % 2 == 1), f"第 {index // 2 + 1} 組雙語標籤順序異常")
        expected = first + index // 2 * step + index % 2 * pair
        require(abs(top - expected) <= 2, f"第 {index // 2 + 1} 組雙語間距異常")
        if index % 2 == 1 and index + 1 < len(lines_found):
            next_top = lines_found[index + 1][0]
            require(next_top - bottom >= (8 if compact else 12),
                    f"第 {index // 2 + 1} 組與下一組沒有足夠留白")
            require(not any(dark(frame.pixel(x, y)) for y in range(bottom + 3, next_top - 2)
                            for x in range(49, 316 if compact else 391)),
                    f"第 {index // 2 + 1} 組與下一組之間出現文字或遮擋")


def upward(previous, current, step):
    # Compare the vertical positions of rows with the same language and visible text.
    offsets = []
    for old_y, _, old_language, old_body in previous:
        for new_y, _, new_language, new_body in current:
            distance = old_y - new_y
            if old_language != new_language or not 2 <= distance < step / 2:
                continue
            # Subpixel placement can move the detected top edge by one pixel.
            for a, b in ((old_body, new_body), (old_body << 100, new_body),
                         (old_body, new_body << 100)):
                if (a ^ b).bit_count() <= (a | b).bit_count() / 3:
                    offsets.append((distance, old_language))
                    break
    for distance, _ in offsets:
        if {language for offset, language in offsets if abs(distance - offset) <= 2} == {False, True}:
            return distance
    return 0


def scroll_motion(shifts, step):
    require(sum(shift > 0 for shift in shifts) >= 3 and sum(shifts) >= step * .6,
            "未偵測到原文與譯文一起向上捲動")


def check(directory, suffix, width, height):
    path = directory / f"preview{suffix}.png"
    try:
        with closing(frames(path, width, height, 1)) as image:
            still, = image
        relay(still)
        expected = button(still)
        interior = button_interior(still, expected)
        spacing(still, lines(still, expected))
        path = path.with_suffix(".mp4")
        all_positions, shifts, previous = [], [], []
        step = 36 if width == 980 else 48
        with closing(frames(path, width, height, 45)) as recording:
            for index, frame in enumerate(recording):
                try:
                    all_positions.append(relay(frame))
                    button(frame, expected)
                    require(button_interior(frame, expected) == interior, "取消任務按鈕內部被遮擋")
                    current = lines(frame, expected)
                    shifts.append(upward(previous, current, step))
                    previous = current
                except PreviewError as error:
                    raise PreviewError(f"第 {index + 1} 格，{error}") from error
        number_motion(all_positions)
        scroll_motion(shifts, step)
    except (PreviewError, subprocess.CalledProcessError) as error:
        raise PreviewError(f"{path}：{error}") from error
    print(f"{width}×{height} 畫面通過，偵測到 {sum(shift > 0 for shift in shifts)} 格雙語上捲。")


def self_test():
    width, height, top = 1200, 760, 472
    background = (255, 253, 249)

    def fixture(bounce=0, inactive=0, check_gap=5, scroll=0, body_scroll=None):
        data = bytearray(bytes(background) * (width * height))

        def paint(x, y, w, h, color):
            for row in range(y, y + h):
                offset = (row * width + x) * 3
                data[offset:offset + w * 3] = bytes(color) * w

        for station, color in enumerate(BADGES):
            center = round(449 + (station + .5) * 710 / 7)
            y = 166 + (bounce if station == 3 else inactive)
            paint(center - 29, y, 17, 17, color)
            paint(center - 22, y + 3, 3, 10, background)
            if station < 3:
                paint(center + 11, 195, 12 - check_gap, 10, (76, 48, 36))
                paint(center + 22, 195, 15, 15, CHECK_EDGE)
                paint(center + 23, 196, 13, 13, CHECK_FILL)
                ink = (23, 107, 85)
                for x, y in ((28, 203), (29, 204), (30, 205), (31, 203), (32, 201)):
                    paint(center + x, y, 2, 2, ink)
        paint(41, top, 358, 44, BORDER)
        paint(42, top + 1, 356, 42, background)
        paint(58, top + 16, 45, 12, (67, 45, 38))
        for i in range(5):
            for line, color in enumerate(((128, 109, 98), (23, 107, 85))):
                y = top + 81 + 48 * i + 18 * line
                for x, w, shift in ((49, 20, scroll), (85, 65 - i * 10,
                                                       scroll if body_scroll is None else body_scroll)):
                    start, end = max(y - shift, top + 75), min(y - shift + 12, top + 259)
                    if start < end:
                        paint(x, start, w, end - start, color)
        return Frame(data, width, height), paint

    def rejects(test, *args):
        try:
            test(*args)
        except PreviewError:
            return
        raise AssertionError(f"反例未被攔截：{test.__name__}")

    still, paint = fixture()
    previous = lines(still, button(still))
    spacing(still, previous)
    positions = relay(still)
    number_motion([positions, relay(fixture(bounce=5)[0])])
    rejects(number_motion, [positions, positions])
    rejects(number_motion, [positions, relay(fixture(bounce=5, inactive=2)[0])])
    rejects(relay, fixture(check_gap=0)[0])
    paint(523, 195, 15, 15, background)
    rejects(relay, still)
    paint(101, top + 43, 40, 1, background)
    rejects(button, still, top)
    spacing_gap = previous.copy()
    y, end, language, body = previous[2]
    spacing_gap[2] = (y - 6, end - 6, language, body)
    rejects(spacing, still, spacing_gap)
    paint(91, previous[1][1] + 4, 50, 2, (67, 45, 38))
    rejects(spacing, still, previous)

    moving = [lines(fixture(scroll=offset)[0], top) for offset in (8, 16, 24, 32)]
    scroll_motion([upward(a, b, 48) for a, b in zip([previous, *moving], moving)], 48)
    frozen = [lines(fixture(scroll=offset, body_scroll=0)[0], top) for offset in (8, 16, 24, 32)]
    rejects(scroll_motion, [upward(a, b, 48) for a, b in zip([previous, *frozen], frozen)], 48)
    rejects(scroll_motion, [upward(previous, previous, 48)] * 45, 48)
    print("像素驗收反例通過。")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test == (args.directory is not None):
        parser.error("請指定擷取目錄或 --self-test")
    try:
        if args.self_test:
            self_test()
        else:
            check(args.directory, "", 1200, 760)
            check(args.directory, "-small", 980, 660)
    except (PreviewError, OSError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
