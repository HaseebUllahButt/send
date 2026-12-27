"""Checks the recorder core with made-up pictures and sound. No screen, camera or microphone is used.

    python3 -m unittest discover -s tests      (about 15 seconds)
"""

import json
import math
import signal
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "linux"))
from send_recorder import encoder  # noqa: E402
from send_recorder.gst import Gst, now  # noqa: E402
from send_recorder.recorder import Recorder  # noqa: E402
from send_recorder.takes import Take, recover  # noqa: E402

SIZE = (640, 360)
RATE = 48000


def frame(level):
    return Gst.Buffer.new_wrapped(bytes([level]) * (SIZE[0] * SIZE[1]) + b"\x80" * (SIZE[0] * SIZE[1] // 2))


class Clapper:
    """A white flash and a beep together, each half second, on the shared clock."""

    dark, light = frame(90), frame(235)

    def __init__(self, steady=False):
        self.steady = steady  # a tone with no breaks, to hear clicks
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
                loud = [int(12000 * math.sin(2 * math.pi * 200 * (at + n / RATE))) for n in range(step)] if self.steady else [
                        int(12000 * math.sin(2 * math.pi * 1000 * n / RATE)) if (at + n / RATE) % 0.5 < 0.1 else 0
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


def slopes(path):
    """The biggest step between two neighbouring samples. A click is a big step."""
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", str(path), "-ac", "1", "-f", "s16le", "-"],
                         capture_output=True, check=True).stdout
    values = struct.unpack(f"<{len(raw) // 2}h", raw)
    return max(abs(a - b) for a, b in zip(values[4000:-4000], values[4001:]))


def darkest(path):
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", str(path), "-vf", "scale=1:1", "-pix_fmt", "gray", "-f",
                          "rawvideo", "-"], capture_output=True, check=True).stdout
    return min(raw)


class Keys(unittest.TestCase):
    def test_steps_aside_for_a_key_in_use(self):
        from send_recorder import keys
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(keys, "folder", lambda: Path(folder)):
            Path(folder, "config.kdl").write_text(
                'binds {\n  "Mod+Alt+Space" hotkey-overlay-title="Menu" { spawn "menu"; }\n  Alt+Super+Z { quit; }\n'
                '  Mod+Shift+S { screenshot; }\n}\n')
            chosen = {name: key for name, key, _words in keys.choose()}
        self.assertEqual((chosen["go"], chosen["toggle"]), ("S", "P"))
        self.assertNotIn("Z", chosen.values())
        self.assertEqual(len(set(chosen.values())), 6)


class Recording(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory(prefix="send-test-")
        self.addCleanup(self.folder.cleanup)
        self.root = Path(self.folder.name) / "takes"
        self.path = Path(self.folder.name) / "out.mp4"

    def take(self):
        return Take.new(self.root, SIZE, 30, "good", 0, 300)

    def piece(self, take, script, hardware=True, steady=False):
        clap = Clapper(steady)
        recorder = Recorder(take.next_piece(), clap, SIZE, 30, hardware=hardware)
        clap.recorder = recorder
        recorder.start()
        script(recorder)
        recorder.stop()
        clap.stopped = True
        self.assertIsNone(recorder.failed)
        take.end_piece(recorder.frames)
        return recorder

    def in_step(self):
        lights, sounds = light_starts(self.path), sound_starts(self.path)
        self.assertGreater(len(lights), 4)
        # A flash that is cut by a join has no start of its own, so leave the first and last out.
        off = [min((s - light for s in sounds), key=abs) for light in lights[1:-1]]
        self.assertLess(max(map(abs, off)), 0.05, off)
        return off

    def test_pause_leaves_no_gap(self):
        def script(recorder):
            time.sleep(1.6)
            recorder.pause()
            time.sleep(1.27)
            recorder.resume()
            time.sleep(1.6)

        take = self.take()
        recorder = self.piece(take, script)
        take.render(self.path)
        video, audio, whole = probe(self.path)
        self.assertEqual((video["codec_name"], audio["codec_name"]), ("h264", "aac"))
        self.assertEqual((video["width"], video["height"]), SIZE)
        self.assertAlmostEqual(recorder.elapsed, 3.2, delta=0.1)
        self.assertAlmostEqual(float(video["duration"]), recorder.elapsed, delta=0.05)
        self.assertAlmostEqual(float(audio["duration"]), recorder.elapsed, delta=0.1)
        self.in_step()

    def test_software_encoder(self):
        take = self.take()
        self.piece(take, lambda recorder: time.sleep(3), hardware=False)
        take.render(self.path)
        self.assertAlmostEqual(float(probe(self.path)[0]["duration"]), 3, delta=0.1)
        self.in_step()

    def test_rewind_joins_cleanly(self):
        take = self.take()
        self.piece(take, lambda recorder: time.sleep(2.4))
        take.mark(1.5)
        take.mark(2.2)
        long = take.seconds
        take.rewind(1.73)
        self.assertEqual(take["markers"], [1.5])
        take.undo()
        self.assertAlmostEqual(take.seconds, long)
        take.undo()
        self.piece(take, lambda recorder: time.sleep(1.5))
        take.rewind(take.seconds - 0.6)
        self.piece(take, lambda recorder: time.sleep(1.8))
        self.assertAlmostEqual(take.seconds, 1.73 + 0.9 + 1.8, delta=0.15)
        take.render(self.path)
        video, audio, _ = probe(self.path)
        self.assertEqual(int(video["nb_frames"]), take.frames)
        self.assertAlmostEqual(float(audio["duration"]), take.seconds, delta=0.06)
        self.assertGreater(darkest(self.path), 70)
        self.in_step()

    def test_trim(self):
        take = self.take()
        self.piece(take, lambda recorder: time.sleep(3.6))
        take.render(self.path, 0.71, 3.2)
        self.assertAlmostEqual(float(probe(self.path)[0]["duration"]), 2.49, delta=0.04)
        self.assertGreater(darkest(self.path), 70)
        self.in_step()

    def test_join_has_no_click(self):
        def script(recorder):
            time.sleep(0.5)
            recorder.pause()
            time.sleep(0.1013)
            recorder.resume()
            time.sleep(0.5)

        take = self.take()
        for _ in range(3):
            self.piece(take, script, steady=True)
            take.rewind(take.seconds - 0.137)
        take.render(self.path)
        natural = 12000 * 2 * math.pi * 200 / RATE
        self.assertLess(slopes(self.path), natural * 1.7)

    def test_crash_keeps_the_video(self):
        code = f"""
import sys, time; sys.path[:0] = [{str(ROOT / 'linux')!r}, {str(ROOT / 'tests')!r}]
from test_recorder import *
take = Take.new({str(self.root)!r}, SIZE, 30, "good", 0, 300)
clap = Clapper(); clap.recorder = Recorder(take.next_piece(), clap, SIZE, 30); clap.recorder.start(); time.sleep(20)
"""
        job = subprocess.Popen([sys.executable, "-c", code])
        time.sleep(5)
        job.send_signal(signal.SIGKILL)
        job.wait()
        saved = recover(self.root, self.folder.name)
        self.assertEqual(len(saved), 1)
        self.path = saved[0]
        self.assertGreater(float(probe(self.path)[0]["duration"]), 2)
        self.in_step()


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
