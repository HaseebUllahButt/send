"""One recording, from start to a finished MP4.

The recorder keeps its own timeline. The screen, the microphone and the face each
arrive when they arrive. The recorder takes the newest picture at each tick and puts
each piece of sound where it belongs. A pause is simply time that is not on the
timeline, so it leaves no gap and cannot push sound and picture apart.
"""

import os
import threading
import time
from pathlib import Path

from . import encoder
from .audio import CAPS, FRAME, RATE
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
                 hardware=True, face=None, on_error=None, on_full=None):
        """screen is a started ScreenCapture. face() gives (pixels, width, height, x, y) or None."""
        self.path = Path(path)
        self.part = self.path.with_name(self.path.stem + ".recording.mp4")
        self.screen, self.fps = screen, fps
        self.delay = voice_delay
        self.limit = limit_mb * 1000 * 1000
        self.planned = planned or 300
        self.face = face
        self.on_error, self.on_full = on_error, on_full
        self.timeline = Timeline()
        self.lock = threading.RLock()
        self.samples = 0  # pieces of sound written so far
        self.part_seen = -1
        self.frames = 0
        self.dropped = 0
        self.closing = False
        self.finished = threading.Event()
        self.failed = None
        width, height = size
        self.top_kbps = self.kbps = encoder.quality_kbps(quality, width, height, fps)
        self.kbps = encoder.budget_kbps(self.top_kbps, self.limit, 0, 0, self.planned)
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
        self.pipeline["file"].set_property("location", str(self.part))
        self.video, self.audio = self.pipeline["video"], self.pipeline["audio"]
        for source in (self.video, self.audio):
            source.set_property("max-bytes", 0)
        self.bubble = self.pipeline["bubble"] if face else None
        self.bubble_size = None

    # Controls -------------------------------------------------------------

    def start(self):
        self.path.parent.mkdir(parents=True, exist_ok=True)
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
            return self.part.stat().st_size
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
            while self.frames < round(length * self.fps):
                self._push_frame()
            for source in (self.video, self.audio, self.bubble):
                if source:
                    source.emit("end-of-stream")
            if not self.finished.wait(20):
                self.failed = self.failed or "The file did not close in time."
        self.pipeline.stop()
        return self._tidy()

    def discard(self):
        self.closing = True
        self.pause()
        self.thread.join(5)
        self.pipeline.stop()
        self.part.unlink(missing_ok=True)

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
            if waiting > self.fps:  # this computer cannot keep up, so skip this frame
                self.frames += 1
                self.dropped += 1
            else:
                self._push_frame()
            with self.lock:
                if length - self.samples / RATE > 0.8:  # the microphone stopped sending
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
        written = self.written
        if written > self.limit * 0.985:
            self.pause()
            if self.on_full:
                self.on_full()
            return
        kbps = encoder.budget_kbps(self.top_kbps, self.limit, written, length, self.planned)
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
                # Inside one part, a few milliseconds of jitter is not a gap.
                if index != self.part_seen or abs(gap) > RATE // 50:
                    if gap > 0:
                        self._push_sound(bytes(gap * FRAME))
                    elif gap < 0:
                        first -= gap
                    self.part_seen = index
                if last > first:
                    self._push_sound(data[first * FRAME:last * FRAME])

    def _silence_until(self, length):
        gap = round(length * RATE) - self.samples
        if gap > 0:
            self._push_sound(bytes(gap * FRAME))

    def _push_sound(self, data):
        buffer = Gst.Buffer.new_wrapped(data)
        count = len(data) // FRAME
        buffer.pts = buffer.dts = self.samples * Gst.SECOND // RATE
        buffer.duration = count * Gst.SECOND // RATE
        self.samples += count
        self.audio.emit("push-buffer", buffer)

    # The end --------------------------------------------------------------

    def _on_pipeline_error(self, text):
        self.failed = text
        self.finished.set()
        if self.on_error:
            self.on_error(text)

    def _tidy(self):
        if not self.part.exists() or self.part.stat().st_size < 1000:
            self.part.unlink(missing_ok=True)
            raise RuntimeError(self.failed or "Nothing was recorded.")
        finish_file(self.part, self.path)
        return self.path


def finish_file(part, path):
    """Rewrite the file so it plays before it is fully loaded. Keeps the original if that fails."""
    ready = path.with_name("." + path.stem + ".tmp.mp4")
    done = threading.Event()
    job = None
    try:
        job = Pipeline("filesrc name=in ! qtdemux name=d mp4mux name=m faststart=true ! filesink name=out "
                       "d.video_0 ! queue max-size-time=0 max-size-bytes=0 max-size-buffers=0 ! h264parse ! m. "
                       "d.audio_0 ! queue max-size-time=0 max-size-bytes=0 max-size-buffers=0 ! aacparse ! m.",
                       on_eos=done.set)
        job["in"].set_property("location", str(part))
        job["out"].set_property("location", str(ready))
        job.play()
        waited = 0
        while not done.wait(0.1) and not job.error and waited < 120:
            waited += 0.1
        good = done.is_set() and not job.error
    except Exception:
        good = False
    finally:
        if job:
            job.stop()
    if good and ready.exists() and ready.stat().st_size > 1000:
        os.replace(ready, path)
        part.unlink(missing_ok=True)
    else:
        ready.unlink(missing_ok=True)
        os.replace(part, path)


def recover(folder):
    """Finish recordings that a crash left behind. Returns their paths."""
    saved = []
    for part in Path(folder).glob("*.recording.mp4"):
        if time.time() - part.stat().st_mtime < 5:
            continue  # another recorder may still be writing it
        if part.stat().st_size < 1000:
            part.unlink()
            continue
        path = part.with_name(part.name.replace(".recording.mp4", " (recovered).mp4"))
        finish_file(part, path)
        saved.append(path)
    return saved
