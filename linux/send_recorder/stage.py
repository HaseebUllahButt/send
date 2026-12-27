"""What appears over the desktop: the face bubble and the countdown.

With layer shell (niri, Sway, Hyprland, KDE) this is one clear sheet over the whole
screen. Only the bubble takes clicks, everything else goes to the apps below.
Because the sheet never moves, dragging is smooth.
"""

import cairo

from .camera import SIDE
from .toolkit import Gdk, GLib, Graphene, Gsk, Gtk, Layer, Pango, monitor_named

MARGIN = 28
SNAP = 60
SMALLEST, LARGEST = 100, 560
CORNERS = {"top-left": (0, 0), "top-right": (1, 0), "bottom-left": (0, 1), "bottom-right": (1, 1)}


def rect(x, y, w, h):
    return Graphene.Rect().init(x, y, w, h)


def color(text):
    value = Gdk.RGBA()
    value.parse(text)
    return value


def radius_of(shape, size):
    return {"circle": size / 2, "rounded": size * 0.18, "square": size * 0.02}[shape]


def rounded(bounds, radius):
    shape = Gsk.RoundedRect()
    shape.init_from_rect(bounds, radius)
    return shape


def draw_face(snapshot, texture, x, y, size, shape, mirror, shadow=True):
    bounds = rect(x, y, size, size)
    outline = rounded(bounds, radius_of(shape, size))
    if shadow:
        snapshot.append_outset_shadow(outline, color("rgba(0,0,0,0.28)"), 0, size * 0.02, 0, size * 0.07)
    snapshot.push_rounded_clip(outline)
    if texture is None:
        snapshot.append_color(color("#3a3835"), bounds)
    elif mirror:
        snapshot.save()
        snapshot.translate(Graphene.Point().init(x + size, y))
        snapshot.scale(-1, 1)
        snapshot.append_scaled_texture(texture, Gsk.ScalingFilter.TRILINEAR, rect(0, 0, size, size))
        snapshot.restore()
    else:
        snapshot.append_scaled_texture(texture, Gsk.ScalingFilter.TRILINEAR, bounds)
    snapshot.pop()


def texture_from(pixels_data):
    return Gdk.MemoryTexture.new(SIDE, SIDE, Gdk.MemoryFormat.B8G8R8A8_PREMULTIPLIED,
                                 GLib.Bytes.new(pixels_data), SIDE * 4)


class Face:
    """Where the face is and how it looks. Shared by the bubble, the panel and the recorder."""

    def __init__(self, config):
        self.config = config
        self.data = config["face"]
        self.texture = None
        self.watchers = []

    def __getattr__(self, name):
        return self.data[name]

    def set(self, **values):
        self.data.update(values)
        self.config.save_soon()
        for watcher in self.watchers:
            watcher()

    @property
    def room(self):
        """The part of the screen the face may use: the recorded area, or all of it."""
        area = self.config["area"]
        return area if self.config["record"] == "area" and area else (0, 0, 1, 1)

    def _limits(self, width, height, scale):
        left, top, right, bottom = self.room
        size = self.data["size"] * scale
        return left * width, top * height, max(1, (right - left) * width - size), max(1, (bottom - top) * height - size)

    def place(self, width, height, scale=1.0):
        """Top left of the bubble, in a screen of this size."""
        left, top, free_x, free_y = self._limits(width, height, scale)
        margin = MARGIN * scale
        corner = CORNERS.get(self.data["corner"])
        if corner:
            return (left + (margin if corner[0] == 0 else max(0, free_x - margin)),
                    top + (margin if corner[1] == 0 else max(0, free_y - margin)))
        return left + self.data["x"] * free_x, top + self.data["y"] * free_y

    def move_to(self, x, y, width, height, scale=1.0, snap=False):
        left, top, free_x, free_y = self._limits(width, height, scale)
        x, y = min(max(x - left, 0), free_x), min(max(y - top, 0), free_y)
        corner = None
        if snap:
            for name, (cx, cy) in CORNERS.items():
                at_x = MARGIN * scale if cx == 0 else free_x - MARGIN * scale
                at_y = MARGIN * scale if cy == 0 else free_y - MARGIN * scale
                if abs(x - at_x) < SNAP * scale and abs(y - at_y) < SNAP * scale:
                    corner = name
        self.set(x=x / free_x, y=y / free_y, corner=corner)

    def resize(self, size):
        self.set(size=int(min(LARGEST, max(SMALLEST, size))))


class Stage(Gtk.Widget):
    """Draws the bubble and the countdown on the clear sheet."""

    def __init__(self, face):
        super().__init__(hexpand=True, vexpand=True)
        self.face = face
        self.number = 0
        self.shown = None  # where the bubble is drawn now, while it glides to its place
        self.dragging = False
        self.glide = 0
        self.scrolled = 0.0
        self.region_done = None
        face.watchers.append(self._changed)

        drag = Gtk.GestureDrag()
        drag.connect("drag-begin", self._drag_begin)
        drag.connect("drag-update", self._drag_update)
        drag.connect("drag-end", self._drag_end)
        self.add_controller(drag)
        scroll = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.VERTICAL)
        scroll.connect("scroll", self._scroll)
        self.add_controller(scroll)
        self.set_cursor_from_name("grab")

    # Place and size -------------------------------------------------------

    def target(self):
        return self.face.place(self.get_width(), self.get_height())

    def _changed(self):
        if self.dragging or self.shown is None:
            self.shown = self.target()
        elif not self.glide:
            self.glide = self.add_tick_callback(self._glide)
        self.queue_draw()
        self.update_region()

    def _glide(self, *_):
        x, y = self.target()
        dx, dy = x - self.shown[0], y - self.shown[1]
        self.queue_draw()
        if abs(dx) + abs(dy) < 1 or self.dragging:
            self.glide = 0
            if not self.dragging:
                self.shown = (x, y)
            return GLib.SOURCE_REMOVE
        self.shown = (self.shown[0] + dx * 0.28, self.shown[1] + dy * 0.28)
        return GLib.SOURCE_CONTINUE

    def bubble_visible(self):
        return self.face.visible and self.face.texture is not None

    def update_region(self, force=False):
        native = self.get_native()
        surface = native.get_surface() if native else None
        if not surface or not self.get_width():
            return
        if self.dragging:
            area = (0, 0, self.get_width(), self.get_height())
        elif self.bubble_visible():
            x, y = self.target()
            area = (int(x), int(y), int(self.face.size), int(self.face.size))
        else:
            area = None
        if force or area != self.region_done:
            self.region_done = area
            surface.set_input_region(cairo.Region(cairo.RectangleInt(*area)) if area else cairo.Region())

    # Drawing --------------------------------------------------------------

    def do_snapshot(self, snapshot):
        width, height = self.get_width(), self.get_height()
        if self.shown is None:
            self.shown = self.target()
        area = self.face.room
        if self.face.config["record"] == "area" and self.face.config["area"]:
            # A thin line just outside the area, so it is not in the video.
            box = rect(area[0] * width - 4, area[1] * height - 4,
                       (area[2] - area[0]) * width + 8, (area[3] - area[1]) * height + 8)
            snapshot.append_border(rounded(box, 6), [2] * 4, [color("rgba(200,64,47,0.95)")] * 4)
        if self.bubble_visible():
            draw_face(snapshot, self.face.texture, *self.shown, self.face.size, self.face.shape, self.face.mirror)
        if self.number:
            size = 176
            x, y = (width - size) / 2, (height - size) / 2
            snapshot.push_rounded_clip(rounded(rect(x, y, size, size), size / 2))
            snapshot.append_color(color("rgba(33,31,29,0.88)"), rect(x, y, size, size))
            snapshot.pop()
            layout = self.create_pango_layout(str(self.number))
            font = Pango.FontDescription("Adwaita Sans, Cantarell, sans-serif Semi-Bold")
            font.set_absolute_size(88 * Pango.SCALE)
            layout.set_font_description(font)
            ink, _logical = layout.get_pixel_extents()
            snapshot.save()
            snapshot.translate(Graphene.Point().init(width / 2 - ink.x - ink.width / 2,
                                                     height / 2 - ink.y - ink.height / 2))
            snapshot.append_layout(layout, color("#ffffff"))
            snapshot.restore()

    # Hands ----------------------------------------------------------------

    def _drag_begin(self, gesture, x, y):
        self.dragging = True
        self.held = self.shown = self.shown or self.target()
        self.set_cursor_from_name("grabbing")
        self.update_region()

    def _drag_update(self, gesture, dx, dy):
        self.face.move_to(self.held[0] + dx, self.held[1] + dy, self.get_width(), self.get_height())

    def _drag_end(self, gesture, dx, dy):
        self.dragging = False
        self.set_cursor_from_name("grab")
        if abs(dx) + abs(dy) > 2:
            self.face.move_to(self.held[0] + dx, self.held[1] + dy, self.get_width(), self.get_height(), snap=True)
        self.update_region()

    def _scroll(self, _controller, _dx, dy):
        before = self.face.size
        x, y = self.target()
        self.face.resize(before - dy * 16)
        if not self.face.corner:  # grow around the middle
            change = (before - self.face.size) / 2
            self.face.move_to(x + change, y + change, self.get_width(), self.get_height())
        return True


def paint_face(face, pixels, width, height, scale):
    """The bubble as plain pixels, for recordings of one window, where the screen bubble is not in the picture."""
    size = min(int(face.size * scale), min(width, height)) // 2 * 2
    if not (face.visible and pixels):
        return None
    source = cairo.ImageSurface.create_for_data(bytearray(pixels), cairo.FORMAT_ARGB32, SIDE, SIDE)
    target = cairo.ImageSurface(cairo.FORMAT_ARGB32, size, size)
    pen = cairo.Context(target)
    radius = radius_of(face.shape, size)
    for turn, (x, y) in enumerate(((size - radius, radius), (size - radius, size - radius),
                                   (radius, size - radius), (radius, radius))):
        pen.arc(x, y, radius, (turn - 1) * 1.5707963, turn * 1.5707963)
    pen.close_path()
    pen.clip()
    if face.mirror:
        pen.translate(size, 0)
        pen.scale(-1, 1)
    pen.scale(size / SIDE, size / SIDE)
    pen.set_source_surface(source)
    pen.get_source().set_filter(cairo.FILTER_GOOD)
    pen.paint()
    x, y = face.place(width, height, scale)
    return bytes(target.get_data()), size, size, int(x), int(y)


class AreaPicker(Gtk.Window):
    """Draw a box around the part of the screen to record."""

    def __init__(self, app, monitor, done):
        super().__init__(application=app, title="Choose an area", decorated=False)
        self.add_css_class("clear")
        self.done, self.box = done, None
        sheet = _AreaSheet(self)
        self.set_child(sheet)
        if Layer:
            Layer.init_for_window(self)
            Layer.set_namespace(self, "send-area")
            Layer.set_layer(self, Layer.Layer.OVERLAY)
            Layer.set_exclusive_zone(self, -1)
            Layer.set_keyboard_mode(self, Layer.KeyboardMode.EXCLUSIVE)
            for edge in (Layer.Edge.LEFT, Layer.Edge.RIGHT, Layer.Edge.TOP, Layer.Edge.BOTTOM):
                Layer.set_anchor(self, edge, True)
            if monitor:
                Layer.set_monitor(self, monitor)
        else:
            self.fullscreen_on_monitor(monitor) if monitor else self.fullscreen()
        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", lambda _k, value, *_: self.finish(None) if value == Gdk.KEY_Escape else False)
        self.add_controller(keys)

    def finish(self, box):
        self.done(box)
        self.destroy()
        return True


class _AreaSheet(Gtk.Widget):
    def __init__(self, window):
        super().__init__(hexpand=True, vexpand=True)
        self.window, self.box = window, None
        drag = Gtk.GestureDrag()
        drag.connect("drag-begin", lambda _g, x, y: setattr(self, "start", (x, y)))
        drag.connect("drag-update", self._update)
        drag.connect("drag-end", self._end)
        self.add_controller(drag)
        self.set_cursor_from_name("crosshair")

    def _update(self, _gesture, dx, dy):
        x, y = self.start
        xs, ys = sorted((x, x + dx)), sorted((y, y + dy))
        self.box = [max(0, xs[0]), max(0, ys[0]), min(self.get_width(), xs[1]), min(self.get_height(), ys[1])]
        self.queue_draw()

    def _end(self, _gesture, dx, dy):
        self._update(_gesture, dx, dy)
        left, top, right, bottom = self.box
        if right - left < 160 or bottom - top < 120:
            self.box = None  # too small to be meant
            self.queue_draw()
            return
        w, h = self.get_width(), self.get_height()
        self.window.finish([left / w, top / h, right / w, bottom / h])

    def do_snapshot(self, snapshot):
        width, height = self.get_width(), self.get_height()
        shade = color("rgba(20,18,17,0.5)")
        if not self.box:
            snapshot.append_color(shade, rect(0, 0, width, height))
            words = self.create_pango_layout("Drag a box around the part to record. Press Esc to cancel.")
        else:
            left, top, right, bottom = self.box
            for part in ((0, 0, width, top), (0, bottom, width, height - bottom),
                         (0, top, left, bottom - top), (right, top, width - right, bottom - top)):
                snapshot.append_color(shade, rect(*part))
            snapshot.append_border(rounded(rect(left, top, right - left, bottom - top), 0), [2] * 4,
                                   [color("#ffffff")] * 4)
            words = self.create_pango_layout(f"{right - left:.0f} × {bottom - top:.0f}")
        font = Pango.FontDescription("sans-serif Semi-Bold")
        font.set_absolute_size(20 * Pango.SCALE)
        words.set_font_description(font)
        _ink, size = words.get_pixel_extents()
        middle = (width / 2, height / 2) if not self.box else (
            (self.box[0] + self.box[2]) / 2, (self.box[1] + self.box[3]) / 2)
        x, y = middle[0] - size.width / 2, middle[1] - size.height / 2
        snapshot.push_rounded_clip(rounded(rect(x - 16, y - 10, size.width + 32, size.height + 20), 12))
        snapshot.append_color(color("rgba(33,31,29,0.9)"), rect(x - 16, y - 10, size.width + 32, size.height + 20))
        snapshot.pop()
        snapshot.save()
        snapshot.translate(Graphene.Point().init(x, y))
        snapshot.append_layout(words, color("#ffffff"))
        snapshot.restore()


class StageWindow(Gtk.Window):
    def __init__(self, app, face, monitor_name):
        super().__init__(application=app, title="Send face", decorated=False)
        self.add_css_class("clear")
        self.stage = Stage(face)
        self.placed_for = None
        self.set_child(self.stage)
        Layer.init_for_window(self)
        Layer.set_namespace(self, "send-face")
        Layer.set_layer(self, Layer.Layer.OVERLAY)
        Layer.set_exclusive_zone(self, -1)
        Layer.set_keyboard_mode(self, Layer.KeyboardMode.NONE)
        for edge in (Layer.Edge.LEFT, Layer.Edge.RIGHT, Layer.Edge.TOP, Layer.Edge.BOTTOM):
            Layer.set_anchor(self, edge, True)
        monitor = monitor_named(monitor_name)
        if monitor:
            Layer.set_monitor(self, monitor)
        self.connect("realize", lambda *_: self.get_surface().connect(
            "layout", lambda *_: GLib.idle_add(self._placed)))

    def _placed(self):
        size = (self.stage.get_width(), self.stage.get_height())
        if size != self.placed_for and not self.stage.dragging:
            self.placed_for = size
            self.stage.shown = None
        self.stage.update_region(force=True)
        self.stage.queue_draw()
        return GLib.SOURCE_REMOVE

    def refresh(self):
        self.stage.queue_draw()
        self.stage.update_region()

    def count(self, number):
        self.stage.number = number
        self.stage.queue_draw()
