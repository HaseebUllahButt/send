"""The control bar, on a layer that niri can keep out of the video."""

from .toolkit import Gtk, Layer, GLib


def clock(seconds):
    seconds = int(seconds)
    return f"{seconds // 60}:{seconds % 60:02d}"


def button(icon, tip, action, *classes):
    made = Gtk.Button(icon_name=icon, tooltip_text=tip, valign=Gtk.Align.CENTER)
    made.update_property([Gtk.AccessibleProperty.LABEL], [tip])
    made.connect("clicked", lambda *_: action())
    for name in classes:
        made.add_css_class(name)
    return made


class Level(Gtk.Widget):
    """Five small bars that follow the voice."""

    BARS = 5

    def __init__(self):
        super().__init__(width_request=34, height_request=20, valign=Gtk.Align.CENTER)
        self.add_css_class("level")
        self.value = 0.0

    def set(self, value):
        self.value = max(value, self.value * 0.75)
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


class Bar(Gtk.Window):
    """The bar is a pop-up that hangs from a window of one pixel.

    niri can keep a layer out of recordings, but it paints a black box in its place.
    It leaves out pop-ups with no box, so only one black pixel is left, off the edge.
    """

    def __init__(self, app, actions, monitor):
        super().__init__(application=app, title="Demo Recorder controls", decorated=False)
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

        from .panel import Notice
        row = Gtk.Box(spacing=6)
        self.time = Gtk.Label(label="0:00", width_chars=5, css_classes=["time"])
        self.level = Level()
        self.pause = button("media-playback-pause-symbolic", "Pause", actions["pause"])
        self.mute = button("microphone-sensitivity-high-symbolic", "Mute", actions["mute"])
        self.restart = button("view-refresh-symbolic", "Start again", actions["restart"])
        self.discard = button("user-trash-symbolic", "Delete this recording", actions["discard"])
        self.stop = Gtk.Button(label="Finish", css_classes=["record"], valign=Gtk.Align.CENTER)
        self.stop.connect("clicked", lambda *_: actions["stop"]())
        for item in (self.time, self.level, self.mute, self.pause, self.restart, self.discard, self.stop):
            row.append(item)
        self.popover = Gtk.Popover(has_arrow=False, autohide=False, position=Gtk.PositionType.TOP)
        self.popover.add_css_class("bar")
        self.notice = Notice()
        both = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        both.append(self.notice)
        both.append(row)
        self.popover.set_child(both)
        self.popover.set_offset(0, -24)
        self.popover.set_parent(anchor)

    def reveal(self, shown):
        if shown:
            self.present()
            GLib.idle_add(lambda: self.popover.popup() if self.get_visible() else None)
        else:
            self.popover.popdown()
            self.set_visible(False)

    def update(self, seconds, planned, level, paused, muted):
        self.time.set_label(clock(seconds))
        left = planned - seconds
        for name, on in (("near", 0 < left <= 30), ("over", left <= 0)):
            (self.time.add_css_class if planned and on else self.time.remove_css_class)(name)
        self.time.set_tooltip_text(f"Planned length: {clock(planned)}" if planned else None)
        self.level.set(0 if muted else level)
        self.pause.set_icon_name("media-playback-start-symbolic" if paused else "media-playback-pause-symbolic")
        self.pause.set_tooltip_text("Continue" if paused else "Pause")
        self.mute.set_icon_name("microphone-sensitivity-muted-symbolic" if muted
                                else "microphone-sensitivity-high-symbolic")
        self.mute.set_tooltip_text("Unmute" if muted else "Mute")
