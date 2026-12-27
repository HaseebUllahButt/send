"""The settings page. Each change is saved at once."""

from . import keys, screen
from .toolkit import Gio, GLib, Gtk

def _wide(words, widget):
    line = Gtk.Box(spacing=12, css_classes=["row", "wide"])
    line.append(Gtk.Label(label=words, xalign=0, hexpand=True, wrap=True, max_width_chars=30))
    line.append(widget)
    return line


class Settings(Gtk.Box):
    def __init__(self, app):
        from .panel import picker, row
        super().__init__(orientation=Gtk.Orientation.VERTICAL)
        self.app, self.config = app, app.config
        config = self.config

        def choice(words, key, pairs):
            self.append(row(words, picker(pairs, config[key], lambda value: config.put(key, value))))

        choice("Quality", "quality", [("small", "Small file"), ("good", "Good"), ("best", "Best")])
        choice("Resolution", "resolution", [("full", "Same as the screen"), ("1080", "1080p"), ("720", "720p")])
        choice("Frames a second", "fps", [(24, "24"), (30, "30"), (60, "60")])
        choice("Largest file", "limit_mb", [(0, "No limit"), (25, "25 MB"), (50, "50 MB"), (100, "100 MB"),
                                            (200, "200 MB"), (500, "500 MB")])
        choice("Planned length", "planned_minutes", [(n, f"{n} minute" + ("s" if n > 1 else ""))
                                                     for n in (1, 2, 3, 5, 10, 15, 20, 30, 60)])
        choice("Rewind by", "rewind_seconds", [(n, f"{n} seconds") for n in (3, 5, 10, 15, 30)])
        choice("Countdown", "countdown", [(0, "None"), (3, "3 seconds"), (5, "5 seconds"), (10, "10 seconds")])
        choice("Voice timing", "voice_delay_ms", [(n, "As it comes" if n == 0 else f"{n} ms later")
                                                  for n in (0, 40, 80, 120, 160, 200)])
        self.folder = Gtk.Button(hexpand=True, valign=Gtk.Align.CENTER)
        self.folder.connect("clicked", self._pick_folder)
        self.append(row("Save in", self.folder))
        self._show_folder()
        chip = Gtk.Switch(active=config["hardware"], valign=Gtk.Align.CENTER, halign=Gtk.Align.END, hexpand=True)
        chip.set_tooltip_text("Turn this off if videos look broken")
        chip.connect("notify::active", lambda s, _p: config.put("hardware", s.get_active()))
        self.append(row("Use graphics chip", chip))
        self.after = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        self.append(self.after)
        self._keys()

    def _keys(self):
        while child := self.after.get_first_child():
            self.after.remove(child)
        if screen.session_kind() == "niri":
            on = Gtk.Switch(active=keys.installed(), valign=Gtk.Align.CENTER, halign=Gtk.Align.END, hexpand=True)
            on.connect("notify::active", self._niri)
            self.after.append(_wide("Shortcut keys, and hide the side bar from videos", on))
            if keys.installed():
                for name, _key, words in keys.KEYS:
                    self.after.append(_wide(words, Gtk.Label(label=keys.shortcut(name), css_classes=["quiet"])))
        else:
            self._lines("You can give these commands shortcut keys in your desktop settings:",
                        "\n".join(f"send {name}" for name, _key, _words in keys.KEYS))

    def _niri(self, *_):
        good, text = keys.remove_from_niri() if keys.installed() else keys.add_to_niri()
        if not good:
            self.app.panel.settings_notice.show_text(text)
        GLib.idle_add(self._keys)

    def _lines(self, words, text):
        self.after.append(Gtk.Label(label=words, wrap=True, xalign=0, margin_top=14, max_width_chars=40))
        holder = Gtk.Box(spacing=8, css_classes=["lines"], margin_top=6)
        holder.append(Gtk.Label(label=text, xalign=0, hexpand=True, selectable=True, css_classes=["monospace", "caption"]))
        copy = Gtk.Button(icon_name="edit-copy-symbolic", tooltip_text="Copy", valign=Gtk.Align.START)
        copy.connect("clicked", lambda *_: (self.get_clipboard().set(text), copy.set_icon_name("object-select-symbolic")))
        holder.append(copy)
        self.after.append(holder)

    def _show_folder(self):
        folder = str(self.config.folder).replace(GLib.get_home_dir(), "~")
        label = Gtk.Label(label=folder, xalign=0, ellipsize=3)
        self.folder.set_child(label)

    def _pick_folder(self, *_):
        def chosen(dialog, result):
            try:
                folder = dialog.select_folder_finish(result)
            except GLib.Error:
                return
            self.config.put("folder", folder.get_path())
            self._show_folder()

        start = self.config.folder if self.config.folder.exists() else GLib.get_home_dir()
        Gtk.FileDialog(title="Save videos in", initial_folder=Gio.File.new_for_path(str(start))).select_folder(
            self.get_root(), None, chosen)
