"""Microphone and computer sound, mixed into one track."""

import array
import math
import os

from .gst import Gst, Pipeline, on_sample

RATE = 48000
FRAME = 4  # two channels, two bytes each
FAKE = os.environ.get("SEND_FAKE", "")
CAPS = f"audio/x-raw,format=S16LE,rate={RATE},channels=2,layout=interleaved"


FADE = RATE // 200  # 5 ms at each side of a cut, so it cannot click


def fade_in(data, risen=0):
    """Fade the start in. `risen` says how many pieces have already had their fade."""
    values = array.array("h", data)
    for n in range(min(len(values) // 2, FADE - risen)):
        for side in (0, 1):
            values[2 * n + side] = values[2 * n + side] * (risen + n) // FADE
    return values.tobytes()


def fade_out(data):
    values = array.array("h", data)
    pairs = len(values) // 2
    length = min(FADE, pairs)
    for n in range(length):
        for side in (0, 1):
            at = 2 * (pairs - 1 - n) + side
            values[at] = values[at] * n // length
    return values.tobytes()


class AudioCapture:
    """Calls sink(start_seconds, bytes) for each piece of sound. `level` is the microphone, 0 to 1."""

    def __init__(self, mic, system, sink, on_error=None):
        self.mic, self.system = mic, system
        self.sink = sink
        self.level = 0.0
        self.muted = False
        parts = []
        if mic:
            if "mic" in FAKE:
                source = os.environ.get("SEND_FAKE_MIC", "audiotestsrc is-live=true wave=sine freq=440 volume=0.3")
            else:
                device = "" if mic == "default" else f' device="{mic}"'
                source = f"pulsesrc{device} buffer-time=80000 latency-time=10000 client-name=\"Send\""
            parts.append(f"{source} ! audioconvert ! audioresample ! {CAPS} ! volume name=mute ! "
                         "level name=level interval=50000000 post-messages=true ! queue ! mix.")
        if system:
            if "mic" in FAKE:
                source = "audiotestsrc is-live=true wave=sine freq=1000 volume=0.2"
            else:
                source = "pulsesrc device=@DEFAULT_MONITOR@ buffer-time=80000 latency-time=10000 client-name=\"Send\""
            parts.append(f"{source} ! audioconvert ! audioresample ! {CAPS} ! queue ! mix.")
        self.pipeline = None
        if not parts:
            return
        self.pipeline = Pipeline(
            f"audiomixer name=mix latency=30000000 ! {CAPS} ! appsink name=out sync=false max-buffers=200 "
            + " ".join(parts), on_error=on_error)
        self.pipeline.on_element = self._on_level
        on_sample(self.pipeline["out"], self._on_sample)

    def start(self):
        if self.pipeline:
            self.pipeline.play()
        return self

    def _on_level(self, structure):
        if structure.get_name() == "level":
            peak = structure.get_value("peak")
            loudest = max(peak) if len(peak) else -100
            # -50 dB is silence in a normal room, 0 dB is as loud as the file can hold.
            self.level = 0.0 if math.isnan(loudest) else min(1.0, max(0.0, 1 + loudest / 50))

    def _on_sample(self, sample):
        buffer = sample.get_buffer()
        start = buffer.pts / Gst.SECOND + self.pipeline.base_time
        self.sink(start, buffer.extract_dup(0, buffer.get_size()))

    def mute(self, muted):
        self.muted = muted
        if self.pipeline and self.pipeline["mute"]:
            self.pipeline["mute"].set_property("mute", muted)

    def stop(self):
        if self.pipeline:
            self.pipeline.stop()
