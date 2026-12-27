"""The command line. It talks to the running app, and starts it when needed."""

import os
import subprocess
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

from . import APP_ID, VERSION  # noqa: E402

PATH = "/" + APP_ID.replace(".", "/")
HELP = """Send: records your screen, your face and your voice.

  send             open the window
  send go          open Send, then record, then stop (for one key)
  send start       start with your last choices
  send stop        finish and save
  send pause       pause
  send resume      continue
  send toggle      pause or continue (good for one shortcut key)
  send rewind      go back 5 seconds and record on (press again to go further)
  send rewind 20   go back 20 seconds
  send rewind mark go back to the last mark
  send rewind choose   pick the point on a timeline
  send undo        undo the last rewind
  send mark        mark a good point
  send retry       start again (the old take is kept)
  send discard     stop and delete this take
  send mute        mute or unmute the microphone
  send face WHAT   top-left, top-right, bottom-left, bottom-right, circle, rounded,
                            square, bigger, smaller, show, hide, toggle, mirror
  send status      what it is doing now
  send niri        add the shortcut keys to niri, and keep the side bar out of videos
  send niri remove take that out again
"""
COMMANDS = ("start", "stop", "pause", "resume", "toggle", "retry", "rewind", "undo", "mark", "discard", "mute", "face", "status", "niri", "go")


def running(bus):
    return bus.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                         "NameHasOwner", GLib.Variant("(s)", (APP_ID,)), None,
                         Gio.DBusCallFlags.NONE, 3000, None).unpack()[0]


def call(bus, words):
    reply = bus.call_sync(APP_ID, PATH, APP_ID, "Run", GLib.Variant("(as)", (words,)), None,
                          Gio.DBusCallFlags.NONE, 600000, None)
    return reply.unpack()


def main():
    words = sys.argv[1:]
    if words and words[0] in ("-h", "--help", "help"):
        print(HELP)
        return 0
    if words and words[0] in ("-v", "--version"):
        print(VERSION)
        return 0
    if words == ["--app"] or words == ["--app", "quiet"]:
        import faulthandler
        import signal
        faulthandler.enable()
        faulthandler.register(signal.SIGUSR1)  # writes what each part is doing to the log
        from .app import App
        app = App()
        app.quiet_start = "quiet" in words
        return app.run([])
    if words and words[0] not in COMMANDS:
        print(HELP)
        return 2
    if words and words[0] == "niri":
        from . import keys
        good, text = keys.remove_from_niri() if words[1:] == ["remove"] else keys.add_to_niri()
        print(text)
        return 0 if good else 1
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    if not running(bus):
        if words == ["go"]:
            words = []
        if words and words[0] not in ("start", "face"):
            print("Nothing is recording.")
            return 1
        log = open(os.path.join(GLib.get_user_runtime_dir(), "send.log"), "w")
        subprocess.Popen([sys.executable, "-m", "send_recorder", "--app"] + (["quiet"] if words else []),
                         stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        if not words:
            return 0
        for _ in range(100):
            if running(bus):
                break
            time.sleep(0.05)
        else:
            print(f"The app did not start. Details: {log.name}")
            return 1
    try:
        good, text = call(bus, words or ["open"])
    except GLib.Error as error:
        print(f"The app did not answer. {error.message}")
        return 1
    if text:
        print(text)
    return 0 if good else 1


sys.exit(main())
