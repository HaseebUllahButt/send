"""Takes: what was recorded, kept in pieces until you are happy with it.

Each rewind ends one piece and starts another. A piece is a normal MP4 plus its plain
sound, so a crash loses nothing. Joining copies the picture as it is, with no second
encode, and joins the plain sound to the exact sample. That is why a join has no black
frame, no click and no drift.
"""

import array
import json
import os
import shutil
import threading
import time
from pathlib import Path

from . import encoder
from .audio import CAPS, FRAME, RATE
from .gst import Gst, Pipeline

FADE = RATE // 200  # 5 ms at each side of a join, so it cannot click


class Take:
    def __init__(self, folder):
        self.folder = Path(folder)
        self.data = json.loads((self.folder / "take.json").read_text())
        self.before = None  # what one undo brings back

    @classmethod
    def new(cls, root, size, fps, quality, limit_mb, planned):
        folder = Path(root) / time.strftime("%Y-%m-%d %H.%M.%S")
        while folder.exists():
            folder = folder.with_name(folder.name + "+")
        folder.mkdir(parents=True)
        (folder / "take.json").write_text(json.dumps({
            "state": "recording", "created": time.time(), "size": size, "fps": fps, "quality": quality,
            "limit_mb": limit_mb, "planned": planned, "pieces": [], "markers": [], "count": 0, "saved": None}))
        return cls(folder)

    @staticmethod
    def every(root):
        found = []
        for file in sorted(Path(root).glob("*/take.json")):
            try:
                found.append(Take(file.parent))
            except (OSError, ValueError):
                continue
        return found

    def save(self):
        temp = self.folder / "take.new"
        temp.write_text(json.dumps(self.data))
        os.replace(temp, self.folder / "take.json")

    def __getitem__(self, key):
        return self.data[key]

    def set(self, **values):
        self.data.update(values)
        self.save()

    def delete(self):
        shutil.rmtree(self.folder, ignore_errors=True)

    # Pieces ---------------------------------------------------------------

    def next_piece(self):
        """The file for the next piece. It is listed first, so a crash cannot hide it."""
        self.data["count"] += 1
        name = f"{self.data['count']}.mp4"
        self.data["pieces"].append({"file": name, "frames": None})
        self.save()
        return self.folder / name

    def end_piece(self, frames):
        if frames:
            self.data["pieces"][-1]["frames"] = frames
        else:
            self.data["pieces"].pop()
        self.save()

    @property
    def frames(self):
        return sum(piece["frames"] or 0 for piece in self.data["pieces"])

    @property
    def seconds(self):
        return self.frames / self.data["fps"]

    @property
    def bytes(self):
        total = 0
        for piece in self.data["pieces"]:
            file = self.folder / piece["file"]
            if file.exists():
                whole = piece.get("whole") or piece["frames"]
                total += file.stat().st_size * ((piece["frames"] or 0) / whole if whole else 1)
        return int(total)

    def locate(self, seconds):
        """(file, seconds inside it) for a moment in the take."""
        frame = min(max(0, round(seconds * self.data["fps"])), max(0, self.frames - 1))
        for piece in self.data["pieces"]:
            if frame < piece["frames"]:
                return self.folder / piece["file"], frame / self.data["fps"]
            frame -= piece["frames"]
        return None, 0

    # Rewind ---------------------------------------------------------------

    def _snapshot(self):
        return json.dumps([self.data["pieces"], self.data["markers"]])

    def rewind(self, seconds, more=False):
        """Keep everything before this moment. Nothing is deleted, so undo can bring it back.

        more: this press goes further back than the last one, and one undo covers both."""
        if not (more and self.before):
            self.before = self._snapshot()
        frame = max(0, min(self.frames, round(seconds * self.data["fps"])))
        kept = []
        for piece in self.data["pieces"]:
            if frame <= 0:
                break
            take = min(frame, piece["frames"])
            kept.append(dict(piece, frames=take, whole=piece.get("whole") or piece["frames"]))
            frame -= take
        self.data["pieces"] = kept
        self.data["markers"] = [mark for mark in self.data["markers"] if mark <= seconds + 0.01]
        self.save()

    @property
    def can_undo(self):
        return self.before is not None

    def undo(self):
        """Swap with how it was before the last rewind. Doing it twice brings the new part back."""
        if self.before:
            now, self.before = self._snapshot(), self.before
            self.data["pieces"], self.data["markers"] = json.loads(self.before)
            self.before = now
            self.save()

    def mark(self, seconds):
        self.data["markers"].append(round(seconds, 2))
        self.save()

    # Making the file ------------------------------------------------------

    def render(self, path, start=0.0, end=None, progress=None, hardware=True):
        """Write the finished MP4. Copies the picture when it can, encodes again when it must."""
        path = Path(path)
        path.parent.mkdir(parents=True, exist_ok=True)
        ready = path.with_name("." + path.stem + ".tmp.mp4")
        first = round(start * self["fps"])
        last = None if end is None else round(end * self["fps"])
        parts = self._parts(first, last)
        if not parts:
            raise RuntimeError("There is nothing to save.")
        limit = self["limit_mb"] * 1e6
        try:
            done = False
            if all(begin == 0 for _file, begin, _end in parts) and self._same_header(parts):
                self._write(ready, parts, None, progress, hardware)
                done = not limit or ready.stat().st_size <= limit
            if not done:
                length = sum((e or self.frames) - b for _f, b, e in parts) / self["fps"]
                top = encoder.quality_kbps(self["quality"], *self["size"], self["fps"])
                kbps = top
                if limit:
                    kbps = max(100, min(top, limit * 0.93 * 8 / 1000 / max(length, 1) - encoder.AUDIO_KBPS))
                for _ in range(3):
                    self._write(ready, parts, int(kbps), progress, hardware)
                    size = ready.stat().st_size
                    if not limit or size <= limit:
                        break
                    kbps *= limit * 0.9 / size
            os.replace(ready, path)
        finally:
            ready.unlink(missing_ok=True)
        return path

    def _parts(self, first, last):
        """[(file, first frame, end frame or None)]"""
        parts, at = [], 0
        for piece in self["pieces"]:
            file, count = self.folder / piece["file"], piece["frames"]
            if not file.exists() or file.stat().st_size < 1000:
                continue
            if count is None:  # a crash ended this one, so read to its end
                parts.append((file, 0, None))
                continue
            begin = max(0, first - at)
            stop = count if last is None else min(count, last - at)
            if stop > begin:
                parts.append((file, begin, stop))
            at += count
        return parts

    def _same_header(self, parts):
        if len(parts) == 1:
            return True
        headers = set()
        for file, _begin, _end in parts:
            for _buffer, caps in _read(file, True, 1):
                data = caps.get_structure(0).get_value("codec_data")
                headers.add(bytes(data.extract_dup(0, data.get_size())))
        return len(headers) == 1

    def _write(self, path, parts, kbps, progress, hardware):
        copy = kbps is None
        fps, (width, height) = self["fps"], self["size"]
        done = threading.Event()
        if copy:
            video = "h264parse"
        else:
            name = encoder.choose(hardware)
            video = f"videoconvert ! {encoder.ENCODERS[name](kbps, fps * 2)} ! h264parse"
        out = Pipeline(
            f"appsrc name=video format=time block=true max-buffers=120 max-bytes=0 ! queue ! {video} ! "
            f"video/x-h264,stream-format=avc,alignment=au ! queue ! mux. "
            f'appsrc name=audio format=time block=true max-bytes=4000000 caps="{CAPS}" ! audioconvert ! '
            f"{encoder.audio_encoder()} ! aacparse ! queue max-size-time=5000000000 max-size-bytes=0 max-size-buffers=0 ! mux. "
            "mp4mux name=mux faststart=true ! filesink name=file", on_eos=done.set)
        out["file"].set_property("location", str(path))
        out["mux"].set_property("faststart-file", str(self.folder / "faststart.tmp"))
        video, audio = out["video"], out["audio"]
        step = RATE // fps * FRAME
        total = sum((end or 0) - begin for _f, begin, end in parts) or 1
        count = 0
        try:
            out.play()
            for index, (file, begin, end) in enumerate(parts):
                sound = _Sound(file.with_suffix(".pcm"), begin * step, end and end * step)
                for number, (buffer, caps) in enumerate(_read(file, copy, end)):
                    if number < begin:
                        continue
                    if count == 0:
                        video.set_property("caps", caps)
                    fresh = buffer.copy_region(Gst.BufferCopyFlags.MEMORY | Gst.BufferCopyFlags.FLAGS, 0, 2 ** 64 - 1)
                    fresh.pts = fresh.dts = count * Gst.SECOND // fps
                    fresh.duration = Gst.SECOND // fps
                    video.emit("push-buffer", fresh)
                    piece = Gst.Buffer.new_wrapped(sound.read(step, number == begin and index > 0,
                                                              end == number + 1 and index < len(parts) - 1))
                    piece.pts = piece.dts = count * Gst.SECOND // fps
                    piece.duration = Gst.SECOND // fps
                    audio.emit("push-buffer", piece)
                    count += 1
                    if out.error:
                        raise RuntimeError(out.error)
                    if progress and count % fps == 0:
                        progress(min(1, count / total))
                sound.close()
            if not count:
                raise RuntimeError("There is no picture in this take.")
            video.emit("end-of-stream")
            audio.emit("end-of-stream")
            waited = time.monotonic()
            while not done.wait(0.05):
                if out.error or time.monotonic() - waited > 120:
                    raise RuntimeError(out.error or "The file did not close in time.")
        finally:
            out.stop()


class _Sound:
    """Plain sound from a piece. Silence where there is none."""

    def __init__(self, path, start, end):
        self.file = open(path, "rb") if path.exists() else None
        if self.file:
            self.file.seek(start)

    def read(self, size, fade_in, fade_out):
        data = self.file.read(size) if self.file else b""
        data += bytes(size - len(data))
        if not (fade_in or fade_out):
            return data
        values = array.array("h", data)
        last = len(values) // 2 - 1
        for n in range(min(FADE, last)):
            for side in (0, 1):
                if fade_in:
                    values[2 * n + side] = values[2 * n + side] * n // FADE
                if fade_out:
                    values[2 * (last - n) + side] = values[2 * (last - n) + side] * n // FADE
        return values.tobytes()

    def close(self):
        if self.file:
            self.file.close()


def _read(file, copy, end):
    """Yield (buffer, caps) for each frame, up to `end`."""
    done = threading.Event()
    how = ("video/x-h264,stream-format=avc,alignment=au" if copy
           else "decodebin ! videoconvert ! video/x-raw,format=NV12")
    job = Pipeline(f"filesrc name=in ! qtdemux name=d d.video_0 ! queue ! h264parse ! {how} ! "
                   "appsink name=out sync=false max-buffers=30 enable-last-sample=false", on_eos=done.set)
    job["in"].set_property("location", str(file))
    sink = job["out"]
    count, quiet = 0, 0
    try:
        job.play()
        while end is None or count < end:
            sample = sink.emit("try-pull-sample", Gst.SECOND // 5)
            if sample:
                yield sample.get_buffer(), sample.get_caps()
                count, quiet = count + 1, 0
            elif sink.get_property("eos") or job.error:
                break
            else:
                quiet += 1
                if quiet > 50:
                    raise RuntimeError("A piece of the recording could not be read.")
    finally:
        job.stop()


def recover(root, folder):
    """Save what a crash left behind. Returns the new files."""
    saved = []
    for take in Take.every(root):
        if take["state"] == "saved":
            if take["saved"] and Path(take["saved"]).exists():
                take.delete()
            else:
                take.set(state="parked")
        elif take["state"] == "recording":
            try:
                path = Path(folder) / f"Demo {take.folder.name} (recovered).mp4"
                take.render(path)
                saved.append(path)
                take.delete()
            except Exception:
                take.set(state="parked")
    return saved
