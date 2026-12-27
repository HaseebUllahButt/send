"""The app: holds the state and connects the parts."""

import threading
import time
from pathlib import Path

from . import APP_ID, screen
from .toolkit import Adw, Gdk, Gio, GLib, Gtk, Layer, monitor_named, pixels  # noqa: I001
from .audio import AudioCapture
from .bar import Bar
from .camera import Camera, cameras
from .config import Config
from .done import Done
from .panel import Panel
from .recorder import Recorder, recover
from .stage import CORNERS, Face, StageWindow, texture_from

INTERFACE = """
<node><interface name="io.github.haseebullahbutt.DemoRecorder">
  <method name="Run"><arg type="as" direction="in"/><arg type="b" direction="out"/><arg type="s" direction="out"/></method>
</interface></node>"""

IDLE, STARTING, RECORDING, PAUSED, SAVING = "ready", "starting", "recording", "paused", "saving"


class App(Adw.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.DEFAULT_FLAGS)
        self.config = Config()
        self.face = Face(self.config)
        self.state = IDLE
        self.panel = self.bar = self.stage = self.done = None
        self.camera = self.sound = self.recorder = self.capture = None
        self.muted = False
        self.waiting = []  # commands that want an answer when the file is saved
        self.trouble = None
        self.last = None
        self.quiet_start = False

    # Start-up -------------------------------------------------------------

    def do_dbus_register(self, connection, path):
        node = Gio.DBusNodeInfo.new_for_xml(INTERFACE)
        connection.register_object(path, node.interfaces[0], self._on_call, None, None)
        return Adw.Application.do_dbus_register(self, connection, path)

    def do_startup(self):
        Adw.Application.do_startup(self)
        style = Gtk.CssProvider()
        style.load_from_path(str(Path(__file__).with_name("style.css")))
        Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), style,
                                                  Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        Gtk.Window.set_default_icon_name(APP_ID)
        self.hold()
        threading.Thread(target=self._recover, daemon=True).start()

    def _recover(self):
        saved = recover(self.config.folder) if self.config.folder.exists() else []
        if saved:
            GLib.idle_add(self.tell, f"The last recording did not end properly. It was saved as {saved[0].name}")

    def do_activate(self):
        if self.quiet_start:
            self.quiet_start = False
            return
        if self.state in (RECORDING, PAUSED):
            self.pause()  # opening the app again always brings the controls back
        elif self.state == IDLE:
            self.show_panel()

    # Windows --------------------------------------------------------------

    def monitor(self):
        return monitor_named(self.config["monitor"])

    def show_panel(self):
        if self.done:
            self.done.close()
        if not self.panel:
            self.panel = Panel(self)
            self.panel.connect("close-request", self._close_panel)
        else:
            self.panel.fill()
        self.panel.hint.set_label("" if self.controls_stay_out() else
                                  "The controls hide while you record. Double-click your face to pause and see them.")
        self.panel.hint.set_visible(not self.controls_stay_out())
        self.open_camera()
        self.open_sound()
        self.show_stage()
        self.panel.present()
        if self.trouble:
            self.panel.notice.show_text(self.trouble)
            self.trouble = None

    def _close_panel(self, *_):
        self.panel.set_visible(False)
        self._rest()
        return True

    def _rest(self):
        """Let go of the camera and microphone, then leave if there is nothing to show."""
        if self.state == IDLE and not (self.panel and self.panel.get_visible()):
            self.close_devices()
            self.config.save()
            if not (self.done and self.done.get_visible()):
                self.quit()

    def show_stage(self):
        if self.stage:
            self.stage.destroy()
        self.face.watchers = [w for w in self.face.watchers if not getattr(w, "__self__", None) or
                              w.__self__ is not getattr(self.stage, "stage", None)]
        self.stage = StageWindow(self, self.face, self.config["monitor"], self.pause_or_continue)
        self.stage.present()

    def controls_stay_out(self):
        """True when the desktop leaves our controls out of the video."""
        return screen.niri_hides_controls() or self.config["record"] == "window"

    def tell(self, text):
        """Show a message where the owner can see and close it."""
        if self.panel and self.panel.get_visible():
            self.panel.notice.show_text(text)
        elif self.bar and self.state in (RECORDING, PAUSED):
            self.bar.notice.show_text(text)
        else:
            self.trouble = text
            if self.state == IDLE and not (self.done and self.done.get_visible()):
                self.show_panel()
        return GLib.SOURCE_REMOVE

    # Camera and sound -----------------------------------------------------

    def open_camera(self):
        chosen = self.config["camera"]
        if chosen == "auto":
            found = cameras()
            chosen = found[0][0] if found else "none"
        if self.camera and self.camera.device == chosen and self.camera.pipeline:
            return
        if self.camera:
            self.camera.stop()
        self.camera = None
        self.face.texture = None
        if chosen != "none":
            self.camera = Camera(chosen, self._on_face, self._on_camera_error).start()
        self._redraw()

    def _on_face(self):
        if self.camera and self.camera.pixels:
            self.face.texture = texture_from(self.camera.pixels)
            self._redraw()

    def _redraw(self):
        if self.stage:
            self.stage.refresh()
        if self.panel and self.panel.get_visible():
            self.panel.mini.queue_draw()

    def _on_camera_error(self, text):
        self.face.texture = None
        self._redraw()
        self.tell(text)

    def open_sound(self):
        old, self.sound = self.sound, None
        if old:
            old.stop()
        mic = self.config["microphone"]
        try:
            self.sound = AudioCapture(None if mic == "none" else mic, self.config["system_sound"],
                                      self._on_sound, self._on_sound_error).start()
            self.sound.mute(self.muted)
        except Exception:
            self._on_sound_error("")
        if not getattr(self, "clock", 0):
            self.clock = GLib.timeout_add(50, self._on_clock)

    def _on_sound(self, start, data):
        if self.recorder:
            self.recorder.add_sound(start, data)

    def _on_sound_error(self, _text):
        if self.sound:
            self.sound.stop()
            self.sound = None
        self.tell("The microphone stopped or could not start. Pick another one, or check that it is plugged in.")

    def close_devices(self):
        if self.camera:
            self.camera.stop()
        if self.sound:
            self.sound.stop()
        self.camera = self.sound = None
        self.face.texture = None
        if self.stage:
            self.stage.destroy()
            self.stage = None

    def _on_clock(self):
        level = self.sound.level if self.sound else 0
        if self.panel and self.panel.get_visible():
            self.panel.level.set(level)
        if self.bar and self.recorder and self.bar.get_visible():
            self.bar.update(self.recorder.elapsed, self.config["planned_minutes"] * 60, level,
                            self.state == PAUSED, self.muted)
        if not self.sound and self.state == IDLE:
            self.clock = 0
            return GLib.SOURCE_REMOVE
        return GLib.SOURCE_CONTINUE

    # Recording ------------------------------------------------------------

    def output_size(self, target):
        width, height = pixels(self.monitor())
        crop = target.get("crop")
        if crop:
            width, height = (crop[2] - crop[0]) * width, (crop[3] - crop[1]) * height
        tallest = {"full": 100000, "1080": 1080, "720": 720}[str(self.config["resolution"])]
        share = min(1, tallest / min(width, height))
        return int(width * share) // 2 * 2, int(height * share) // 2 * 2

    def start_recording(self):
        if self.state != IDLE:
            return
        self.state = STARTING
        if self.done:
            self.done.close()
            self.done = None
        if self.panel:
            self.panel.set_visible(False)
        self.open_camera()
        if not self.sound:
            self.open_sound()
        if not self.stage:
            self.show_stage()
        target = {"type": self.config["record"], "monitor": self.monitor().get_connector()}
        size = self.output_size(target)

        def work():
            try:
                capture = screen.ScreenCapture(target, size, self.config["fps"],
                                               self.config["restore"].get(target["type"])).start()
                GLib.idle_add(self._opened, capture, size)
            except screen.Cancelled:
                GLib.idle_add(self._not_started, None)
            except Exception as error:
                GLib.idle_add(self._not_started, str(error))

        threading.Thread(target=work, daemon=True).start()

    def _not_started(self, text):
        self._drop_capture()
        self.state = IDLE
        self._answer(False, text or "Cancelled.")
        self.show_panel()
        if text:
            self.tell(text)

    def _opened(self, capture, size):
        self.capture, self.size = capture, size
        capture.on_error = self._on_screen_error
        if capture.restore:
            self.config["restore"][self.config["record"]] = capture.restore
            self.config.save_soon()
        self._countdown(int(self.config["countdown"]), self._begin)

    def _countdown(self, left, then):
        if self.state != STARTING:
            return GLib.SOURCE_REMOVE
        self.stage.count(left)
        if left:
            GLib.timeout_add(1000, self._countdown, left - 1, then)
        else:
            GLib.timeout_add(200, then)  # let the number leave the screen first
        return GLib.SOURCE_REMOVE

    def _begin(self):
        if self.state != STARTING:
            return GLib.SOURCE_REMOVE
        folder = self.config.folder
        name = time.strftime("Demo %Y-%m-%d %H.%M.%S")
        config = self.config
        try:
            folder.mkdir(parents=True, exist_ok=True)
            self.recorder = Recorder(
                folder / f"{name}.mp4", self.capture, self.size, config["fps"], config["quality"],
                config["limit_mb"], config["planned_minutes"] * 60, config["voice_delay_ms"] / 1000,
                config["hardware"], on_error=lambda text: GLib.idle_add(self._on_write_error, text),
                on_full=lambda: GLib.idle_add(self._on_full))
            self.recorder.start()
        except Exception as error:
            self.recorder = None
            self._not_started(f"Recording could not start. {error}")
            return GLib.SOURCE_REMOVE
        self.state = RECORDING
        self.bar = Bar(self, {"pause": self.pause_or_continue, "mute": self.mute, "stop": self.stop,
                              "restart": self.restart, "discard": self.discard}, self.monitor())
        if self.controls_stay_out():
            self.bar.reveal(True)
        self._answer(True, "Recording.")
        return GLib.SOURCE_REMOVE

    def pause(self):
        if self.state == RECORDING:
            self.recorder.pause()
            self.state = PAUSED
            self.bar.reveal(True)

    def pause_or_continue(self):
        if self.state == RECORDING:
            self.pause()
        elif self.state == PAUSED:
            self.state = RECORDING
            if not self.controls_stay_out():
                self.bar.reveal(False)
            GLib.timeout_add(180, self._continue)

    def _continue(self):
        if self.state == RECORDING and self.recorder:
            self.recorder.resume()
        return GLib.SOURCE_REMOVE

    def mute(self):
        self.muted = not self.muted
        if self.sound:
            self.sound.mute(self.muted)

    def _drop_capture(self):
        if self.capture:
            self.capture.close()
        self.capture = None

    def _end_bar(self):
        if self.bar:
            self.bar.reveal(False)
            self.bar.destroy()
            self.bar = None

    def stop(self, message=None):
        if self.state == STARTING:
            self.state = IDLE
            self.stage.count(0)
            self._drop_capture()
            self.show_panel()
            self._answer(True, "Cancelled.")
            return
        if self.state not in (RECORDING, PAUSED):
            return
        self.state = SAVING
        recorder = self.recorder
        recorder.pause()
        self._end_bar()

        def work():
            try:
                path = recorder.stop()
                GLib.idle_add(self._saved, path, recorder.elapsed, message or recorder.failed)
            except Exception as error:
                GLib.idle_add(self._saved, None, 0, f"The recording could not be saved. {error}")

        threading.Thread(target=work, daemon=False).start()

    def _saved(self, path, seconds, message):
        self.recorder = None
        self._drop_capture()
        self.state = IDLE
        if path:
            self.last = path
            self.muted = False
            self.close_devices()
            self.done = Done(self, path, seconds, message)
            self.done.connect("close-request", self._close_done)
            self.done.present()
            self._answer(True, f"Saved: {path}\nLength: {int(seconds) // 60}:{int(seconds) % 60:02d}"
                               f"   Size: {path.stat().st_size / 1e6:.1f} MB")
        else:
            self._answer(False, message)
            self.show_panel()
            self.tell(message)
        return GLib.SOURCE_REMOVE

    def _close_done(self, window):
        self.done = None
        GLib.idle_add(self._rest)
        return False

    def _throw_away(self):
        recorder, self.recorder = self.recorder, None
        self._end_bar()
        recorder.discard()
        self._drop_capture()
        self.state = IDLE

    def discard(self):
        if self.state in (RECORDING, PAUSED):
            self._throw_away()
            self.show_panel()

    def restart(self):
        if self.state in (RECORDING, PAUSED):
            self._throw_away()
            self.start_recording()

    # Trouble --------------------------------------------------------------

    def _on_screen_error(self, _text):
        self.stop("The screen stopped sending pictures, so the recording ended. Everything before that is saved.")

    def _on_write_error(self, text):
        self.stop(f"The recording stopped early. {text}")

    def _on_full(self):
        self.stop("The file reached your size limit, so the recording ended there.")

    # Commands -------------------------------------------------------------

    def _on_call(self, _connection, _sender, _path, _interface, _method, parameters, invocation):
        words = parameters.unpack()[0]
        result = self.command(words)
        if result is None:
            self.waiting.append(invocation)
        else:
            invocation.return_value(GLib.Variant("(bs)", result))

    def _answer(self, good, text):
        waiting, self.waiting = self.waiting, []
        for invocation in waiting:
            invocation.return_value(GLib.Variant("(bs)", (good, text or "")))

    def command(self, words):
        """Do one command. Returns (worked, words to print), or None to answer later."""
        name, rest = words[0], words[1:]
        busy = self.state in (RECORDING, PAUSED)
        if name == "start":
            if self.state != IDLE:
                return False, f"Already {self.state}."
            self.start_recording()
            return None
        if name == "open":
            self.activate()
            return True, ""
        if name == "status":
            text = self.state
            if self.recorder:
                text += f" {self.recorder.elapsed:.1f} s, {self.recorder.written / 1e6:.1f} MB"
            return True, text
        if name == "face" and rest:
            what = rest[0]
            if what in CORNERS:
                self.face.set(corner=what, visible=True)
            elif what in ("circle", "rounded", "square"):
                self.face.set(shape=what)
            elif what in ("bigger", "smaller"):
                self.face.resize(self.face.size + (40 if what == "bigger" else -40))
            elif what in ("show", "hide", "toggle"):
                self.face.set(visible={"show": True, "hide": False}.get(what, not self.face.visible))
            elif what == "mirror":
                self.face.set(mirror=not self.face.mirror)
            else:
                return False, "Try: face top-left, top-right, bottom-left, bottom-right, circle, rounded, square, bigger, smaller, show, hide, toggle or mirror."
            return True, ""
        if name == "stop" and (busy or self.state == STARTING):
            self.stop()
            return None if self.state == SAVING else (True, "Cancelled.")
        if not busy:
            return False, "Nothing is recording."
        if name == "pause":
            self.pause()
        elif name == "resume" and self.state == PAUSED or name == "toggle":
            self.pause_or_continue()
        elif name == "mute":
            self.mute()
            return True, "Muted." if self.muted else "Unmuted."
        elif name == "restart":
            self.restart()
            return None
        elif name == "discard":
            self.discard()
            return True, "Deleted."
        return True, self.state.capitalize() + "."
