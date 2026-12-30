"""Check both layouts against the crew atlases and verify animation."""
import os
import subprocess
import sys


def pixels(path, width, height, time=None, scale=True):
    command = ["ffmpeg", "-v", "error"]
    if time is not None:
        command += ["-ss", str(time)]
    command += ["-i", path, "-frames:v", "1"]
    if scale:
        command += ["-vf", f"scale={width}:{height}"]
    command += ["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]
    data = subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout
    if len(data) != width * height * 3:
        raise SystemExit(f"Incomplete capture: {path}")
    return data


def check_ready_spacing(path):
    width, height = (980, 660) if path.endswith("-small.png") else (1200, 760)
    data = pixels(path, width, height, scale=False)
    border, background = bytes((234, 217, 200)), bytes((250, 243, 231))
    for x in (100, 520):
        def pixel(y):
            offset = (y * width + x) * 3
            return data[offset:offset + 3]

        if pixel(63) != border:
            raise SystemExit(f"Top bar border not found in {path} at x={x}")
        y = 64
        while y < height and pixel(y) == background:
            y += 1
        if y - 64 < 8 or y == height or pixel(y) != border:
            raise SystemExit(f"Top bar/card spacing invalid in {path} at x={x}: {y - 64}px")


def scene(path, time=None):
    small = "-small." in path
    # Scale the left-card scene to the same 151 x 101 frame as the atlas.
    width, height, left = (520, 350, 21) if small else (504, 319, 17)
    data = pixels(path, width, height, time)
    return data, width, left, 50 if small else 41


def match_scene(path, expected, atlases):
    data, width, left, scene_top = scene(path)
    require_actor(path, data, width)

    def score(atlas, top, frame):
        x0, y0 = (frame % 6) * 151, (frame // 6) * 101
        difference = 0
        for y in range(3, 98, 6):
            for x in range(3, 148, 6):
                capture = ((top + y) * width + left + x) * 3
                reference = ((y0 + y) * 906 + x0 + x) * 3
                difference += sum(abs(data[capture + c] - atlas[reference + c]) for c in range(3))
        return difference / (16 * 25 * 3)

    # Allow for rounding when GPUI scales the scene.
    best, top = min((score(atlases[expected], y, frame), y)
                    for y in range(scene_top - 3, scene_top + 4) for frame in range(36))
    if best > 25:
        raise SystemExit(f"Crew scene does not match its stage in {path}: {best:.1f}")
    other = min(score(atlas, top, frame) for stage, atlas in atlases.items()
                if stage != expected for frame in range(36))
    if other + 0.5 < best:
        raise SystemExit(f"Wrong crew stage in {path}: {best:.1f} vs {other:.1f}")


def actor_bounds(path):
    return (202, 143, 84, 69) if "-small." in path else (192, 113, 67, 55)


def require_actor(path, data, width):
    # The left scene can finish loading before the progress card.
    x0, y0, w, h = actor_bounds(path)
    red = [data[(y * width + x) * 3] for y in range(y0, y0 + h) for x in range(x0, x0 + w)]
    if sum(value < 150 for value in red) < 60 or max(red) < 240:
        raise SystemExit(1 if sys.argv[1] == "--ready" else f"Missing progress card character in {path}")


stages = {"home": 1, "ready": 2, "glossary": 3, "working": 4,
          "reviewing": 5, "editing": 6, "verifying": 6, "review": 6, "done": 7}
if len(sys.argv) == 3 and sys.argv[1] == "--ready":
    data, width, left, top = scene(sys.argv[2])
    require_actor(sys.argv[2], data, width)
    colored = sum(max(pixel) - min(pixel) > 45 and min(pixel) < 210
                  for y in range(top, top + 101) for x in range(left, left + 151)
                  if (pixel := data[(y * width + x) * 3:(y * width + x) * 3 + 3]))
    raise SystemExit(0 if colored >= 1000 else 1)
images = [path for path in sys.argv[1:] if path.endswith(".png")]
videos = [path for path in sys.argv[1:] if path.endswith(".mp4")]
if not images or not videos or len(images) + len(videos) != len(sys.argv[1:]):
    raise SystemExit("Provide PNG screenshots and MP4 recordings")

atlases = {stage: pixels(f"assets/crew/{stage}.png", 906, 606) for stage in range(1, 8)}
for path in images:
    name = os.path.basename(path).removeprefix("journey-").removesuffix(".png").removesuffix("-small")
    if name not in stages:
        raise SystemExit(f"Unknown crew stage: {path}")
    if name == "ready":
        check_ready_spacing(path)
    match_scene(path, stages[name], atlases)

for path in videos:
    first, width, left, top = scene(path, .2)
    second, _, _, _ = scene(path, .8)
    # Ignore the text and controls to ensure the illustration itself moves.
    changed = sum(abs(first[(y * width + x) * 3 + c] - second[(y * width + x) * 3 + c]) > 18
                  for y in range(top, top + 90) for x in range(left, left + 150) for c in range(3))
    if changed < 300:
        raise SystemExit(f"Crew motion not detected in {path}: {changed=}")
    # Restrict this check to the large character, excluding counters and the relay strip.
    x0, y0, w, h = actor_bounds(path)
    actor_changed = sum(abs(first[i] - second[i]) > 35
                        for y in range(y0, y0 + h)
                        for i in range((y * width + x0) * 3, (y * width + x0 + w) * 3))
    if actor_changed < 60:
        raise SystemExit(f"Progress card character did not move in {path}: {actor_changed=}")
print(f"Crew matched in {len(images)} captures; motion detected in {len(videos)} recordings.")
