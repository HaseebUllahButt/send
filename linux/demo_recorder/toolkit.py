"""Loads GTK the right way for this desktop, and says what the desktop can do."""

import ctypes
import os

import gi


def _load_layer_shell():
    # It has to be loaded before the Wayland library, or it does nothing.
    for name in ("libgtk4-layer-shell.so.0", "libgtk4-layer-shell.so"):
        try:
            ctypes.CDLL(name)
            gi.require_version("Gtk4LayerShell", "1.0")
            return True
        except (OSError, ValueError):
            continue
    return False


_desktop = os.environ.get("XDG_CURRENT_DESKTOP", "").upper()
_layer = bool(os.environ.get("WAYLAND_DISPLAY")) and "GNOME" not in _desktop and _load_layer_shell()
if os.environ.get("WAYLAND_DISPLAY") and not _layer and os.environ.get("DISPLAY"):
    # A Wayland window cannot place itself. Through X11 it can, and GNOME includes that.
    os.environ.setdefault("GDK_BACKEND", "x11")

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, GLib, Graphene, Gsk, Gtk, Pango  # noqa: E402,F401

Adw.init()

if _layer:
    from gi.repository import Gtk4LayerShell as Layer  # noqa: E402
    if not Layer.is_supported():
        Layer = None
else:
    Layer = None

X11 = Layer is None and type(Gdk.Display.get_default()).__name__ == "X11Display"


def monitors():
    return list(Gdk.Display.get_default().get_monitors())


def monitor_named(name):
    found = monitors()
    return next((m for m in found if m.get_connector() == name), found[0] if found else None)


def pixels(monitor):
    """Real size in pixels. The desktop size times the scale can be off by one, so make it even."""
    area = monitor.get_geometry()
    scale = monitor.get_scale() if hasattr(monitor, "get_scale") else monitor.get_scale_factor()
    return round(area.width * scale / 2) * 2, round(area.height * scale / 2) * 2
