"""One piece of a recording, from start to a file that plays.

The recorder keeps its own timeline. The screen, the microphone and the face each
arrive when they arrive. The recorder takes the newest picture at each tick and puts
each piece of sound where it belongs. A pause is simply time that is not on the
timeline, so it leaves no gap and cannot push sound and picture apart.
"""

import threading
import time
from pathlib import Path

from . import encoder
from .audio import CAPS, FADE, FRAME, RATE, fade_in, fade_out
from .gst import Gst, Pipeline, now


class Timeline:
    """Maps clock time to recording time, across pauses."""

    def __init__(self):
        self.parts = []  # [start, end or None, recording time at start]

    def begin(self, at):
        self.parts.append([at, None, self.length(at)])

    def end(self, at):
        self.parts[-1][1] = max(at, self.parts[-1][0])

    @property
    def running(self):
        return bool(self.parts) and self.parts[-1][1] is None

    def length(self, at=None):
        if not self.parts:
            return 0.0
        start, end, before = self.parts[-1]
        return before + max(0.0, (now() if at is None else at) - start if end is None else end - start)


class Recorder:
    def __init__(self, path, screen, size, fps, quality="good", limit_mb=0, planned=0, voice_delay=0.0,
                 before=(0.0, 0), hardware=True, face=None, on_error=None, on_full=None):
        """before is (seconds, bytes) that earlier pieces of this take already hold.
        screen is a started ScreenCapture. face() gives (pixels, width, height, x, y) or None."""
        self.path = Path(path)
        self.screen, self.fps = screen, fps
        self.delay = voice_delay
        self.limit = limit_mb * 1000 * 1000
        self.planned = planned or 300
        self.before_seconds, self.before_bytes = before
        self.face = face
        self.on_error, self.on_full = on_error, on_full
        self.timeline = Timeline()
        self.lock = threading.RLock()
        self.samples = 0  # pieces of sound written so far
        self.sent = 0  # and how much of that has left for the file
        self.tail, self.risen = b"", FADE
        self.part_seen = -1
        self.frames = 0
        self.dropped = 0
        self.closing = False
        self.finished = threading.Event()
        self.failed = None
        width, height = size
        self.top_kbps = self.kbps = encoder.quality_kbps(quality, width, height, fps)
        self.kbps = encoder.budget_kbps(self.top_kbps, self.limit, self.before_bytes, self.before_seconds, self.planned)
        self.encoder = encoder.choose(hardware)
        picture = f"video/x-raw,format=NV12,width={width},height={height},framerate={fps}/1,pixel-aspect-ratio=1/1,colorimetry=bt709,interlace-mode=progressive"
        mix = ("compositor name=face background=black ! " + picture + " ! ") if face else ""
        self.pipeline = Pipeline(
            f'appsrc name=video format=time is-live=false caps="{picture}" ! queue max-size-buffers=8 max-size-bytes=0 max-size-time=0 ! {mix}'
            f"videoconvert ! {encoder.ENCODERS[self.encoder](self.kbps, fps * 2)} ! "
            f"h264parse ! video/x-h264,stream-format=avc,alignment=au ! queue ! mux. "
            f'appsrc name=audio format=time is-live=false caps="{CAPS}" ! queue max-size-time=3000000000 max-size-bytes=0 max-size-buffers=0 ! '
            f"audioconvert ! {encoder.audio_encoder()} ! aacparse ! queue ! mux. "
            f"mp4mux name=mux fragment-duration=1000 fragment-mode=first-moov-then-finalise ! "
            f"filesink name=file async=false"
            + (" appsrc name=bubble format=time is-live=false ! face." if face else ""),
            on_error=self._on_pipeline_error, on_eos=self.finished.set)
        self.pipeline["file"].set_property("location", str(self.path))
        self.video, self.audio = self.pipeline["video"], self.pipeline["audio"]
        for source in (self.video, self.audio):
            source.set_property("max-bytes", 0)
        self.bubble = self.pipeline["bubble"] if face else None
        self.bubble_size = None

    # Controls -------------------------------------------------------------

    def start(self):
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.sound_file = open(self.path.with_suffix(".pcm"), "wb", buffering=0)
        self.pipeline.play()
        self.timeline.begin(now())
        self.thread = threading.Thread(target=self._tick, name="recorder", daemon=True)
        self.thread.start()

    def pause(self):
        with self.lock:
            if self.timeline.running:
                self.timeline.end(now())

    def resume(self):
        with self.lock:
            if not self.timeline.running and not self.closing:
                self.timeline.begin(now())

    @property
    def paused(self):
        return not self.timeline.running

    @property
    def elapsed(self):
        return self.timeline.length()

    @property
    def written(self):
        try:
            return self.path.stat().st_size
        except OSError:
            return 0

    def stop(self):
        """Finish the file. Returns its path. Safe to call from a worker thread."""
        self.pause()
        time.sleep(0.12 + self.delay)  # the last words are still on their way
        self.closing = True
        self.thread.join(5)
        if not self.failed:
            length = self.timeline.length()
            with self.lock:
                self._silence_until(length)
                self._end_of_part(False)
            while self.frames < round(length * self.fps):
                self._push_frame()
            for source in (self.video, self.audio, self.bubble):
                if source:
                    source.emit("end-of-stream")
            if not self.finished.wait(20):
                self.failed = self.failed or "The file did not close in time."
        self.pipeline.stop()
        return self._tidy()

    # Picture --------------------------------------------------------------

    def _tick(self):
        checked = 0.0
        while not self.closing:
            length = self.timeline.length()
            due = self.frames / self.fps
            if length < due or (self.paused and self.frames >= length * self.fps):
                time.sleep(0.004 if not self.paused else 0.02)
                continue
            if self.failed:
                return
            waiting = self.video.get_property("current-level-buffers")
            if waiting > self.fps * 2:  # this computer cannot keep up, so skip this frame
                self.frames += 1
                self.dropped += 1
            else:
                self._push_frame()
            with self.lock:
                if length - self.samples / RATE > 1.3:  # the microphone stopped sending
                    self._silence_until(length - 0.4)
            if self.limit and length - checked >= 1:
                checked = length
                self._spend(length)

    def _push_frame(self):
        frame = self.screen.latest.copy_region(
            Gst.BufferCopyFlags.MEMORY | Gst.BufferCopyFlags.META, 0, 2 ** 64 - 1)
        frame.pts = frame.dts = self.frames * Gst.SECOND // self.fps
        frame.duration = Gst.SECOND // self.fps
        if self.bubble:
            self._push_face(frame.pts, frame.duration)
        self.video.emit("push-buffer", frame)
        self.frames += 1

    def _push_face(self, pts, duration):
        pixels, width, height, x, y = self.face() or (bytes(16), 2, 2, 0, 0)
        if (width, height) != self.bubble_size:
            self.bubble_size = (width, height)
            self.bubble.set_property("caps", Gst.Caps.from_string(
                f"video/x-raw,format=BGRA,width={width},height={height},framerate={self.fps}/1"))
        pad = self.pipeline["face"].get_static_pad("sink_1")
        if pad:
            pad.set_property("xpos", x)
            pad.set_property("ypos", y)
        buffer = Gst.Buffer.new_wrapped(pixels)
        buffer.pts = buffer.dts = pts
        buffer.duration = duration
        self.bubble.emit("push-buffer", buffer)

    def _spend(self, length):
        written = self.written + self.before_bytes
        if written > self.limit * 0.985:
            self.pause()
            if self.on_full:
                self.on_full()
            return
        kbps = encoder.budget_kbps(self.top_kbps, self.limit, written, length + self.before_seconds, self.planned)
        if abs(kbps - self.kbps) > self.kbps * 0.12:
            self.kbps = kbps
            encoder.set_bitrate(self.encoder, self.pipeline["enc"], kbps)

    # Sound ----------------------------------------------------------------

    def add_sound(self, start, data):
        """Put a piece of sound on the timeline. Leaves out what fell in a pause."""
        if self.closing:
            return
        start += self.delay
        count = len(data) // FRAME
        with self.lock:
            for index, (begin, end, before) in enumerate(self.timeline.parts):
                first = max(0, round((begin - start) * RATE))
                last = count if end is None else min(count, round((end - start) * RATE))
                if last <= first:
                    continue
                place = round((before + start + first / RATE - begin) * RATE)
                gap = place - self.samples
                if index != self.part_seen and self.part_seen >= 0:
                    self._end_of_part(True)
                # Inside one part, a few milliseconds of jitter is not a gap.
                if index != self.part_seen or abs(gap) > RATE // 50:
                    if gap > 0:
                        self._push_silence(gap)
                    elif gap < 0:
                        self._end_of_part(True)
                        first -= gap
                    self.part_seen = index
                if last > first:
                    self._push_sound(data[first * FRAME:last * FRAME])

    def _silence_until(self, length):
        gap = round(length * RATE) - self.samples
        if gap > 0:
            self._push_silence(gap)

    def _push_silence(self, count):
        self._end_of_part(True)
        self.samples += count
        self._send_sound(bytes(count * FRAME))

    def _push_sound(self, data):
        """Add sound. The last 5 ms are held back, so a cut can fade them out."""
        self.samples += len(data) // FRAME
        if self.risen < FADE:
            data, self.risen = fade_in(data, self.risen), self.risen + len(data) // FRAME
        data = self.tail + data
        cut = max(0, len(data) - FADE * FRAME)
        self.tail = data[cut:]
        self._send_sound(data[:cut])

    def _end_of_part(self, soft):
        """Send what was held back. At a cut (soft) it fades out, and the next sound fades in: no click."""
        self._send_sound(fade_out(self.tail) if soft else self.tail)
        self.tail = b""
        self.risen = 0 if soft else FADE

    def _send_sound(self, data):
        count = len(data) // FRAME
        if not count:
            return
        buffer = Gst.Buffer.new_wrapped(data)
        buffer.pts = buffer.dts = self.sent * Gst.SECOND // RATE
        buffer.duration = count * Gst.SECOND // RATE
        self.sent += count
        self.sound_file.write(data)
        self.audio.emit("push-buffer", buffer)

    # The end --------------------------------------------------------------

    def _on_pipeline_error(self, text):
        self.failed = text
        self.finished.set()
        if self.on_error:
            self.on_error(text)

    def _tidy(self):
        self.sound_file.close()
        if self.failed and self.written < 1000:
            raise RuntimeError(self.failed)
        return self.path
