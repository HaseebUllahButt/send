"""The camera: small square pictures for the face bubble. Also lists cameras and microphones."""

import os

from .gst import GLib, Gst, Pipeline, on_sample

FAKE = os.environ.get("DEMO_RECORDER_FAKE", "")
SIDE = 480


def _devices(kind):
    monitor = Gst.DeviceMonitor()
    monitor.add_filter(kind, None)
    monitor.start()
    found = monitor.get_devices() or []
    monitor.stop()
    return found


def _property(device, *names):
    properties = device.get_properties()
    for name in names:
        value = properties.get_value(name) if properties and properties.has_field(name) else None
        if value:
            return value
    return None


def cameras():
    """[(path, name)]"""
    if "camera" in FAKE:
        return [("/dev/fake", "Test camera")]
    found = {}
    for device in _devices("Video/Source"):
        path = _property(device, "device.path", "api.v4l2.path")
        if path and path.startswith("/dev/video"):
            found.setdefault(path, device.get_display_name())
    return sorted(found.items())


def microphones():
    """[(device, name)]"""
    if "mic" in FAKE:
        return [("fake", "Test microphone")]
    found = {}
    for device in _devices("Audio/Source"):
        if _property(device, "device.class") == "monitor":
            continue
        name = None
        element = device.create_element(None)
        if element and element.find_property("device"):
            name = element.get_property("device")
        if name and not name.endswith(".monitor"):
            found.setdefault(name, device.get_display_name())
    return list(found.items())


class Camera:
    """Calls on_frame() in the main loop when `pixels` holds a new picture (BGRA, SIDE by SIDE)."""

    def __init__(self, device, on_frame, on_error):
        self.device, self.on_frame, self.on_error = device, on_frame, on_error
        self.pixels = None
        self.pipeline = None
        self.waiting = False
        self.watch = 0
        self.routes = [
            "image/jpeg,width=1280,height=720,framerate=30/1 ! jpegdec",
            "image/jpeg ! jpegdec",
            "video/x-raw",
        ]

    def start(self):
        self._next()
        return self

    def _next(self, *_):
        self._halt()
        if not self.routes:
            self.on_error("The camera gives no picture. Another app may be using it.")
            return
        route = self.routes.pop(0)
        if "camera" in FAKE:
            source = os.environ.get("DEMO_RECORDER_FAKE_CAMERA", "videotestsrc is-live=true pattern=smpte")
            source += " ! video/x-raw,width=1280,height=720,framerate=30/1"
        else:
            source = f"v4l2src device={self.device} ! {route}"
        try:
            self.pipeline = Pipeline(
                f"{source} ! queue leaky=downstream max-size-buffers=1 ! aspectratiocrop aspect-ratio=1/1 ! "
                f"videoconvertscale ! video/x-raw,format=BGRA,width={SIDE},height={SIDE} ! "
                "appsink name=out sync=false max-buffers=1 drop=true", on_error=self._failed)
            on_sample(self.pipeline["out"], self._on_sample)
            self.pipeline.play()
        except Exception:
            GLib.idle_add(self._next)
            return
        self.watch = GLib.timeout_add_seconds(4, self._late)

    def _late(self):
        self.watch = 0
        if self.pixels is None:
            self._next()
        return GLib.SOURCE_REMOVE

    def _failed(self, text):
        if self.pixels is None:
            self._next()
        else:
            self._halt()
            self.on_error("The camera stopped. Your recording goes on without your face.")

    def _on_sample(self, sample):
        buffer = sample.get_buffer()
        self.pixels = buffer.extract_dup(0, buffer.get_size())
        if not self.waiting:
            self.waiting = True
            GLib.idle_add(self._deliver, priority=GLib.PRIORITY_HIGH_IDLE)

    def _deliver(self):
        self.waiting = False
        if self.pipeline:
            self.on_frame()
        return GLib.SOURCE_REMOVE

    def _halt(self):
        if self.watch:
            GLib.source_remove(self.watch)
            self.watch = 0
        if self.pipeline:
            self.pipeline.stop()
            self.pipeline = None

    def stop(self):
        self._halt()
