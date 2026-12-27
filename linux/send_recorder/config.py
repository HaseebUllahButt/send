"""Settings, saved as soon as they change."""

import copy
import json
import os
from pathlib import Path

from gi.repository import GLib

DEFAULTS = {
    "record": "screen",          # screen, area, window
    "monitor": "",               # empty means the first one
    "area": None,                # left, top, right, bottom as parts of the screen
    "camera": "auto",            # auto, none, or a device path
    "microphone": "default",     # default, none, or a device name
    "system_sound": False,
    "face": {"corner": "bottom-right", "x": 1.0, "y": 1.0, "size": 220, "shape": "circle",
             "mirror": True, "visible": True},
    "bar": {"side": "right", "height": 0.5},
    "rewind_seconds": 5,
    "welcomed": False,
    "fps": 30,
    "quality": "good",
    "resolution": "full",
    "countdown": 3,
    "limit_mb": 100,
    "planned_minutes": 5,
    "voice_delay_ms": 80,
    "folder": "",
    "notes": "",
    "hardware": True,
    "restore": {},
}


def _home(kind, fallback):
    return Path(os.environ.get(kind) or Path.home() / fallback) / "send"


FILE = _home("XDG_CONFIG_HOME", ".config") / "settings.json"


class Config(dict):
    def __init__(self):
        super().__init__(copy.deepcopy(DEFAULTS))
        try:
            saved = json.loads(FILE.read_text())
            for key, value in saved.items():
                if key in DEFAULTS:
                    if isinstance(DEFAULTS[key], dict):
                        self[key].update(value)
                    else:
                        self[key] = value
        except (OSError, ValueError, AttributeError, TypeError):
            pass
        self._timer = 0

    def put(self, key, value):
        self[key] = value
        self.save_soon()

    def save_soon(self):
        if not self._timer:
            self._timer = GLib.timeout_add(400, self.save)

    def save(self):
        if self._timer:
            GLib.source_remove(self._timer)
        self._timer = 0
        FILE.parent.mkdir(parents=True, exist_ok=True)
        temp = FILE.with_suffix(".new")
        temp.write_text(json.dumps(self, indent=2))
        os.replace(temp, FILE)
        return GLib.SOURCE_REMOVE

    @property
    def folder(self):
        if self["folder"]:
            return Path(self["folder"])
        videos = GLib.get_user_special_dir(GLib.UserDirectory.DIRECTORY_VIDEOS)
        return Path(videos or Path.home() / "Videos") / "Send"
