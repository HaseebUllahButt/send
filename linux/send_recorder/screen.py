"""Gets the picture of the screen, in the best way each desktop allows.

niri      asks niri directly, with no question on the screen
Wayland   asks the desktop portal, which shows its own window to pick a screen
X11       reads the screen
"""

import glob
import json
import os
import secrets
import subprocess
import threading

from .gst import GLib, Gst, Pipeline, now, on_sample

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio  # noqa: E402

FAKE = os.environ.get("SEND_FAKE", "")


def session_kind():
    if "screen" in FAKE:
        return "fake"
    if os.environ.get("WAYLAND_DISPLAY"):
        return "niri" if os.environ.get("NIRI_SOCKET") else "portal"
    return "x11"


def niri_hides_controls():
    """True when the niri settings hold the rule that keeps our controls out of videos."""
    if session_kind() != "niri":
        return False
    if "hidden" in FAKE:
        return True
    folder = os.path.expanduser(os.environ.get("XDG_CONFIG_HOME") or "~/.config") + "/niri"
    for path in glob.glob(folder + "/**/*.kdl", recursive=True):
        try:
            with open(path) as file:
                if any("send-private" in line and not line.strip().startswith("//") for line in file):
                    return True
        except OSError:
            continue
    return False


class Cancelled(Exception):
    """The person closed the screen picker."""


def _bus():
    return Gio.bus_get_sync(Gio.BusType.SESSION)


# niri ---------------------------------------------------------------------


def niri(*what):
    out = subprocess.run(["niri", "msg", "--json", *what], capture_output=True, text=True, timeout=5)
    return json.loads(out.stdout) if out.returncode == 0 else None


class NiriStream:
    NAME = "org.gnome.Mutter.ScreenCast"

    def __init__(self, target):
        self.target = target
        self.bus = _bus()
        self.session = self._call("/org/gnome/Mutter/ScreenCast", self.NAME, "CreateSession",
                                  GLib.Variant("(a{sv})", ({},)))[0]
        cursor = {"cursor-mode": GLib.Variant("u", 1)}
        if target["type"] == "window":
            options = dict(cursor, **{"window-id": GLib.Variant("t", int(target["window"]))})
            stream = self._call(self.session, self.NAME + ".Session", "RecordWindow",
                                GLib.Variant("(a{sv})", (options,)))[0]
        else:
            stream = self._call(self.session, self.NAME + ".Session", "RecordMonitor",
                                GLib.Variant("(sa{sv})", (target["monitor"], cursor)))[0]
        node = []
        done = threading.Event()
        context = GLib.MainContext.new()
        context.push_thread_default()
        try:
            def added(_c, _s, _p, _i, _n, params):
                node.append(params.unpack()[0])
                done.set()

            watch = self.bus.signal_subscribe(self.NAME, self.NAME + ".Stream", "PipeWireStreamAdded",
                                              stream, None, Gio.DBusSignalFlags.NONE, added)
            self._call(self.session, self.NAME + ".Session", "Start", None)
            timer = GLib.timeout_source_new(4000)
            timer.set_callback(lambda *_: done.set())
            timer.attach(context)
            while not done.is_set():
                context.iteration(True)
            timer.destroy()
            self.bus.signal_unsubscribe(watch)
        finally:
            context.pop_thread_default()
        if not node:
            self.close()
            raise RuntimeError("niri did not share the screen.")
        self.source = f"pipewiresrc min-buffers=4 path={node[0]}"

    def again(self):
        self.close()
        return NiriStream(self.target)

    def _call(self, path, interface, method, args):
        reply = self.bus.call_sync(self.NAME, path, interface, method, args, None,
                                   Gio.DBusCallFlags.NONE, 5000, None)
        return reply.unpack()

    def close(self):
        try:
            self._call(self.session, self.NAME + ".Session", "Stop", None)
        except GLib.Error:
            pass


def niri_windows():
    """[(id, name)]"""
    found = []
    for window in niri("windows") or []:
        name = " – ".join(filter(None, (window.get("app_id"), window.get("title"))))
        if "send" not in (window.get("app_id") or "").lower().split("."):
            found.append((str(window["id"]), name or "Window"))
    return found


# The desktop portal -------------------------------------------------------


class PortalStream:
    NAME = "org.freedesktop.portal.Desktop"
    PATH = "/org/freedesktop/portal/desktop"
    CAST = "org.freedesktop.portal.ScreenCast"

    def __init__(self, target, restore=None):
        self.target, self.fd = target, -1
        self.bus = _bus()
        self.context = GLib.MainContext.new()
        self.context.push_thread_default()
        try:
            self._open(target, restore)
        finally:
            self.context.pop_thread_default()

    def _request(self, method, build, wait=30):
        token = "send" + secrets.token_hex(6)
        sender = self.bus.get_unique_name()[1:].replace(".", "_")
        path = f"/org/freedesktop/portal/desktop/request/{sender}/{token}"
        answer = []
        watch = self.bus.signal_subscribe(
            self.NAME, "org.freedesktop.portal.Request", "Response", path, None,
            Gio.DBusSignalFlags.NONE, lambda *a: answer.append(a[5].unpack()))
        timer = GLib.timeout_source_new_seconds(wait)
        timer.set_callback(lambda *_: answer.append((2, {})))
        timer.attach(self.context)
        try:
            self.bus.call_sync(self.NAME, self.PATH, self.CAST, method,
                               build(GLib.Variant("s", token)), None, Gio.DBusCallFlags.NONE, 10000, None)
            while not answer:
                self.context.iteration(True)
        finally:
            timer.destroy()
            self.bus.signal_unsubscribe(watch)
        code, results = answer[0]
        if code == 1:
            raise Cancelled()
        if code:
            raise RuntimeError("The desktop did not share the screen.")
        return results

    def _open(self, target, restore):
        u, s = (lambda v: GLib.Variant("u", v)), (lambda v: GLib.Variant("s", v))
        session = self._request("CreateSession", lambda t: GLib.Variant(
            "(a{sv})", ({"handle_token": t, "session_handle_token": s("send" + secrets.token_hex(6))},)))
        self.session = session["session_handle"]
        modes = self.bus.call_sync(self.NAME, self.PATH, "org.freedesktop.DBus.Properties", "Get",
                                   GLib.Variant("(ss)", (self.CAST, "AvailableCursorModes")), None,
                                   Gio.DBusCallFlags.NONE, 5000, None).unpack()[0]
        options = {"types": u(2 if target["type"] == "window" else 1), "multiple": GLib.Variant("b", False),
                   "persist_mode": u(2)}
        if modes & 2:
            options["cursor_mode"] = u(2)
        if restore:
            options["restore_token"] = s(restore)
        self._request("SelectSources", lambda t: GLib.Variant(
            "(oa{sv})", (self.session, dict(options, handle_token=t))))
        results = self._request("Start", lambda t: GLib.Variant(
            "(osa{sv})", (self.session, "", {"handle_token": t})), wait=300)
        self.restore = results.get("restore_token")
        node, details = results["streams"][0]
        self.position = details.get("position")
        self.size = details.get("size")
        self.node = node
        self._connect()

    def _connect(self):
        if self.fd >= 0:
            os.close(self.fd)
            self.fd = -1
        reply, fds = self.bus.call_with_unix_fd_list_sync(
            self.NAME, self.PATH, self.CAST, "OpenPipeWireRemote",
            GLib.Variant("(oa{sv})", (self.session, {})), None, Gio.DBusCallFlags.NONE, 10000, None, None)
        self.fd = fds.get(reply.unpack()[0])
        # With fewer than four buffers some desktops run out, and the picture freezes.
        self.source = f"pipewiresrc min-buffers=4 fd={self.fd} path={self.node}"

    def again(self):
        """The same screen, opened again. The saved permission means no question is asked."""
        if self.restore:
            self.close()
            return PortalStream(self.target, self.restore)
        self._connect()
        return self

    def close(self):
        try:
            self.bus.call_sync(self.NAME, self.session, "org.freedesktop.portal.Session", "Close",
                               None, None, Gio.DBusCallFlags.NONE, 3000, None)
        except GLib.Error:
            pass
        if self.fd >= 0:
            os.close(self.fd)
            self.fd = -1


class PlainStream:
    def __init__(self, source):
        self.source = source

    def again(self):
        return self

    def close(self):
        pass


def _x11_stream(target):
    source = "ximagesrc use-damage=false show-pointer=true"
    if target["type"] == "window":
        source += f" xid={target['window']}"
    elif target.get("rect"):
        x, y, w, h = target["rect"]
        source += f" startx={x} starty={y} endx={x + w - 1} endy={y + h - 1}"
    return PlainStream(source)


# Turning any of them into frames ------------------------------------------


# Compressed picture layouts are listed by some Intel drivers but cannot be read back.
# These ones always can: Intel Y, 4 and X tiles, then plain rows.
SIMPLE_LAYOUTS = "video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format=(string){%s}" % ",".join(
    code + layout for layout in (":0x0100000000000002", ":0x0100000000000009", ":0x0100000000000001", "")
    for code in ("XR24", "AR24", "XB24", "AB24"))


class ScreenCapture:
    """Keeps the newest picture of the screen ready in `latest`.

    target: {"type": "screen" | "area" | "window", "monitor": name, "window": id,
             "crop": (left, top, right, bottom) as parts of the whole, 0 to 1}
    tallest: the most lines the video may have, or 0 for the real size.
    """

    def __init__(self, target, tallest, fps, restore=None, on_error=None):
        self.target, self.tallest, self.fps = target, tallest, fps
        self.size = None  # known when the first picture arrives
        self.latest = None
        self.first = threading.Event()
        self.on_error = on_error
        self.pipeline = None
        self.closed = False
        self.breaks = []
        self.kind = session_kind()
        if self.kind == "fake":
            self.stream = PlainStream("videotestsrc is-live=true pattern=ball ! video/x-raw,width=1920,height=1080,framerate=30/1")
        elif self.kind == "niri":
            self.stream = NiriStream(target)
        elif self.kind == "portal":
            self.stream = PortalStream(target, restore)
        else:
            self.stream = _x11_stream(target)
        self.restore = getattr(self.stream, "restore", None)

    def routes(self):
        """Ways to read the picture, best first. Each one is tried until a frame arrives."""
        if self.kind in ("fake", "x11"):
            limit = f"video/x-raw,framerate={self.fps}/1 ! " if self.kind == "x11" else ""
            return [f"{limit}videoconvert"]
        found = []
        plain = "video/x-raw ! videoconvert"
        desktop = os.environ.get("XDG_CURRENT_DESKTOP", "").lower()
        if any(name in desktop for name in ("sway", "wlroots", "river", "labwc", "wayfire")):
            found.append(plain)  # their portal can crash when it shares graphics memory
        if Gst.ElementFactory.find("glupload"):
            to_nv12 = "glupload ! glcolorconvert ! video/x-raw(memory:GLMemory),format=NV12 ! gldownload"
            found += [f"{SIMPLE_LAYOUTS} ! {to_nv12}", f"video/x-raw(memory:DMABuf) ! {to_nv12}"]
        if Gst.ElementFactory.find("vapostproc"):
            found.append("video/x-raw(memory:DMABuf) ! vapostproc ! video/x-raw,format=NV12")
        if plain not in found:
            found.append(plain)
        return found

    def start(self):
        problem = None
        for route in self.routes():
            try:
                self._try(route)
                if self.first.wait(5) and not self.pipeline.error:
                    self.route = route
                    self.pipeline.on_error = self._broke
                    return self
                problem = self.pipeline.error
                self.pipeline.stop()
                self.stream = self.stream.again()
            except Exception as error:  # the next route may still work
                problem = error
        self.close()
        raise RuntimeError(f"No picture came from the screen. {problem or ''}".strip())

    def _broke(self, text):
        """Open the screen again. The recording goes on with the last picture meanwhile."""
        if self.closed:
            return
        self.breaks = [t for t in self.breaks if now() - t < 20] + [now()]
        if len(self.breaks) > 3:
            if self.on_error:
                self.on_error(text)
            return
        threading.Thread(target=self._reopen, args=(text,), daemon=True).start()

    def _reopen(self, text):
        self.pipeline.stop(0.3)
        try:
            self.stream = self.stream.again()
            self._try(self.route)
            self.pipeline.on_error = self._broke
            if self.closed:
                self.close()
        except Exception:
            GLib.timeout_add(500, lambda: self._broke(text))

    def _try(self, route):
        crop = self.target.get("crop")
        cropper = "videocrop name=crop ! " if crop else ""
        self.first.clear()
        self.pipeline = Pipeline(
            f"{self.stream.source} ! {route} ! {cropper}"
            f"videoconvertscale name=fit add-borders=true method=bilinear n-threads=2 ! "
            f"capsfilter name=size caps=\"{self._caps()}\" ! "
            f"appsink name=out sync=false max-buffers=1 drop=true enable-last-sample=false")
        if crop:
            self.pipeline["crop"].get_static_pad("sink").add_probe(
                Gst.PadProbeType.EVENT_DOWNSTREAM, self._on_caps)
        if not self.size:
            self.pipeline["fit"].get_static_pad("sink").add_probe(
                Gst.PadProbeType.EVENT_DOWNSTREAM, self._on_size)
        on_sample(self.pipeline["out"], self._on_sample)
        self.pipeline.play()

    def _caps(self):
        fixed = "width={},height={},".format(*self.size) if self.size else ""
        return f"video/x-raw,format=NV12,{fixed}pixel-aspect-ratio=1/1,colorimetry=bt709"

    def _on_size(self, _pad, info):
        """The first picture sets the size of the video. A window that changes later gets borders."""
        event = info.get_event()
        if event.type == Gst.EventType.CAPS and not self.size:
            shape = event.parse_caps().get_structure(0)
            width, height = shape.get_int("width")[1], shape.get_int("height")[1]
            share = min(1, self.tallest / min(width, height)) if self.tallest else 1
            self.size = (max(16, int(width * share) // 2 * 2), max(16, int(height * share) // 2 * 2))
            self.pipeline["size"].set_property("caps", Gst.Caps.from_string(self._caps()))
        return Gst.PadProbeReturn.OK

    def _on_caps(self, _pad, info):
        event = info.get_event()
        if event.type == Gst.EventType.CAPS:
            shape = event.parse_caps().get_structure(0)
            _, width = shape.get_int("width")
            _, height = shape.get_int("height")
            left, top, right, bottom = self.target["crop"]
            crop = self.pipeline["crop"]
            for side, value in (("left", left * width), ("top", top * height),
                                ("right", (1 - right) * width), ("bottom", (1 - bottom) * height)):
                crop.set_property(side, int(value) // 2 * 2)
        return Gst.PadProbeReturn.OK

    def _on_sample(self, sample):
        # A real copy. The desktop only has a few buffers. If we kept one, it would run out
        # and the picture would freeze.
        self.latest = sample.get_buffer().copy_deep()
        self.first.set()

    def close(self):
        self.closed = True
        if self.pipeline:
            self.pipeline.stop()
        self.stream.close()
