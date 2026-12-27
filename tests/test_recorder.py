"""Checks the recorder core with made-up pictures and sound. No screen, camera or microphone is used.

    python3 -m unittest discover -s tests      (about 15 seconds)
"""

import json
import math
import os
import signal
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "linux"))
from demo_recorder import encoder  # noqa: E402
from demo_recorder.gst import Gst, now  # noqa: E402
from demo_recorder.recorder import Recorder, recover  # noqa: E402

SIZE = (640, 360)
RATE = 48000


def frame(level):
    return Gst.Buffer.new_wrapped(bytes([level]) * (SIZE[0] * SIZE[1]) + b"\x80" * (SIZE[0] * SIZE[1] // 2))


class Clapper:
    """A white flash and a beep together, each half second, on the shared clock."""

    dark, light = frame(16), frame(235)

    def __init__(self):
        self.recorder = None
        self.stopped = False
        threading.Thread(target=self.beep, daemon=True).start()

    @property
    def latest(self):
        return self.light if now() % 0.5 < 0.1 else self.dark

    def beep(self):
        step = RATE // 100
        at = math.ceil(now() * 100) / 100
        while not self.stopped:
            while now() < at + 0.03:
                time.sleep(0.002)
            if self.recorder:
                loud = [int(12000 * math.sin(2 * math.pi * 1000 * n / RATE)) if (at + n / RATE) % 0.5 < 0.1 else 0
                        for n in range(step)]
                self.recorder.add_sound(at, b"".join(struct.pack("<hh", v, v) for v in loud))
            at += 0.01


def probe(path):
    out = subprocess.run(["ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", str(path)],
                         capture_output=True, text=True, check=True).stdout
    data = json.loads(out)
    kinds = {s["codec_type"]: s for s in data["streams"]}
    return kinds["video"], kinds["audio"], data["format"]


def light_starts(path):
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", str(path), "-vf", "scale=1:1", "-pix_fmt", "gray", "-f",
                          "rawvideo", "-"], capture_output=True, check=True).stdout
    return [i / 30 for i in range(1, len(raw)) if raw[i] > 128 >= raw[i - 1]]


def sound_starts(path):
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", str(path), "-ac", "1", "-ar", "8000", "-f", "s16le", "-"],
                         capture_output=True, check=True).stdout
    values = struct.unpack(f"<{len(raw) // 2}h", raw)
    loud = [max(map(abs, values[i:i + 40])) > 3000 for i in range(0, len(values), 40)]  # 5 ms steps
    return [i * 0.005 for i in range(8, len(loud)) if loud[i] and not any(loud[i - 8:i])]


class Recording(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory(prefix="demo-recorder-test-")
        self.addCleanup(self.folder.cleanup)
        self.path = Path(self.folder.name) / "out.mp4"

    def record(self, hardware, script):
        clap = Clapper()
        recorder = Recorder(self.path, clap, SIZE, 30, hardware=hardware)
        clap.recorder = recorder
        recorder.start()
        script(recorder)
        recorder.stop()
        clap.stopped = True
        self.assertIsNone(recorder.failed)
        return recorder

    def in_step(self):
        lights, sounds = light_starts(self.path), sound_starts(self.path)
        self.assertGreater(len(lights), 4)
        for light in lights[1:-1]:
            nearest = min(sounds, key=lambda s: abs(s - light))
            self.assertLess(abs(nearest - light), 0.05, f"picture {light:.3f} s, sound {nearest:.3f} s")

    def test_pause_leaves_no_gap(self):
        def script(recorder):
            time.sleep(1.6)
            recorder.pause()
            time.sleep(1.27)
            recorder.resume()
            time.sleep(1.6)

        recorder = self.record(True, script)
        video, audio, whole = probe(self.path)
        self.assertEqual((video["codec_name"], audio["codec_name"]), ("h264", "aac"))
        self.assertEqual((video["width"], video["height"]), SIZE)
        self.assertAlmostEqual(recorder.elapsed, 3.2, delta=0.1)
        self.assertAlmostEqual(float(video["duration"]), recorder.elapsed, delta=0.05)
        self.assertAlmostEqual(float(audio["duration"]), recorder.elapsed, delta=0.1)
        self.in_step()

    def test_software_encoder(self):
        self.record(False, lambda recorder: time.sleep(3))
        self.assertAlmostEqual(float(probe(self.path)[0]["duration"]), 3, delta=0.1)
        self.in_step()

    def test_crash_keeps_the_video(self):
        code = f"""
import sys, time; sys.path[:0] = [{str(ROOT / 'linux')!r}, {str(ROOT / 'tests')!r}]
from test_recorder import *
clap = Clapper(); clap.recorder = Recorder({str(self.path)!r}, clap, SIZE, 30); clap.recorder.start(); time.sleep(20)
"""
        job = subprocess.Popen([sys.executable, "-c", code])
        time.sleep(5)
        job.send_signal(signal.SIGKILL)
        job.wait()
        part = next(Path(self.folder.name).glob("*.recording.mp4"))
        self.assertGreater(float(probe(part)[2]["duration"]), 2)
        os.utime(part, (time.time() - 60,) * 2)
        saved = recover(self.folder.name)
        self.assertEqual(len(saved), 1)
        self.assertGreater(float(probe(saved[0])[0]["duration"]), 2)
        subprocess.run(["ffmpeg", "-v", "error", "-xerror", "-i", str(saved[0]), "-f", "null", "-"], check=True)


class Budget(unittest.TestCase):
    def test_stays_under_the_limit(self):
        """Follow the plan second by second, even when the talk runs twice as long as planned."""
        for minutes, least in ((5, 75e6), (10, 90e6)):
            written = 0
            for second in range(minutes * 60):
                kbps = encoder.budget_kbps(6000, 100e6, written, second, 300)
                written += (kbps * 1.03 + encoder.AUDIO_KBPS) * 125
            self.assertLess(written, 100e6)
            self.assertGreater(written, least)


if __name__ == "__main__":
    unittest.main()
