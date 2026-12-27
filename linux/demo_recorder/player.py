"""A small video player that also shows any single moment. Used for rewind and trim."""

from .gst import Gst, Pipeline, on_sample
from .toolkit import Gdk, GLib, Gtk


class Player(Gtk.Widget):
    WIDTH = 640

    def __init__(self, ratio, wide=352, moved=None):
        super().__init__(css_classes=["player"], halign=Gtk.Align.CENTER)
        self.ratio, self.wide = ratio, wide
        self.height = round(self.WIDTH / ratio / 2) * 2
        self.set_size_request(wide, round(wide / ratio))
        self.set_overflow(Gtk.Overflow.HIDDEN)
        self.moved = moved  # called with the time while playing
        self.texture = None
        self.job = self.file = None
        self.wanted = self.seeking = None
        self.playing = False
        self.until = None
        self.clock = 0
        self.connect("unrealize", lambda *_: self.close())

    def open(self, file):
        if file == self.file and self.job:
            return
        self.close()
        self.file = file
        self.job = Pipeline("playbin3")
        play = self.job.gst
        sink = Gst.parse_bin_from_description(
            f"videoconvertscale ! video/x-raw,format=BGRA,width={self.WIDTH},height={self.height} ! "
            "appsink name=out max-buffers=1 drop=true", True)
        play.set_property("video-sink", sink)
        play.set_property("uri", GLib.filename_to_uri(str(file)))
        out = sink.get_by_name("out")
        on_sample(out, self._picture)
        out.connect("new-preroll", self._preroll)
        self.job.on_eos = lambda: GLib.idle_add(self.pause)
        self.job.gst.set_state(Gst.State.PAUSED)

    def _preroll(self, sink):
        sample = sink.emit("try-pull-preroll", 0)
        if sample:
            self._picture(sample)
        return Gst.FlowReturn.OK

    def _picture(self, sample):
        buffer = sample.get_buffer()
        data = GLib.Bytes.new(buffer.extract_dup(0, buffer.get_size()))
        GLib.idle_add(self._show, data)

    def _show(self, data):
        self.texture = Gdk.MemoryTexture.new(self.WIDTH, self.height, Gdk.MemoryFormat.B8G8R8A8_PREMULTIPLIED,
                                             data, self.WIDTH * 4)
        self.queue_draw()
        self.seeking = None
        if self.wanted is not None:
            self._seek()
        return GLib.SOURCE_REMOVE

    def show_at(self, file, seconds):
        """Show one moment. Fast slider moves skip to the newest one."""
        self.pause()
        self.open(file)
        self.wanted = seconds
        if self.seeking is None:
            self._seek()

    def _seek(self):
        if not self.job:
            return GLib.SOURCE_REMOVE
        ready = self.job.gst.get_state(0)[1] >= Gst.State.PAUSED
        if not ready:
            GLib.timeout_add(30, self._seek)
            return GLib.SOURCE_REMOVE
        if self.wanted is not None:
            self.seeking, self.wanted = self.wanted, None
            if not self.job.gst.seek_simple(Gst.Format.TIME, Gst.SeekFlags.FLUSH | Gst.SeekFlags.ACCURATE,
                                            int(self.seeking * Gst.SECOND)):
                self.seeking = None
        return GLib.SOURCE_REMOVE

    @property
    def position(self):
        good, at = self.job.gst.query_position(Gst.Format.TIME) if self.job else (False, 0)
        return at / Gst.SECOND if good else 0

    def play(self, until=None):
        if self.job:
            self.playing, self.until = True, until
            self.job.gst.set_state(Gst.State.PLAYING)
            if not self.clock:
                self.clock = GLib.timeout_add(60, self._tick)

    def pause(self):
        if self.job and self.playing:
            self.playing = False
            self.job.gst.set_state(Gst.State.PAUSED)
            if self.moved:
                self.moved(None)

    def _tick(self):
        if not self.playing:
            self.clock = 0
            return GLib.SOURCE_REMOVE
        if self.until and self.position >= self.until:
            self.pause()
        elif self.moved:
            self.moved(self.position)
        return GLib.SOURCE_CONTINUE

    def close(self):
        self.playing = False
        if self.job:
            self.job.stop()
        self.job = self.file = self.wanted = self.seeking = None

    def do_snapshot(self, snapshot):
        from .stage import color, rect
        area = rect(0, 0, self.get_width(), self.get_height())
        snapshot.append_color(color("#1d1b1a"), area)
        if self.texture:
            snapshot.append_texture(self.texture, area)
