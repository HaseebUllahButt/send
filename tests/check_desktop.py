"""Runs the real app in a private Sway desktop and drags the face with a real pointer.

    XDPW=/folder/with/xdg-desktop-portal-wlr tests/desktop.sh python3 tests/check_desktop.py
"""

import os
import subprocess
import sys
import time
from pathlib import Path

os.environ["DEMO_RECORDER_FAKE"] = "camera,mic"
os.environ["DEMO_RECORDER_FAKE_CAMERA"] = "videotestsrc is-live=true pattern=red"


def app(*words):
    try:
        out = subprocess.run([sys.executable, "-m", "demo_recorder", *words], capture_output=True, text=True, timeout=12)
    except subprocess.TimeoutExpired:
        for job in Path("/proc").glob("[0-9]*"):
            try:
                mine = os.environ["WORK"].encode() in (job / "environ").read_bytes()
                if mine and b"--app" in (job / "cmdline").read_bytes():
                    os.kill(int(job.name), 10)
            except OSError:
                pass
        time.sleep(0.5)
        print("NO ANSWER to", words)
        print(open(os.environ["XDG_RUNTIME_DIR"] + "/demo-recorder.log").read()[-6000:])
        print(open(os.environ["WORK"] + "/xdpw.log").read()[-600:])
        sys.exit(1)
    print(" ".join(words), "->", out.stdout.strip().replace("\n", " | "), out.stderr.strip())
    assert out.returncode == 0, out.stdout
    return out.stdout


mouse = subprocess.Popen([os.environ["WORK"] + "/pointer"], stdin=subprocess.PIPE, text=True, bufsize=1)


def pointer(*lines):
    mouse.stdin.write("".join(line + "\n" for line in lines))


def faces(path, second):
    """Boxes of red in the frame at this second: [(left, top, right, bottom)] in 480x270."""
    raw = subprocess.run(["ffmpeg", "-v", "error", "-ss", str(second), "-i", str(path), "-frames:v", "1", "-vf",
                          "scale=480:270", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"], capture_output=True).stdout
    red = {(i // 3 % 480, i // 3 // 480) for i in range(0, len(raw), 3) if raw[i] > 150 and raw[i + 1] < 90}
    boxes = []
    while red:
        heap, seen = [red.pop()], []
        while heap:
            x, y = heap.pop()
            seen.append((x, y))
            for near in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)):
                if near in red:
                    red.remove(near)
                    heap.append(near)
        if len(seen) > 30:
            xs, ys = [p[0] for p in seen], [p[1] for p in seen]
            boxes.append((min(xs), min(ys), max(xs), max(ys)))
    return boxes


app("start")
time.sleep(1.5)
# The screen is 1600 by 900 here. The bubble is 220 wide in the bottom right corner.
pointer("set 1462 762 1600 900", "press",
        *(f"set {1462 - 33 * n} {762 - 16 * n} 1600 900" for n in range(1, 21)), "release")
time.sleep(1.2)
app("pause")
time.sleep(1.5)
app("resume")
time.sleep(1)
said = app("stop")
path = Path(said.split("Saved: ")[1].splitlines()[0])
length = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(path)],
                              capture_output=True, text=True).stdout)
before, after, end = faces(path, 0.5), faces(path, length - 1.6), faces(path, length - 0.2)
if os.environ.get("OUT"):
    subprocess.run(["cp", str(path), os.environ["OUT"] + "/desktop.mp4"])
print("length", length, "before", before, "after", after, "end", end)
assert len(before) == len(after) == len(end) == 1, "the face must be there exactly once"
middle = lambda box: ((box[0] + box[2]) / 2 / 480 * 1600, (box[1] + box[3]) / 2 / 270 * 900)  # noqa: E731
for found, wanted in ((middle(before[0]), (1462, 762)), (middle(after[0]), (802, 442)), (middle(end[0]), (802, 442))):
    assert abs(found[0] - wanted[0]) < 12 and abs(found[1] - wanted[1]) < 12, (found, wanted)
print(open(os.environ["XDG_RUNTIME_DIR"] + "/demo-recorder.log").read()[-1500:])
print("GOOD")
