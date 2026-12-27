"""Small helpers around GStreamer, shared by every part that moves pictures or sound."""

import threading

import gi

gi.require_version("Gst", "1.0")
gi.require_version("GstApp", "1.0")
gi.require_version("GstVideo", "1.0")
from gi.repository import GLib, Gst, GstApp, GstVideo  # noqa: E402,F401

Gst.init(None)

# Every pipeline uses this one clock. That is what keeps sound and picture together.
CLOCK = Gst.SystemClock.obtain()


def now():
    """Clock time in seconds."""
    return CLOCK.get_time() / Gst.SECOND


def has(*elements):
    return all(Gst.ElementFactory.find(name) for name in elements)


class Pipeline:
    """A pipeline on the shared clock, with plain callbacks for errors and the end."""

    def __init__(self, description, on_error=None, on_eos=None):
        self.gst = Gst.parse_launch(description)
        self.gst.use_clock(CLOCK)
        self.on_error = on_error
        self.on_eos = on_eos
        self.on_element = None
        self.error = None
        bus = self.gst.get_bus()
        # A sync handler works even when no main loop runs, such as during shutdown.
        bus.set_sync_handler(self._on_message)

    def __getitem__(self, name):
        return self.gst.get_by_name(name)

    def _on_message(self, _bus, message, *_):
        kind = message.type
        if kind == Gst.MessageType.ERROR:
            error, debug = message.parse_error()
            if self.error is None:
                self.error = f"{error.message}"
                self.debug = debug
                if self.on_error:
                    GLib.idle_add(self._report, self.error)
        elif kind == Gst.MessageType.EOS and self.on_eos:
            self.on_eos()
        elif kind == Gst.MessageType.ELEMENT and self.on_element:
            self.on_element(message.get_structure())
        return Gst.BusSyncReply.DROP

    def _report(self, text):
        if self.on_error:
            self.on_error(text)
        return GLib.SOURCE_REMOVE

    def play(self):
        if self.gst.set_state(Gst.State.PLAYING) == Gst.StateChangeReturn.FAILURE:
            self.stop()
            raise RuntimeError(self.error or "The recording parts did not start.")
        return self

    def stop(self, wait=2.0):
        """Close it. A broken screen or camera can refuse to close, so never wait for long."""
        self.on_error = self.on_eos = self.on_element = None
        closer = threading.Thread(target=self.gst.set_state, args=(Gst.State.NULL,), daemon=True)
        closer.start()
        closer.join(wait)

    @property
    def base_time(self):
        return self.gst.get_base_time() / Gst.SECOND


def on_sample(sink, callback):
    """Call callback(sample) for each new buffer that arrives at an appsink."""

    def new_sample(appsink):
        sample = appsink.emit("pull-sample")
        if sample:
            callback(sample)
        return Gst.FlowReturn.OK

    sink.set_property("emit-signals", True)
    sink.connect("new-sample", new_sample)
