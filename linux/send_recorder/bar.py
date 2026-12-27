"""The side bar, on a layer that niri can keep out of the video."""

from . import screen
from .keys import KEYS, add_to_niri, shortcut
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
        super().__init__(width_request=26, height_request=18, valign=Gtk.Align.CENTER)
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


class Big(Gtk.Button):
    """An icon, a short word, and the key that does the same."""

    def __init__(self, icon, words, name, action, *classes):
        super().__init__(css_classes=["big-one", *classes])
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1, valign=Gtk.Align.CENTER)
        self.icon = Gtk.Image(icon_name=icon)
        self.words = Gtk.Label(label=words, css_classes=["word"])
        self.key = Gtk.Label(css_classes=["key"])
        for item in (self.icon, self.words, self.key):
            box.append(item)
        self.set_child(box)
        self.name = name
        self.connect("clicked", lambda *_: action())
        self.say(icon, words)
        self.show_key()

    def say(self, icon, words):
        self.icon.set_from_icon_name(icon)
        self.words.set_label(words)
        self.update_property([Gtk.AccessibleProperty.LABEL], [words])

    def show_key(self):
        text = shortcut(self.name)
        self.key.set_label(text)
        self.key.set_visible(bool(text))


class Welcome(Gtk.Box):
    """The shortcut keys, shown once."""

    def __init__(self, bar):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=6, css_classes=["welcome"])
        self.bar = bar
        self.fill()

    def fill(self):
        while child := self.get_first_child():
            self.remove(child)
        top = Gtk.Box(spacing=8)
        top.append(Gtk.Label(label="Shortcut keys", xalign=0, hexpand=True, css_classes=["heading"]))
        top.append(button("window-close-symbolic", "Close", self.close))
        self.append(top)
        if shortcut("go"):
            self.append(Gtk.Label(label="They work in every app.", xalign=0))
            for name, _key, words in KEYS:
                line = Gtk.Box(spacing=16)
                line.append(Gtk.Label(label=words, xalign=0, hexpand=True))
                line.append(Gtk.Label(label=shortcut(name), css_classes=["cap"]))
                self.append(line)
            self.append(worded("Got it", self.close))
        elif screen.session_kind() == "niri":
            self.append(Gtk.Label(label="Send can add keys that work in every app, and keep this bar out of your "
                                        "videos. It adds one small file to your niri settings and makes a backup.",
                                  wrap=True, xalign=0, max_width_chars=32))
            self.append(worded("Turn it on", self._turn_on, "record"))
        else:
            self.append(Gtk.Label(label="You can set keys for Send in your desktop's keyboard settings. "
                                        "Options shows what to use.", wrap=True, xalign=0, max_width_chars=32))

    def _turn_on(self):
        good, words = add_to_niri()
        if good:
            self.bar.app.show_ready()  # a new bar, now with keys and out of the video
        else:
            self.bar.notice.show_text(words)

    def close(self):
        self.bar.app.config.put("welcomed", True)
        self.set_visible(False)
        self.bar.fit()


class Bar(Gtk.Window):
    """The slim bar at the side of the screen, there the whole time you record.

    It is a pop-up that hangs from a window of one pixel, just past the edge of the
    screen. niri can keep a layer out of recordings, but it paints a black box in its
    place. It leaves pop-ups out with no box, and the one pixel is out of sight.
    """

    def __init__(self, app, monitor, hidden_from_video):
        super().__init__(application=app, title="Send side bar", decorated=False)
        from .panel import Notice
        self.app, self.monitor = app, monitor
        self.private = hidden_from_video
        self.add_css_class("clear")
        self.add_css_class("peg")
        self.set_default_size(1, 1)
        self.anchor = Gtk.Box(width_request=1, height_request=1)
        self.set_child(self.anchor)
        if Layer:
            Layer.init_for_window(self)
            Layer.set_namespace(self, "send-private")
            Layer.set_layer(self, Layer.Layer.OVERLAY)
            Layer.set_exclusive_zone(self, -1)
            Layer.set_keyboard_mode(self, Layer.KeyboardMode.NONE)
            Layer.set_anchor(self, Layer.Edge.TOP, True)
            Layer.set_anchor(self, Layer.Edge.LEFT, True)
            if monitor:
                Layer.set_monitor(self, monitor)

        self.column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, css_classes=["column"])
        self.grip = Gtk.Box(css_classes=["grip"], halign=Gtk.Align.CENTER, tooltip_text="Drag to the other side")

        self.time = Gtk.Label(label="0:00", css_classes=["time"])
        self.level = Level()
        self.level.set_halign(Gtk.Align.CENTER)
        self.record = Big("media-record-symbolic", "Record", "go", app.start_recording, "record")
        self.options = worded("Options", app.show_panel)
        self.shut = worded("Close", app.close_send)
        self.back = Big("media-seek-backward-symbolic", "Rewind", "rewind", app.rewind)
        self.back.set_tooltip_text(f"Go back {app.config['rewind_seconds']} seconds and record on")
        self.retry = Big("view-refresh-symbolic", "Retry", "retry", app.retry)
        self.retry.set_tooltip_text("Start again. This take is kept")
        self.pause = Big("media-playback-pause-symbolic", "Pause", "toggle", app.pause_or_continue)
        self.finish = Big("media-playback-stop-symbolic", "Stop", "go", app.stop, "record")
        self.finish.set_tooltip_text("Finish and show the video")
        self.more = button("view-more-horizontal-symbolic", "More", self._toggle_menu)
        self.more.set_halign(Gtk.Align.CENTER)
        self.before = (self.record, self.options, self.shut)
        self.during = (self.time, self.back, self.retry, self.pause, self.finish, self.more)
        for item in (self.grip, self.time, self.level, self.record, self.options, self.shut, self.back, self.retry,
                     self.pause, self.finish, self.more):
            self.column.append(item)

        self.notice = Notice()
        self.notes = Gtk.Label(wrap=True, xalign=0, yalign=0, css_classes=["reading"], max_width_chars=34, width_chars=30,
                               label=app.config["notes"])
        self.menu = self._menu()
        self.view = None
        self.show_notes = True
        self.side = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, css_classes=["side"],
                            valign=Gtk.Align.CENTER)
        self.welcome = Welcome(self)
        for item in (self.notice, self.welcome, self.menu, self.notes):
            self.side.append(item)
        self.body = Gtk.Box()
        self.popover = Gtk.Popover(has_arrow=False, autohide=False, child=self.body)
        self.popover.add_css_class("bar")
        self.popover.set_parent(self.anchor)
        self.notice.connect("notify::visible", lambda *_: self.fit())
        drag = Gtk.GestureDrag()
        drag.connect("drag-update", self._drag_update)
        drag.connect("drag-end", self._drag_end)
        self.grip.add_controller(drag)
        self.grip.set_cursor_from_name("grab")
        self._place()
        self.fit()

    # Where it is ----------------------------------------------------------

    def _place(self):
        """Hang the bar from the left or right edge, at the height it was left."""
        area = self.monitor.get_geometry()
        self.at_left = self.app.config["bar"]["side"] == "left"
        self.x = -1 if self.at_left else area.width
        self.y = round(area.height * self.app.config["bar"]["height"])
        self._move()
        self.popover.set_position(Gtk.PositionType.RIGHT if self.at_left else Gtk.PositionType.LEFT)
        self.popover.set_offset(9 if self.at_left else -9, 0)
        while child := self.body.get_first_child():
            self.body.remove(child)
        for item in (self.column, self.side) if self.at_left else (self.side, self.column):
            self.body.append(item)

    def _move(self):
        if Layer:
            Layer.set_margin(self, Layer.Edge.LEFT, round(self.x))
            Layer.set_margin(self, Layer.Edge.TOP, round(self.y))

    def _drag_update(self, gesture, dx, dy):
        # The bar moves under the pointer, so each step adds what is still missing.
        self.x += dx
        self.y += dy
        self._move()

    def _drag_end(self, *_):
        area = self.monitor.get_geometry()
        half = self.popover.get_width() / 2
        middle = self.x + (half if self.at_left else -half)
        self.app.config["bar"] = {"side": "left" if middle < area.width / 2 else "right",
                                  "height": min(0.8, max(0.2, self.y / area.height))}
        self.app.config.save_soon()
        self.popover.popdown()
        self._place()
        GLib.timeout_add(60, lambda: self.popover.popup() if self.get_visible() else None)

    # What is beside it ----------------------------------------------------

    def _menu(self):
        from .panel import face_controls
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, css_classes=["more"], visible=False)
        box.append(face_controls(self.app.face))
        self.undo = worded("Undo the last rewind", self._then(self.app.undo), "flat")
        self.notes_button = worded("Show or hide my notes", self._then(self._toggle_notes), "flat")
        def keyed(words, name, action):
            made = Gtk.Button(css_classes=["flat"])
            line = Gtk.Box(spacing=16)
            text = Gtk.Label(label=words, xalign=0, hexpand=True)
            line.append(text)
            line.append(Gtk.Label(label=shortcut(name), css_classes=["cap"], visible=bool(shortcut(name))))
            made.set_child(line)
            made.connect("clicked", lambda *_: self._then(action)())
            return made, text

        mark, _words = keyed("Mark this point", "mark", self.app.mark)
        mute, self.mute_words = keyed("Mute", "mute", self.app.mute)
        box.append(mark)
        box.append(mute)
        for made in (worded("Go back to a point…", self._then(self.app.choose_rewind), "flat"),
                     worded("Go back to the last mark", self._then(lambda: self.app.rewind("mark")), "flat"),
                     self.undo, self.notes_button,
                     worded("Delete this take", self._then(self.app.discard), "flat")):
            made.get_child().set_xalign(0)
            box.append(made)
        return box

    def _then(self, action):
        def run():
            self.menu.set_visible(False)
            self.fit()
            action()
        return run

    def _toggle_menu(self):
        self.menu.set_visible(not self.menu.get_visible())
        self.fit()

    def _toggle_notes(self):
        self.show_notes = not self.show_notes
        self.fit()

    def marked(self):
        """A short sign that the mark is set."""
        self.time.add_css_class("marked")
        GLib.timeout_add(700, lambda: self.time.remove_css_class("marked"))

    def fit(self):
        """Show only what is wanted now. When the video would show the bar, keep it very small."""
        idle = self.app.idle
        small = not self.private and self.app.recording
        (self.body.add_css_class if small else self.body.remove_css_class)("small")
        for item in self.before:
            item.set_visible(idle)
        for item in self.during:
            item.set_visible(not idle)
        self.grip.set_visible(not small)
        self.more.set_visible(not idle and not small)
        self.menu.set_visible(self.menu.get_visible() and not self.view and not small and not idle)
        notes = bool(self.app.config["notes"].strip())
        self.notes_button.set_visible(notes)
        self.welcome.set_visible(idle and not self.app.config["welcomed"])
        self.notes.set_visible(self.show_notes and notes and not small and not idle and not self.view
                               and not self.menu.get_visible())
        self.side.set_visible(any(item.get_visible() for item in (self.notice, self.welcome, self.menu, self.notes))
                              or bool(self.view))

    def show_rewind(self, take, go, cancel):
        self.hide_rewind()
        self.view = RewindView(take, go, cancel)
        self.side.append(self.view)
        self.fit()

    def hide_rewind(self):
        if self.view:
            self.view.player.close()
            self.side.remove(self.view)
            self.view = None
        self.fit()

    # Showing --------------------------------------------------------------

    def reveal(self, shown=True):
        self.fit()
        if shown and not self.get_visible():
            self.present()
            GLib.idle_add(lambda: self.popover.popup() if self.get_visible() else None)
        elif not shown:
            self.popover.popdown()
            self.set_visible(False)

    def update(self, seconds, planned, level, paused, muted, can_undo):
        self.time.set_label(clock(seconds))
        left = planned - seconds
        for name, on in (("near", 0 < left <= 30), ("over", left <= 0)):
            (self.time.add_css_class if planned and on else self.time.remove_css_class)(name)
        self.time.set_tooltip_text(f"Planned length: {clock(planned)}" if planned else None)
        self.level.set(level, muted)
        self.level.set_tooltip_text("The microphone is muted" if muted else "Your microphone")
        self.mute_words.set_label("Unmute" if muted else "Mute")
        if paused:
            self.pause.say("media-record-symbolic", "Continue")
        else:
            self.pause.say("media-playback-pause-symbolic", "Pause")
        self.undo.set_visible(can_undo)

    def destroy(self):
        self.hide_rewind()
        self.popover.unparent()
        super().destroy()
