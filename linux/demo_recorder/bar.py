"""The control bar, on a layer that niri can keep out of the video."""

from .toolkit import GLib, Gtk, Layer


def clock(seconds):
    seconds = int(seconds + 0.001)
    return f"{seconds // 60}:{seconds % 60:02d}"


def button(icon, tip, action, *classes):
    made = Gtk.Button(icon_name=icon, tooltip_text=tip, valign=Gtk.Align.CENTER)
    made.update_property([Gtk.AccessibleProperty.LABEL], [tip])
    made.connect("clicked", lambda *_: action())
    for name in classes:
        made.add_css_class(name)
    return made


def worded(words, action, *classes):
    made = Gtk.Button(label=words, valign=Gtk.Align.CENTER, css_classes=list(classes))
    made.connect("clicked", lambda *_: action())
    return made


class Level(Gtk.Widget):
    """Five small bars that follow the voice. A line through them means muted."""

    BARS = 5

    def __init__(self):
        super().__init__(width_request=34, height_request=20, valign=Gtk.Align.CENTER)
        self.add_css_class("level")
        self.value = 0.0
        self.muted = False

    def set(self, value, muted=False):
        self.value = 0 if muted else max(value, self.value * 0.75)
        self.muted = muted
        self.queue_draw()

    def do_snapshot(self, snapshot):
        from .stage import rect, rounded
        ink = self.get_color()
        high = self.get_height()
        step = self.get_width() / self.BARS
        for index in range(self.BARS):
            shape = (0.55, 0.85, 1.0, 0.8, 0.5)[index]
            tall = max(4, high * min(1, self.value * 1.25) * shape)
            box = rect(index * step + step * 0.2, (high - tall) / 2, step * 0.6, tall)
            paint = ink.copy()
            paint.alpha = ink.alpha * (0.9 if self.value > 0.06 else 0.35)
            snapshot.push_rounded_clip(rounded(box, step * 0.3))
            snapshot.append_color(paint, box)
            snapshot.pop()
        if self.muted:
            snapshot.append_color(ink, rect(0, high / 2 - 1, self.get_width(), 2))


class RewindView(Gtk.Box):
    """Pick the moment to go back to, with a picture of it."""

    def __init__(self, take, go, cancel):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=8, css_classes=["rewind"])
        from .player import Player
        self.take, self.total = take, take.seconds
        self.player = Player(take["size"][0] / take["size"][1], 400)
        self.append(self.player)
        line = Gtk.Box(spacing=10)
        self.time = Gtk.Label(css_classes=["time"], width_chars=5)
        self.slider = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, 0, max(self.total, 0.1), 0.1)
        self.slider.set_hexpand(True)
        for mark in take["markers"]:
            self.slider.add_mark(mark, Gtk.PositionType.BOTTOM, None)
        self.slider.connect("value-changed", self._moved)
        line.append(self.time)
        line.append(self.slider)
        self.append(line)
        quick = Gtk.Box(spacing=6, homogeneous=True)
        for back in (5, 10, 30):
            made = worded(f"Back {back} s", lambda b=back: self.jump(self.total - b))
            made.set_sensitive(self.total > back)
            quick.append(made)
        last = worded("Last mark", lambda: self.jump(take["markers"][-1]))
        last.set_sensitive(bool(take["markers"]))
        quick.append(last)
        self.append(quick)
        end = Gtk.Box(spacing=6, homogeneous=True)
        end.append(worded("Cancel", cancel))
        self.go = worded("Record from here", lambda: go(self.slider.get_value()), "record")
        end.append(self.go)
        self.append(end)
        self.jump(self.total - 5 if self.total > 5 else 0)
        self._moved()

    def jump(self, seconds):
        self.slider.set_value(max(0, seconds))

    def _moved(self, *_):
        at = self.slider.get_value()
        self.time.set_label(clock(at))
        file, inside = self.take.locate(at)
        if file:
            self.player.show_at(file, inside)


class Bar(Gtk.Window):
    """The bar is a pop-up that hangs from a window of one pixel.

    niri can keep a layer out of recordings, but it paints a black box in its place.
    It leaves out pop-ups with no box, so only one black pixel is left, at the edge.
    """

    def __init__(self, app, monitor):
        super().__init__(application=app, title="Controls", decorated=False)
        from .panel import Notice
        self.app = app
        self.add_css_class("clear")
        self.set_default_size(1, 1)
        anchor = Gtk.Box(width_request=1, height_request=1)
        self.set_child(anchor)
        if Layer:
            Layer.init_for_window(self)
            Layer.set_namespace(self, "demo-recorder-private")
            Layer.set_layer(self, Layer.Layer.OVERLAY)
            Layer.set_exclusive_zone(self, -1)
            Layer.set_keyboard_mode(self, Layer.KeyboardMode.NONE)
            Layer.set_anchor(self, Layer.Edge.BOTTOM, True)
            if monitor:
                Layer.set_monitor(self, monitor)

        row = Gtk.Box(spacing=4)
        self.time = Gtk.Label(label="0:00", width_chars=5, css_classes=["time"])
        self.level = Level()
        self.mute = Gtk.Button(child=self.level, tooltip_text="Mute", css_classes=["wide"])
        self.mute.connect("clicked", lambda *_: app.mute())
        self.pause = button("media-playback-pause-symbolic", "Pause", app.pause_or_continue)
        self.rewind = button("media-seek-backward-symbolic", "Go back and record again", app.rewind)
        self.restart = button("view-refresh-symbolic", "Start again. This take is kept", app.restart)
        self.menu = Gtk.MenuButton(icon_name="view-more-symbolic", tooltip_text="More", valign=Gtk.Align.CENTER)
        self.menu.set_popover(self._menu())
        finish = worded("Finish", app.stop, "record")
        for item in (self.time, self.mute, self.pause, self.rewind, self.restart, self.menu, finish):
            row.append(item)
        self.row = row
        self.notice = Notice()
        self.body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.body.append(self.notice)
        self.body.append(row)
        self.view = None
        self.popover = Gtk.Popover(has_arrow=False, autohide=False, position=Gtk.PositionType.TOP, child=self.body)
        self.popover.add_css_class("bar")
        self.popover.set_offset(0, -24)
        self.popover.set_parent(anchor)

    def _menu(self):
        from .panel import face_controls
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, css_classes=["more"])
        box.append(face_controls(self.app.face))
        self.undo = worded("Undo the last rewind", self._then(self.app.undo), "flat")
        self.mark = worded("Mark this point", self._then(self.app.mark), "flat")
        for made in (self.mark, self.undo, worded("Delete this take", self._then(self.app.discard), "flat")):
            made.get_child().set_xalign(0)
            box.append(made)
        return Gtk.Popover(child=box, has_arrow=False, css_classes=["bar"])

    def _then(self, action):
        def run():
            self.menu.popdown()
            action()
        return run

    def show_rewind(self, take, go, cancel):
        self.hide_rewind()
        self.view = RewindView(take, go, cancel)
        self.body.insert_child_after(self.view, self.notice)
        self.row.set_visible(False)

    def hide_rewind(self):
        if self.view:
            self.view.player.close()
            self.body.remove(self.view)
            self.view = None
        self.row.set_visible(True)

    def reveal(self, shown):
        if shown:
            self.present()
            GLib.idle_add(lambda: self.popover.popup() if self.get_visible() else None)
        else:
            self.menu.popdown()
            self.popover.popdown()
            self.set_visible(False)

    def update(self, seconds, planned, level, paused, muted, can_undo):
        self.time.set_label(clock(seconds))
        left = planned - seconds
        for name, on in (("near", 0 < left <= 30), ("over", left <= 0)):
            (self.time.add_css_class if planned and on else self.time.remove_css_class)(name)
        self.time.set_tooltip_text(f"Planned length: {clock(planned)}" if planned else None)
        self.level.set(level, muted)
        self.mute.set_tooltip_text("Unmute" if muted else "Mute")
        self.pause.set_icon_name("media-record-symbolic" if paused else "media-playback-pause-symbolic")
        self.pause.set_tooltip_text("Continue" if paused else "Pause")
        self.undo.set_visible(can_undo)

    def destroy(self):
        self.hide_rewind()
        self.popover.unparent()
        super().destroy()
