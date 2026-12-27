"""The options: put your face on the small screen, and pick what to record with."""

from . import screen, x11
from .bar import Level, button
from .camera import cameras, microphones
from .settings import Settings
from .stage import LARGEST, SMALLEST, draw_face, rect, rounded
from .toolkit import Adw, Gio, GLib, Gtk, Pango, monitor_named, monitors


class Notice(Gtk.Box):
    """A message with a close button that is always there."""

    def __init__(self):
        super().__init__(css_classes=["notice"], visible=False, spacing=6)
        self.text = Gtk.Label(wrap=True, xalign=0, hexpand=True, max_width_chars=36, selectable=False)
        self.append(self.text)
        self.append(button("window-close-symbolic", "Close this message", lambda: self.set_visible(False)))

    def show_text(self, text):
        self.text.set_label(text)
        self.set_visible(True)


class MiniScreen(Gtk.Widget):
    """Your screen, small. Drag the face to where it should be."""

    def __init__(self, face, config):
        super().__init__(css_classes=["mini"], hexpand=True)
        self.face, self.config = face, config
        self.ratio = 16 / 9
        self.real = 1600
        face.watchers.append(self.queue_draw)
        drag = Gtk.GestureDrag()
        drag.connect("drag-begin", self._begin)
        drag.connect("drag-update", lambda _g, x, y: self._move(x, y, False))
        drag.connect("drag-end", lambda _g, x, y: self._move(x, y, True))
        self.add_controller(drag)
        self.set_cursor_from_name("grab")
        self.set_tooltip_text("Drag your face to any place")

    def fit(self, monitor):
        area = monitor.get_geometry()
        self.ratio, self.real = area.width / area.height, area.width
        self.queue_resize()

    @property
    def scale(self):
        return self.get_width() / self.real

    def do_get_request_mode(self):
        return Gtk.SizeRequestMode.HEIGHT_FOR_WIDTH

    def do_measure(self, orientation, for_size):
        if orientation == Gtk.Orientation.HORIZONTAL:
            return 200, 352, -1, -1
        height = round((for_size if for_size > 0 else 352) / self.ratio)
        return height, height, -1, -1

    def _begin(self, _gesture, x, y):
        width, height = self.get_width(), self.get_height()
        left, top = self.face.place(width, height, self.scale)
        size = self.face.size * self.scale
        if not (left <= x <= left + size and top <= y <= top + size):
            left, top = x - size / 2, y - size / 2
            self.face.move_to(left, top, width, height, self.scale)
        self.held = (left, top)

    def _move(self, dx, dy, snap):
        self.face.move_to(self.held[0] + dx, self.held[1] + dy, self.get_width(), self.get_height(),
                          self.scale, snap=snap)

    def do_snapshot(self, snapshot):
        width, height = self.get_width(), self.get_height()
        ink = self.get_color()

        def paint(strength):
            made = ink.copy()
            made.alpha = strength
            return made

        snapshot.push_rounded_clip(rounded(rect(0, 0, width, height), 12))
        snapshot.append_color(paint(0.09), rect(0, 0, width, height))
        area = self.config["area"]
        if self.config["record"] == "area" and area:
            left, top, right, bottom = area
            snapshot.append_color(paint(0.12), rect(left * width, top * height,
                                                    (right - left) * width, (bottom - top) * height))
        if self.face.visible:
            x, y = self.face.place(width, height, self.scale)
            draw_face(snapshot, self.face.texture, x, y, self.face.size * self.scale,
                      self.face.shape, self.face.mirror, shadow=False)
        snapshot.pop()


def picker(pairs, chosen, changed):
    """A drop-down of (value, words) that shortens long names."""
    menu = Gtk.StringList.new([words for _value, words in pairs])
    drop = Gtk.DropDown(model=menu, hexpand=True, valign=Gtk.Align.CENTER)
    factory = Gtk.SignalListItemFactory()

    def setup(_f, item):
        item.set_child(Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END, max_width_chars=26))

    factory.connect("setup", setup)
    factory.connect("bind", lambda _f, item: item.get_child().set_label(item.get_item().get_string()))
    drop.set_factory(factory)
    values = [value for value, _words in pairs]
    drop.set_selected(values.index(chosen) if chosen in values else 0)
    drop.connect("notify::selected", lambda *_: changed(values[drop.get_selected()]))
    return drop


def row(words, *widgets):
    made = Gtk.Box(spacing=12, css_classes=["row"])
    made.append(Gtk.Label(label=words, xalign=0))
    for widget in widgets:
        made.append(widget)
    return made


def face_controls(face):
    """Shape, size, mirror and show, in one row."""
    line = Gtk.Box(spacing=6, css_classes=["shapes"])
    toggles, first = [], None

    def follow():
        for toggle, wanted in toggles:
            if toggle.get_active() != wanted():
                toggle.set_active(wanted())
        if abs(size.get_value() - face.size) >= 1:
            size.set_value(face.size)

    for shape, words in (("circle", "Circle"), ("rounded", "Rounded"), ("square", "Square")):
        toggle = Gtk.ToggleButton(tooltip_text=words, css_classes=["flat"])
        toggle.set_child(Gtk.Box(css_classes=["shape", shape], halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER))
        if first:
            toggle.set_group(first)
        first = first or toggle
        toggle.connect("toggled", lambda t, s=shape: face.set(shape=s)
                       if t.get_active() and face.shape != s else None)
        toggles.append((toggle, lambda s=shape: face.shape == s))
        line.append(toggle)
    size = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, SMALLEST, LARGEST, 10)
    size.set_hexpand(True)
    size.set_size_request(110, -1)
    size.set_tooltip_text("Size")
    size.connect("value-changed", lambda s: face.resize(s.get_value())
                 if abs(s.get_value() - face.size) >= 1 else None)
    line.append(size)
    for icon, words, key in (("object-flip-horizontal-symbolic", "Mirror", "mirror"),
                             ("view-reveal-symbolic", "Show my face", "visible")):
        toggle = Gtk.ToggleButton(icon_name=icon, tooltip_text=words, css_classes=["flat"])
        toggle.connect("toggled", lambda t, k=key: face.set(**{k: t.get_active()})
                       if face.data[k] != t.get_active() else None)
        toggles.append((toggle, lambda k=key: face.data[k]))
        line.append(toggle)
    follow()
    line.connect("realize", lambda *_: (face.watchers.append(follow), follow()))
    line.connect("unrealize", lambda *_: face.watchers.remove(follow))
    return line


class Panel(Adw.ApplicationWindow):
    def __init__(self, app):
        super().__init__(application=app, title="Options", resizable=False, default_width=400)
        self.app, self.config, self.face = app, app.config, app.face
        header = Adw.HeaderBar()
        header.add_css_class("flat")
        self.gear = button("emblem-system-symbolic", "More options", lambda: self.turn(True))
        self.back = button("go-previous-symbolic", "Back", lambda: self.turn(False))
        self.back.set_visible(False)
        header.pack_start(self.back)
        header.pack_end(self.gear)
        self.header_title = Adw.WindowTitle(title="Options")
        header.set_title_widget(self.header_title)

        body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10, css_classes=["panel"])
        self.notice = Notice()
        body.append(self.notice)
        self.mini = MiniScreen(self.face, self.config)
        body.append(self.mini)
        body.append(face_controls(self.face))
        self.rows = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        body.append(self.rows)
        self.notes = Gtk.TextView(wrap_mode=Gtk.WrapMode.WORD_CHAR, css_classes=["notes"], accepts_tab=False,
                                  top_margin=8, bottom_margin=8, left_margin=10, right_margin=10)
        self.notes.get_buffer().set_text(self.config["notes"])
        self.notes.get_buffer().connect("changed", self._noted)
        paper = Gtk.ScrolledWindow(child=self.notes, height_request=96, hscrollbar_policy=Gtk.PolicyType.NEVER)
        opened = Gtk.Expander(label="Notes for you, never in the video", child=paper, expanded=bool(self.config["notes"]))
        body.append(opened)
        self.hint = Gtk.Label(wrap=True, xalign=0.5, justify=Gtk.Justification.CENTER,
                              max_width_chars=44, css_classes=["quiet", "caption"])
        body.append(self.hint)
        self.settings_page = Gtk.Box(css_classes=["panel"], orientation=Gtk.Orientation.VERTICAL)
        self.stack = Gtk.Stack(vhomogeneous=False, interpolate_size=True,
                               transition_type=Gtk.StackTransitionType.CROSSFADE, transition_duration=140)
        self.stack.add_named(body, "main")
        self.stack.add_named(self.settings_page, "settings")
        whole = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        whole.append(header)
        whole.append(self.stack)
        self.set_content(whole)
        self.fill()

    def turn(self, settings):
        if settings:
            while old := self.settings_page.get_first_child():
                self.settings_page.remove(old)
            self.settings_notice = Notice()
            self.settings_page.append(self.settings_notice)
            self.settings_page.append(Settings(self.app))
        self.stack.set_visible_child_name("settings" if settings else "main")
        self.gear.set_visible(not settings)
        self.back.set_visible(settings)
        self.header_title.set_title("More options" if settings else "Options")
        self.app.tell_hint()

    def _noted(self, buffer):
        self.config.put("notes", buffer.get_text(*buffer.get_bounds(), False))

    def fill(self):
        """Build the choices again, for example after a camera is plugged in."""
        while child := self.rows.get_first_child():
            self.rows.remove(child)
        config = self.config
        kind = screen.session_kind()
        ways = [("screen", "Whole screen"), ("area", "Part of the screen"), ("window", "One window")]
        self.what = picker(ways, config["record"], self._record)
        self.rows.append(row("Record", self.what))
        if config["record"] == "area":
            again = Gtk.Button(label="Choose the area", hexpand=True, valign=Gtk.Align.CENTER)
            again.connect("clicked", lambda *_: self.app.pick_area())
            self.rows.append(row("", again))
        elif config["record"] == "window" and kind in ("niri", "x11"):
            windows = screen.niri_windows() if kind == "niri" else x11.windows()
            if self.app.window not in [value for value, _name in windows]:
                self.app.window = windows[0][0] if windows else None
            self.rows.append(row("Window", picker(windows or [(None, "No window is open")], self.app.window,
                                                  lambda value: setattr(self.app, "window", value))))
        screens = [(m.get_connector(), m.get_connector()) for m in monitors()]
        if len(screens) > 1 and config["record"] != "window":
            self.rows.append(row("Screen", picker(screens, config["monitor"], self._screen)))
        found = cameras()
        automatic = found[0][1] if found else "No camera found"
        self.rows.append(row("Camera", picker(
            [("auto", automatic)] + found[1:] + [("none", "No camera")], config["camera"], self._camera)))
        self.level = Level()
        self.rows.append(row("Microphone", picker(
            [("default", "Default microphone")] + microphones() + [("none", "No microphone")],
            config["microphone"], self._microphone), self.level))
        sound = Gtk.Switch(active=config["system_sound"], valign=Gtk.Align.CENTER, halign=Gtk.Align.END, hexpand=True)
        sound.connect("notify::active", lambda s, _p: self._sound(s.get_active()))
        self.rows.append(row("Computer sound", sound))
        self.mini.fit(monitor_named(config["monitor"]))

    def _record(self, value):
        self.config.put("record", value)
        if value == "area" and not self.config["area"]:
            self.app.pick_area()
        # Build the rows again after this drop-down has closed.
        GLib.timeout_add(150, lambda: (self.fill(), self.app.changed_place()) and False)

    def _screen(self, value):
        self.config.put("monitor", value)
        self.mini.fit(monitor_named(value))
        self.app.changed_place()

    def _camera(self, value):
        self.config.put("camera", value)
        self.app.open_camera()

    def _microphone(self, value):
        self.config.put("microphone", value)
        self.app.open_sound()

    def _sound(self, value):
        self.config.put("system_sound", value)
        self.app.open_sound()
