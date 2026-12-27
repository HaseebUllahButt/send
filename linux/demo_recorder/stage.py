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

    def place(self, width, height, scale=1.0):
        """Top left of the bubble, in a screen of this size."""
        size = self.data["size"] * scale
        margin = MARGIN * scale
        corner = CORNERS.get(self.data["corner"])
        if corner:
            return (margin if corner[0] == 0 else width - size - margin,
                    margin if corner[1] == 0 else height - size - margin)
        return self.data["x"] * (width - size), self.data["y"] * (height - size)

    def move_to(self, x, y, width, height, scale=1.0, snap=False):
        size = self.data["size"] * scale
        free_x, free_y = max(1, width - size), max(1, height - size)
        x, y = min(max(x, 0), free_x), min(max(y, 0), free_y)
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

    def __init__(self, face, on_double_click):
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
        click = Gtk.GestureClick()
        click.connect("released", lambda _g, count, *_: on_double_click() if count == 2 else None)
        self.add_controller(click)
        click.group(drag)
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


class StageWindow(Gtk.Window):
    def __init__(self, app, face, monitor_name, on_double_click):
        super().__init__(application=app, title="Demo Recorder face", decorated=False)
        self.add_css_class("clear")
        self.stage = Stage(face, on_double_click)
        self.placed_for = None
        self.set_child(self.stage)
        Layer.init_for_window(self)
        Layer.set_namespace(self, "demo-recorder-face")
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
