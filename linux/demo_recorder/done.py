"""Shown straight after a recording: play it, then hand it over."""

from .bar import clock
from .panel import Notice
from .toolkit import Adw, Gdk, Gio, GLib, Gtk, Pango


def size_words(count):
    return f"{count / 1e6:.0f} MB" if count >= 1e7 else f"{count / 1e6:.1f} MB"


class Done(Adw.ApplicationWindow):
    def __init__(self, app, path, seconds, message=None):
        super().__init__(application=app, title="Your recording", resizable=False, default_width=400)
        self.path, self.app = path, app
        file = Gio.File.new_for_path(str(path))
        body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12, css_classes=["panel"])
        notice = Notice()
        body.append(notice)
        if message:
            notice.show_text(message)
        body.append(Gtk.Label(label=path.name, css_classes=["done-name"], xalign=0,
                              ellipsize=Pango.EllipsizeMode.MIDDLE, tooltip_text=str(path)))
        body.append(Gtk.Label(label=f"{clock(seconds)}, {size_words(path.stat().st_size)}", xalign=0,
                              css_classes=["quiet"]))
        play = Gtk.Button(label="Play", css_classes=["record", "big"])
        play.connect("clicked", lambda *_: self._open(Gtk.FileLauncher(file=file).launch, notice))
        body.append(play)
        line = Gtk.Box(spacing=8, homogeneous=True)
        for words, action in (("Copy file", self._copy), ("Open folder", lambda: self._open(
                Gtk.FileLauncher(file=file).open_containing_folder, notice)), ("Record again", self._again)):
            made = Gtk.Button(label=words)
            made.connect("clicked", lambda _b, a=action: a())
            line.append(made)
        body.append(line)
        whole = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        header = Adw.HeaderBar()
        header.add_css_class("flat")
        whole.append(header)
        whole.append(body)
        self.set_content(whole)

    def _open(self, launch, notice):
        def finished(source, result):
            try:
                (source.launch_finish if launch.__name__ == "launch" else
                 source.open_containing_folder_finish)(result)
            except GLib.Error as error:
                if not error.matches(Gtk.DialogError.quark(), Gtk.DialogError.DISMISSED):
                    notice.show_text(f"No app could open it. The file is {self.path}")
        launch(self, None, finished)

    def _copy(self):
        files = Gdk.FileList.new_from_list([Gio.File.new_for_path(str(self.path))])
        self.get_clipboard().set_content(Gdk.ContentProvider.new_for_value(files))

    def _again(self):
        self.close()
        self.app.show_panel()
