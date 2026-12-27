"""The shortcut keys, and the small niri file that holds them."""

import os
import re
import shutil
import subprocess
import time
from pathlib import Path

from . import screen

# command, key, words, keys to use instead when the settings already use the first one
KEYS = (("go", "S", "Open Send, record, stop", "VO"), ("rewind", "Z", "Rewind", "BW"), ("retry", "R", "Retry", "TN"),
        ("toggle", "Space", "Pause", "PC"), ("mark", "X", "Mark this point", "KM"), ("mute", "A", "Mute", "UQ"))
INCLUDE = 'include "./cfg/send.kdl" // Send: side bar and shortcuts'


def folder():
    return Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "niri"


def command():
    for name in ("send", "send-recorder"):
        path = Path.home() / ".local/bin" / name
        if path.exists() and "send_recorder" in path.read_text(errors="replace"):
            return str(path)
    return "send"


def choose():
    """(command, key, words) with keys that the other niri settings do not use."""
    used, chosen = _used(), []
    for name, key, words, spare in KEYS:
        key = next((k for k in (key, *spare) if k.lower() not in used), None)
        if key:
            chosen.append((name, key, words))
    return chosen


def niri_text():
    lines = ["// Made by Send. It keeps the controls out of your videos and adds the shortcut keys.",
             "// To remove it: send niri remove", "",
             "layer-rule {", '    match namespace="^send-private$"', '    block-out-from "screencast"', "}", "", "binds {"]
    for name, key, words in choose():
        lines.append(f'    Mod+Alt+{key} repeat=false hotkey-overlay-title="Send: {words}" '
                     f'{{ spawn "{command()}" "{name}"; }}')
    return "\n".join(lines + ["}", ""])


def shortcut(name):
    """'Super+Alt+Z' when that key works here, else nothing."""
    try:
        text = (folder() / "cfg" / "send.kdl").read_text()
    except OSError:
        return ""
    if screen.session_kind() != "niri" or not installed():
        return ""
    found = re.search(rf'^\s*(\S+) .*spawn "[^"]*" "{name}"', text, re.M)
    return found.group(1).replace("Mod", "Super") if found else ""


def installed():
    try:
        return any(line.strip().startswith("include") and "cfg/send.kdl" in line
                   for line in (folder() / "config.kdl").read_text().splitlines())
    except OSError:
        return False


def _valid():
    done = subprocess.run(["niri", "validate", "-c", str(folder() / "config.kdl")], capture_output=True, text=True)
    return done.returncode == 0, done.stderr


def _used():
    """The keys that other niri files already use together with Super+Alt."""
    used = set()
    for file in folder().glob("**/*.kdl"):
        if file.name == "send.kdl":
            continue
        try:
            text = file.read_text(errors="replace")
        except OSError:
            continue
        for keys in re.findall(r'^\s*"?([A-Za-z0-9_+]+)"?\s[^{\n]*[{]', text, re.M):
            *held, key = keys.lower().replace("super", "mod").replace("win", "mod").split("+")
            if set(held) == {"mod", "alt"}:
                used.add(key)
    return used


def add_to_niri():
    """Returns (worked, words). Puts everything back when niri does not accept the result."""
    config, extra = folder() / "config.kdl", folder() / "cfg" / "send.kdl"
    if not config.exists():
        return False, f"There is no niri settings file at {config}."
    good, _why = _valid()
    if not good:
        return False, "Your niri settings already have an error, so nothing was changed. Run: niri validate"
    before = config.read_text()
    had = extra.read_text() if extra.exists() else None
    extra.parent.mkdir(exist_ok=True)
    extra.write_text(niri_text())
    backup = None
    if not installed():
        backup = config.with_name(f"config.kdl.bak.{time.strftime('%Y%m%d-%H%M%S')}-send")
        shutil.copy2(config, backup)
        config.write_text(before.rstrip("\n") + "\n" + INCLUDE + "\n")
    good, why = _valid()
    if not good:
        config.write_text(before)
        extra.write_text(had) if had is not None else extra.unlink()
        return False, f"niri did not accept the change, so everything was put back. {why.strip()[:300]}"
    return True, "The side bar stays out of your videos, and the shortcut keys work now." + (
        f" Backup: {backup}" if backup else "")


def remove_from_niri():
    config, extra = folder() / "config.kdl", folder() / "cfg" / "send.kdl"
    if installed():
        lines = config.read_text().splitlines(keepends=True)
        config.write_text("".join(line for line in lines if not (
            line.strip().startswith("include") and "cfg/send.kdl" in line)))
    extra.unlink(missing_ok=True)
    return True, "The Send part of your niri settings is removed."
