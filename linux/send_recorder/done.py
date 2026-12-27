"""Shown straight after a recording: watch it, trim it, pick the best take, hand it over."""

import threading

from .bar import button, clock, worded
from .panel import Notice
from .player import Player
from .toolkit import Adw, Gdk, Gio, GLib, Gtk, Pango


def size_words(count):
    return f"{count / 1e6:.0f} MB" if count >= 1e7 else f"{count / 1e6:.1f} MB"


class Timeline(Gtk.Widget):
    """The whole recording as one strip. Drag its ends to trim, click inside to look."""

    EDGE = 14

    def __init__(self, length, changed, looked):
        super().__init__(height_request=44, hexpand=True, css_classes=["timeline"])
        self.length, self.start, self.end, self.at = length, 0.0, length, 0.0
        self.changed, self.looked = changed, looked
        self.holding = None
        drag = Gtk.GestureDrag()
        drag.connect("drag-begin", self._begin)
        drag.connect("drag-update", lambda g, dx, _dy: self._move(g.get_start_point()[1] + dx))
        drag.connect("drag-end", lambda *_: setattr(self, "holding", None))
        self.add_controller(drag)
        self.set_tooltip_text("Drag the ends to trim")

    def _x(self, seconds):
        return self.EDGE + seconds / self.length * (self.get_width() - 2 * self.EDGE)

    def _begin(self, _gesture, x, _y):
        near_start, near_end = abs(x - self._x(self.start) + 7), abs(x - self._x(self.end) - 7)
        self.holding = "at"
        if min(near_start, near_end) < 18:
            self.holding = "start" if near_start < near_end else "end"
        self._move(x)

    def _move(self, x):
        value = (x - self.EDGE) / max(1, self.get_width() - 2 * self.EDGE) * self.length
        if self.holding == "start":
            self.start = self.at = min(max(0, value), self.end - 0.5)
        elif self.holding == "end":
            self.end = self.at = max(min(self.length, value), self.start + 0.5)
        else:
            self.at = min(max(self.start, value), self.end)
        self.queue_draw()
        self.looked(self.at)
        self.changed()

    def do_snapshot(self, snapshot):
        from .stage import color, rect, rounded
        width, height, ink = self.get_width(), self.get_height(), self.get_color()

        def paint(strength):
            made = ink.copy()
            made.alpha = strength
            return made

        left, right = self._x(self.start), self._x(self.end)
        snapshot.push_rounded_clip(rounded(rect(self.EDGE, 6, width - 2 * self.EDGE, height - 12), 4))
        snapshot.append_color(paint(0.1), rect(0, 0, width, height))
        snapshot.append_color(paint(0.22), rect(left, 0, right - left, height))
        snapshot.pop()
        for x in (left - 12, right):
            snapshot.push_rounded_clip(rounded(rect(x, 2, 12, height - 4), 5))
            snapshot.append_color(paint(0.85), rect(x, 2, 12, height - 4))
            snapshot.pop()
        snapshot.append_color(color("#c8402f"), rect(self._x(self.at) - 1, 2, 2, height - 4))


class Done(Adw.ApplicationWindow):
    def __init__(self, app, path, take, message=None, part=None):
        super().__init__(application=app, title="Your recording", resizable=False, default_width=560)
        self.app, self.path, self.take = app, path, take
        self.whole = part is None
        self.base, end = part or (0.0, take.seconds)  # what this file shows of the take
        self.length = end - self.base
        body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12, css_classes=["panel"])
        self.notice = Notice()
        body.append(self.notice)
        if message:
            self.notice.show_text(message)
        self.player = Player(take["size"][0] / take["size"][1], 512, self._played)
        body.append(self.player)
        line = Gtk.Box(spacing=8)
        self.play = button("media-playback-start-symbolic", "Play", self._play)
        self.strip = Timeline(self.length, self._trimmed, self._look)
        line.append(self.play)
        line.append(self.strip)
        body.append(line)
        about = Gtk.Box(spacing=12)
        name = Gtk.Label(label=path.name, xalign=0, hexpand=True, ellipsize=Pango.EllipsizeMode.MIDDLE,
                         tooltip_text=str(path), css_classes=["heading"])
        self.about = Gtk.Label(xalign=1)
        about.append(name)
        about.append(self.about)
        body.append(about)
        actions = Gtk.Box(spacing=8, homogeneous=True)
        self.trim = worded("Save the trim", self._save_trim, "record")
        self.trim.set_visible(False)
        self.copy = worded("Copy file", self._copy, "record")
        actions.append(self.trim)
        actions.append(self.copy)
        if not self.whole:
            actions.append(worded("Undo the trim", self._undo_trim))
        actions.append(worded("Open folder", self._folder))
        actions.append(worded("Record again", self._again))
        body.append(actions)
        self.others = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        body.append(self.others)
        whole = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        header = Adw.HeaderBar()
        header.add_css_class("flat")
        whole.append(header)
        whole.append(body)
        self.set_content(whole)
        self.connect("close-request", self._closed)
        drag = Gtk.DragSource(actions=Gdk.DragAction.COPY)
        drag.connect("prepare", lambda *_: self._content())
        self.player.add_controller(drag)
        self.player.set_tooltip_text("You can drag this video into an upload page")
        self._tell_size()
        self._fill_others()
        self.player.show_at(path, 0)

    # Watch ----------------------------------------------------------------

    def _play(self):
        if self.player.playing:
            self.player.pause()
            return
        if self.strip.at >= self.strip.end - 0.1:
            self._look(self.strip.start)
            self.strip.at = self.strip.start
        self.player.play(self.strip.end)
        self.play.set_icon_name("media-playback-pause-symbolic")

    def _played(self, seconds):
        if seconds is None:
            self.play.set_icon_name("media-playback-start-symbolic")
        elif self.player.seeking is None and self.player.wanted is None:
            self.strip.at = min(seconds, self.strip.end)
            self.strip.queue_draw()

    def _look(self, seconds):
        self.player.show_at(self.path, seconds)

    # Trim -----------------------------------------------------------------

    def _trimmed(self):
        cut = self.strip.start > 0.05 or self.strip.end < self.length - 0.05
        self.trim.set_visible(cut)
        self.copy.set_visible(not cut)
        self._tell_size()

    def _tell_size(self):
        shown = self.strip.end - self.strip.start
        self.about.set_label(f"{clock(shown)}, {size_words(self.path.stat().st_size)}")

    def _save_trim(self):
        start, end = self.strip.start, self.strip.end
        self.player.close()
        self.trim.set_sensitive(False)
        self.trim.set_label("Saving…")
        start, end = self.base + start, self.base + end
        path = self._full_path().with_name(self._full_path().stem + " trimmed.mp4")

        def report(part):
            GLib.idle_add(self.trim.set_label, f"Saving {part * 100:.0f}%")

        def work():
            try:
                self.take.render(path, start, end, report, self.app.config["hardware"])
                GLib.idle_add(finished, None)
            except Exception as error:
                GLib.idle_add(finished, error)

        def finished(error):
            self.trim.set_sensitive(True)
            self.trim.set_label("Save the trim")
            if error:
                self.notice.show_text(f"The trim did not work. Your full recording is safe. {error}")
                self._look(self.strip.start)
            else:
                self.app.show_done(path, self.take, part=(start, end))
            return GLib.SOURCE_REMOVE

        threading.Thread(target=work, daemon=False).start()

    def _full_path(self):
        return self.path.with_name(self.path.stem.removesuffix(" trimmed") + ".mp4")

    def _undo_trim(self):
        self.player.close()
        self.path.unlink(missing_ok=True)
        self.app.show_done(self._full_path(), self.take)

    # Other takes ----------------------------------------------------------

    def _fill_others(self):
        while child := self.others.get_first_child():
            self.others.remove(child)
        takes = [t for t in self.app.other_takes() if t.folder != self.take.folder]
        if not takes:
            return
        self.others.append(Gtk.Label(label="Earlier takes", xalign=0, css_classes=["heading"], margin_top=8))
        for take in takes:
            line = Gtk.Box(spacing=6, css_classes=["row"])
            line.append(Gtk.Label(label=f"{take.folder.name[11:16].replace('.', ':')}   {clock(take.seconds)}, "
                                        f"{size_words(take.bytes)}", xalign=0, hexpand=True))
            line.append(worded("Use this one", lambda t=take: self._use(t)))
            line.append(button("user-trash-symbolic", "Delete this take", lambda t=take: self._delete(t), "flat"))
            self.others.append(line)

    def _use(self, take):
        self.player.close()
        self.app.save_take(take)

    def _delete(self, take):
        take.delete()
        self._fill_others()

    # Hand over ------------------------------------------------------------

    def _content(self):
        files = Gdk.FileList.new_from_list([Gio.File.new_for_path(str(self.path))])
        return Gdk.ContentProvider.new_for_value(files)

    def _copy(self):
        self.get_clipboard().set_content(self._content())
        self.copy.set_label("Copied")
        GLib.timeout_add(1500, lambda: self.copy.set_label("Copy file"))

    def _folder(self):
        def finished(source, result):
            try:
                source.open_containing_folder_finish(result)
            except GLib.Error:
                self.notice.show_text(f"No file app could open it. The file is {self.path}")
        Gtk.FileLauncher(file=Gio.File.new_for_path(str(self.path))).open_containing_folder(self, None, finished)

    def _again(self):
        self.close()
        self.app.show_panel()

    def _closed(self, *_):
        self.player.close()
        return False
