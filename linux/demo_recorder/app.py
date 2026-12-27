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
from .recorder import Recorder
from .stage import CORNERS, Face, StageWindow, texture_from
from .takes import Take, recover

INTERFACE = """
<node><interface name="io.github.haseebullahbutt.DemoRecorder">
  <method name="Run"><arg type="as" direction="in"/><arg type="b" direction="out"/><arg type="s" direction="out"/></method>
</interface></node>"""

IDLE, STARTING, RECORDING, PAUSED, WORKING = "ready", "starting", "recording", "paused", "working"


class App(Adw.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.DEFAULT_FLAGS)
        self.config = Config()
        self.face = Face(self.config)
        self.state = IDLE
        self.panel = self.bar = self.stage = self.done = None
        self.camera = self.sound = self.recorder = self.capture = self.take = None
        self.counting = 0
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
        saved = recover(self.root, self.config.folder) if self.root.exists() else []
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
        elif self.done and self.done.get_visible():
            self.done.notice.show_text(text)
        else:
            self.trouble = text
            if self.state == IDLE:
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
        if self.bar and self.take and self.bar.get_visible():
            self.bar.update(self.elapsed, self.config["planned_minutes"] * 60, level,
                            self.state == PAUSED, self.muted, self.take.can_undo)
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

    @property
    def root(self):
        return self.config.folder / ".takes"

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
        if self.capture:  # starting again, so the screen is already open
            self._count(self._first_piece)
            return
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
        if self.state != STARTING:  # cancelled while the desktop was asking
            self._drop_capture()
            return
        self._count(self._first_piece)

    def _count(self, then):
        """Count down on the screen, then call then()."""
        self.counting += 1
        mine = self.counting

        def step(left):
            if self.state != STARTING or mine != self.counting:
                return GLib.SOURCE_REMOVE
            self.stage.count(left)
            if left:
                GLib.timeout_add(1000, step, left - 1)
            else:
                GLib.timeout_add(200, lambda: then() if self.state == STARTING and mine == self.counting else None)
            return GLib.SOURCE_REMOVE

        step(int(self.config["countdown"]))

    def _first_piece(self):
        config = self.config
        try:
            self.take = Take.new(self.root, self.size, config["fps"], config["quality"], config["limit_mb"],
                                 config["planned_minutes"] * 60)
        except OSError as error:
            self._not_started(f"The save folder cannot be used. {error.strerror}: {self.root.parent}")
            return
        if not self.bar:
            self.bar = Bar(self, self.monitor())
        self._new_piece()

    def _new_piece(self):
        """Record the next piece of the take."""
        config, take = self.config, self.take
        try:
            before = (take.seconds, take.bytes)
            self.recorder = Recorder(
                take.next_piece(), self.capture, self.size, config["fps"], config["quality"],
                config["limit_mb"], config["planned_minutes"] * 60, config["voice_delay_ms"] / 1000,
                before, config["hardware"], on_error=lambda text: GLib.idle_add(self._on_write_error, text),
                on_full=lambda: GLib.idle_add(self._on_full))
            self.recorder.start()
        except Exception as error:
            self.recorder = None
            take.end_piece(0)
            if take.frames:
                self.state = PAUSED
                self.bar.reveal(True)
            else:
                take.delete()
                self._end_bar()
                self._not_started(f"Recording could not start. {error}")
            return
        self.state = RECORDING
        self.bar.reveal(self.controls_stay_out())
        self._answer(True, "Recording.")

    @property
    def elapsed(self):
        return (self.take.seconds if self.take else 0) + (self.recorder.elapsed if self.recorder else 0)

    def pause(self):
        if self.state == RECORDING:
            self.recorder.pause()
            self.state = PAUSED
            self.bar.reveal(True)

    def pause_or_continue(self):
        if self.state == RECORDING:
            self.pause()
        elif self.state == PAUSED:
            self.bar.hide_rewind()
            self.state = RECORDING if self.recorder else STARTING
            if not self.controls_stay_out():
                self.bar.reveal(False)
            # Give the controls time to leave the screen before the picture counts.
            GLib.timeout_add(180, self._continue)

    def _continue(self):
        if self.state == RECORDING and self.recorder:
            self.recorder.resume()
        elif self.state == STARTING:
            self._new_piece()
        return GLib.SOURCE_REMOVE

    def _close_piece(self, then):
        """Finish the piece in the background, then call then(). The state is WORKING meanwhile."""
        recorder, self.recorder = self.recorder, None
        self.state = WORKING
        if not recorder:
            then(None)
            return
        recorder.pause()

        def work():
            trouble = None
            try:
                recorder.stop()
                trouble = recorder.failed
            except Exception as error:
                trouble = str(error)
            GLib.idle_add(closed, trouble)

        def closed(trouble):
            self.take.end_piece(recorder.frames)
            then(trouble)
            return GLib.SOURCE_REMOVE

        threading.Thread(target=work, daemon=False).start()

    # Rewind and restart ---------------------------------------------------

    def rewind(self, back=None):
        """Go back. With no number it shows the timeline, else it goes straight there."""
        if self.state not in (RECORDING, PAUSED):
            return

        def closed(_trouble):
            self.state = PAUSED
            if back is None:
                self.bar.reveal(True)
                self.bar.show_rewind(self.take, self._rewind_to, self.bar.hide_rewind)
            elif back == "mark":
                if self.take["markers"]:
                    self._rewind_to(self.take["markers"][-1])
                else:
                    self.bar.reveal(True)
                    self.tell("There is no mark to go back to.")
            else:
                self._rewind_to(self.take.seconds - back)

        self._close_piece(closed)

    def _rewind_to(self, seconds):
        self.take.rewind(max(0, seconds))
        self.bar.hide_rewind()
        if not self.controls_stay_out():
            self.bar.reveal(False)
        self.state = STARTING
        self._count(self._new_piece)

    def undo(self):
        """Bring back what the last rewind took away."""
        if self.state not in (RECORDING, PAUSED) or not self.take.can_undo:
            return

        def closed(_trouble):
            self.take.undo()
            self.state = PAUSED
            self.bar.reveal(True)

        self._close_piece(closed)

    def mark(self):
        if self.state in (RECORDING, PAUSED):
            self.take.mark(self.elapsed)

    def restart(self):
        """Start the whole take again. The old one is kept in the list of takes."""
        if self.state not in (RECORDING, PAUSED):
            return
        self.bar.hide_rewind()
        self.bar.reveal(False)

        def closed(_trouble):
            if self.take.frames:
                self.take.set(state="parked")
            else:
                self.take.delete()
            self.take = None
            self.state = IDLE
            self.start_recording()

        self._close_piece(closed)

    # Finish ---------------------------------------------------------------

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
            self.stage.count(0)
            if self.take and self.take.frames:  # stopped in the countdown after a rewind
                self.state = PAUSED
            else:
                self.state = IDLE
                self._drop_capture()
                self._end_bar()
                self.show_panel()
                self._answer(True, "Cancelled.")
                return
        if self.state not in (RECORDING, PAUSED):
            return
        self._close_piece(lambda trouble: self._finish(message or trouble))
        self._end_bar()

    def _finish(self, message):
        take, self.take = self.take, None
        self._drop_capture()
        self.muted = False
        self.close_devices()
        if not take.frames:
            take.delete()
            self.state = IDLE
            self._answer(False, message or "Nothing was recorded.")
            self.show_panel()
            self.tell(message or "Nothing was recorded.")
            return
        self.save_take(take, message)

    def save_take(self, take, message=None):
        """Turn a take into the finished file and show it."""
        self.state = WORKING
        path = self.config.folder / f"Demo {take.folder.name}.mp4"

        def work():
            try:
                take.render(path, hardware=self.config["hardware"])
                GLib.idle_add(saved, None)
            except Exception as error:
                GLib.idle_add(saved, error)

        def saved(error):
            self.state = IDLE
            if error:
                take.set(state="parked")
                text = f"The file could not be made, but the take is kept. {error}"
                self._answer(False, text)
                self.show_panel()
                self.tell(text)
                return GLib.SOURCE_REMOVE
            take.set(state="saved", saved=str(path))
            seconds = take.seconds
            self._answer(True, f"Saved: {path}\nLength: {int(seconds) // 60}:{int(seconds) % 60:02d}"
                               f"   Size: {path.stat().st_size / 1e6:.1f} MB")
            self.show_done(path, take, message)
            return GLib.SOURCE_REMOVE

        threading.Thread(target=work, daemon=False).start()

    def show_done(self, path, take, message=None, part=None):
        old, self.done = self.done, None
        self.done = Done(self, path, take, message, part)
        self.done.connect("close-request", self._close_done)
        self.done.present()
        if old:
            old.player.close()
            old.destroy()
            if old.take.folder != take.folder:
                self._release(old.take)

    def _release(self, take):
        """The finished file is all that is needed now, so clear the pieces it came from."""
        if take["state"] == "saved" and Path(take["saved"]).exists():
            take.delete()

    def _close_done(self, window):
        if self.done is window:
            self.done = None
        self._release(window.take)
        GLib.idle_add(self._rest)
        return False

    def other_takes(self):
        return [take for take in Take.every(self.root) if take["state"] == "parked"]

    def discard(self):
        if self.state not in (RECORDING, PAUSED):
            return
        self._end_bar()

        def closed(_trouble):
            self.take.delete()
            self.take = None
            self._drop_capture()
            self.state = IDLE
            self.show_panel()

        self._close_piece(closed)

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
            if self.take:
                text += f" {self.elapsed:.1f} s"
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
            return None if self.state == WORKING else (True, "Cancelled.")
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
        elif name == "rewind":
            if rest and rest[0] != "mark" and not rest[0].isdigit():
                return False, "Give a number of seconds, or: rewind mark"
            if rest == ["mark"] and not self.take["markers"]:
                return False, "There is no mark to go back to."
            self.rewind(rest[0] if rest == ["mark"] else int(rest[0]) if rest else None)
            return None if rest else (True, "Choose the point on the screen.")
        elif name == "undo":
            if not self.take.can_undo:
                return False, "There is no rewind to undo."
            self.undo()
            return True, "The last rewind is undone. Paused."
        elif name == "mark":
            self.mark()
            return True, f"Marked {self.elapsed:.1f} s."
        return True, self.state.capitalize() + "."
