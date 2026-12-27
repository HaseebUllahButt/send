"""Runs the real app in a private Sway desktop and moves the face with a real pointer.

    XDPW=/folder/with/xdg-desktop-portal-wlr SEND=target/release/send tests/desktop.sh python3 tests/check_desktop.py
"""

import json
import os
import subprocess
import sys
import time
from pathlib import Path

SEND = os.path.abspath(os.environ["SEND"])
OUT = os.environ.get("OUT")
WIDE, TALL = 1600, 900  # the private screen, in points
os.environ["SEND_FAKE"] = "camera,mic"
os.environ["SEND_FAKE_CAMERA"] = "videotestsrc is-live=true pattern=blue"
log = Path(os.environ["XDG_RUNTIME_DIR"], f"send-{os.environ['WAYLAND_DISPLAY']}.log")


def app(*words):
    try:
        out = subprocess.run([SEND, *words], capture_output=True, text=True, timeout=12)
    except subprocess.TimeoutExpired:
        print("NO ANSWER to", words, log.read_text()[-3000:], Path(os.environ["WORK"], "xdpw.log").read_text()[-600:], sep="\n")
        sys.exit(1)
    print(" ".join(words), "->", out.stdout.strip(), out.stderr.strip())
    assert out.returncode == 0, log.read_text()[-3000:]
    return out.stdout


def choose(**choices):
    if subprocess.run([SEND, "status"], capture_output=True).returncode == 0:
        app("quit")
        time.sleep(0.3)
    file = Path(os.environ["XDG_CONFIG_HOME"], "send/settings.json")
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(json.dumps({"countdown": 1, **choices}))


def stop():
    path = Path(app("stop").split("Saved: ")[1].splitlines()[0])
    if OUT:
        subprocess.run(["cp", str(path), OUT + f"/desktop-{path.stem[-6:]}.mp4"])
    return path


def frames(path, picture, size, *when):
    raw = subprocess.run(["ffmpeg", "-v", "error", *when, "-i", str(path), "-vf", picture, "-pix_fmt", "rgb24", "-f", "rawvideo", "-"],
                         capture_output=True).stdout
    return [raw[n:n + size] for n in range(0, len(raw), size)]


mouse = subprocess.Popen([os.environ["WORK"] + "/pointer"], stdin=subprocess.PIPE, text=True, bufsize=1)


def pointer(*lines):
    mouse.stdin.write("".join(line + "\n" for line in lines))


def faces(path, second):
    """Boxes of blue in the frame at this second: [(left, top, right, bottom)] in 480x270."""
    raw = frames(path, "scale=480:270", 480 * 270 * 3, "-ss", str(second))[0]
    blue = {(i // 3 % 480, i // 3 // 480) for i in range(0, len(raw), 3) if raw[i + 2] > 150 and raw[i] < 90}
    boxes = []
    while blue:
        heap, seen = [blue.pop()], []
        while heap:
            x, y = heap.pop()
            seen.append((x, y))
            for near in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)):
                if near in blue:
                    blue.remove(near)
                    heap.append(near)
        if len(seen) > 30:
            xs, ys = [p[0] for p in seen], [p[1] for p in seen]
            boxes.append((min(xs), min(ys), max(xs), max(ys)))
    return boxes


def moved_face():
    """The face is in the video once, where it was put, and a pause leaves no gap."""
    choose()
    app("start")
    time.sleep(1.2)
    # The bubble is 220 wide in the bottom right corner.
    pointer(f"set 1462 762 {WIDE} {TALL}", "press",
            *(f"set {1462 - 33 * n} {762 - 16 * n} {WIDE} {TALL}" for n in range(1, 21)), "release")
    time.sleep(1.2)
    app("pause")
    time.sleep(1.5)
    app("resume")
    time.sleep(1)
    path = stop()
    length = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(path)],
                                  capture_output=True, text=True).stdout)
    before, after, end = faces(path, 0.3), faces(path, length - 1), faces(path, length - 0.2)
    print("length", length, "before", before, "after", after, "end", end)
    assert 3 < length < 4.6, "the pause must not be in the video"
    assert len(before) == len(after) == len(end) == 1, "the face must be there exactly once"
    for box, wanted in ((before[0], (1462, 762)), (after[0], (802, 442)), (end[0], (802, 442))):
        found = ((box[0] + box[2]) / 2 / 480 * WIDE, (box[1] + box[3]) / 2 / 270 * TALL)
        assert abs(found[0] - wanted[0]) < 12 and abs(found[1] - wanted[1]) < 12, (found, wanted)


def middle_is_clear(rows, what):
    """The number is white and large. The empty desktop is black or grey."""
    white = [n for n, row in enumerate(rows) if max(row) > 190]
    assert rows and not white, f"the number is still there: {what}, pictures {white} of {len(rows)}"


def number_goes_away():
    """Without a camera nothing else is on the screen, and the last number must not stay there."""
    choose(camera="none")
    spot, size = "crop=180:180:(iw-180)/2:(ih-180)/2,scale=30:30:flags=area", 30 * 30 * 3
    pointer(f"set 40 40 {WIDE} {TALL}")

    def screen(what):
        file = os.environ["WORK"] + "/screen.png"
        subprocess.run(["grim", file], check=True)
        if OUT:
            subprocess.run(["cp", file, OUT + "/screen.png"])
        middle_is_clear(frames(file, spot, size), what)

    for again in ("rewind", "retry"):
        going = subprocess.Popen([SEND, "start"], stdout=subprocess.DEVNULL)
        time.sleep(0.7)
        file = os.environ["WORK"] + "/screen.png"
        subprocess.run(["grim", file], check=True)
        seen = max(frames(file, spot, size)[0]) > 190
        going.wait(12)
        assert seen, "the check must see the number while it counts"
        screen("the screen after the first count")
        time.sleep(1)
        app(again)
        app("wait")
        screen(f"the screen after {again}")
        time.sleep(0.8)
        middle_is_clear(frames(stop(), spot, size), f"the video with {again}")
        app("open")


moved_face()
number_goes_away()
print(log.read_text()[-1500:])
print("GOOD")
