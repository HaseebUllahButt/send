"""The few things only X11 can do: place a window, keep it on top, list windows, see clicks."""

import ctypes
import ctypes.util
import os

_x = None


def lib():
    global _x
    if _x is None:
        _x = ctypes.CDLL("libX11.so.6")
        _x.XOpenDisplay.restype = ctypes.c_void_p
        _x.XInternAtom.restype = ctypes.c_ulong
        _x.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
        _x.XDefaultRootWindow.restype = ctypes.c_ulong
        _x.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
        # A window can close while we ask about it. That must not end the app.
        _x.keep = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)(lambda *_: 0)
        _x.XSetErrorHandler(_x.keep)
    return _x


class Screen:
    def __init__(self):
        self.x = lib()
        self.display = ctypes.c_void_p(self.x.XOpenDisplay(os.environ.get("DISPLAY", "").encode() or None))
        if not self.display.value:
            raise RuntimeError("There is no X11 display.")
        self.root = ctypes.c_ulong(self.x.XDefaultRootWindow(self.display))

    def atom(self, name):
        return ctypes.c_ulong(self.x.XInternAtom(self.display, name.encode(), 0))

    def read(self, window, name, size):
        """A property as a list of numbers (size 32) or as text (size 8)."""
        kind, form = ctypes.c_ulong(), ctypes.c_int()
        count, left, data = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ubyte)()
        self.x.XGetWindowProperty(self.display, ctypes.c_ulong(window), self.atom(name), ctypes.c_long(0),
                                  ctypes.c_long(4096), 0, ctypes.c_ulong(0), ctypes.byref(kind), ctypes.byref(form),
                                  ctypes.byref(count), ctypes.byref(left), ctypes.byref(data))
        if not count.value or form.value != size:
            return [] if size == 32 else ""
        if size == 8:
            found = bytes(data[:count.value]).decode("utf-8", "replace")
        else:
            longs = ctypes.cast(data, ctypes.POINTER(ctypes.c_ulong))
            found = [longs[n] for n in range(count.value)]
        self.x.XFree(data)
        return found

    def close(self):
        self.x.XCloseDisplay(self.display)


def windows():
    """[(id, name)]"""
    screen = Screen()
    try:
        found = []
        for window in screen.read(screen.root.value, "_NET_CLIENT_LIST", 32):
            name = screen.read(window, "_NET_WM_NAME", 8) or screen.read(window, "WM_NAME", 8)
            if name and screen.read(window, "_NET_WM_PID", 32) != [os.getpid()]:
                found.append((str(window), name))
        return found
    finally:
        screen.close()
