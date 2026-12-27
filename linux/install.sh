#!/usr/bin/env bash
# Installs Send for this user. Run it again to update.
#   install.sh            install, and ask before adding missing system packages
#   install.sh --niri     also add the niri shortcut keys, with no question
#   install.sh --remove   remove the app (your recordings and settings stay)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
id=io.github.haseebullahbutt.Send
data=${XDG_DATA_HOME:-$HOME/.local/share}
app=$data/send
bin=$HOME/.local/bin
settings=${XDG_CONFIG_HOME:-$HOME/.config}

# Another program may already be called "send" (some mail tools are). Never replace it.
command=send
other=$(type -ap send | while read -r found; do grep -qs send_recorder "$found" || { echo "$found"; break; }; done || true)
[ -z "$other" ] || command=send-recorder

# Never change the app under a recording.
if [ -x "$bin/$command" ] && "$bin/$command" status 2>/dev/null | grep -qE '^(starting|recording|paused|working)'; then
  echo "Send is recording now. Finish that first, then run this again."
  exit 1
fi

if [ "${1:-}" = --remove ]; then
  [ ! -x "$bin/$command" ] || "$bin/$command" niri remove
  [ ! -f "$bin/$command" ] || rm "$bin/$command"
  rm -rf "$app" "$data/applications/$id.desktop" "$data/icons/hicolor/scalable/apps/$id.svg"
  echo "Send is removed. Your recordings are still there."
  exit
fi

missing() {
  /usr/bin/env python3 - <<'P'
import ctypes, sys
lost = []
try:
    import cairo, gi
    for name, version in (("Gtk", "4.0"), ("Adw", "1"), ("Gst", "1.0")):
        gi.require_version(name, version)
    from gi.repository import Gst
    Gst.init(None)
    for part in ("pipewiresrc", "v4l2src", "pulsesrc", "mp4mux", "h264parse", "aacparse", "level", "jpegdec", "ximagesrc"):
        if not Gst.ElementFactory.find(part):
            lost.append(part)
    if not any(Gst.ElementFactory.find(e) for e in ("x264enc", "openh264enc")):
        lost.append("x264enc")
    if not any(Gst.ElementFactory.find(e) for e in ("avenc_aac", "fdkaacenc", "voaacenc")):
        lost.append("avenc_aac")
except (ImportError, ValueError) as error:
    lost.append(str(error))
try:
    ctypes.CDLL("libgtk4-layer-shell.so.0")
except OSError:
    lost.append("gtk4-layer-shell")
print(", ".join(lost))
P
}

lost=$(missing || echo "Python 3")
if [ -n "$lost" ]; then
  if command -v pacman >/dev/null; then
    get="pacman -S --needed python python-gobject python-cairo gtk4 libadwaita gtk4-layer-shell gst-plugins-base gst-plugins-good gst-plugins-bad-libs gst-plugins-ugly gst-libav gst-plugin-pipewire gst-plugin-va"
  elif command -v dnf >/dev/null; then
    get="dnf install --skip-unavailable python3-gobject python3-cairo gtk4 libadwaita gtk4-layer-shell gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugins-ugly gstreamer1-plugin-openh264 gstreamer1-plugin-libav pipewire-gstreamer"
  elif command -v apt-get >/dev/null; then
    layer=$(apt-cache show gir1.2-gtk4layershell-1.0 >/dev/null 2>&1 && echo gir1.2-gtk4layershell-1.0 || true)
    get="apt-get install python3-gi python3-gi-cairo python3-cairo gir1.2-gtk-4.0 gir1.2-adw-1 gir1.2-gst-plugins-base-1.0 gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav gstreamer1.0-pipewire gstreamer1.0-gl $layer"
  elif command -v zypper >/dev/null; then
    get="zypper install python3-gobject python3-cairo typelib-1_0-Gtk-4_0 typelib-1_0-Adw-1 gtk4-layer-shell gstreamer-plugins-base gstreamer-plugins-good gstreamer-plugins-bad gstreamer-plugins-ugly gstreamer-plugins-libav gstreamer-plugin-pipewire"
  else
    get=""
  fi
  echo "Some parts are missing: $lost"
  if [ -z "$get" ]; then
    echo "Install them with your package manager (the README lists them), then run this again."
  else
    echo "This adds them:"
    echo "  sudo $get"
    # shellcheck disable=SC2086
    if [ -r /dev/tty ] && read -rp "Do it now? [Y/n] " answer </dev/tty && [[ ! $answer =~ ^[Nn] ]]; then
      sudo $get </dev/tty || echo "That did not finish. You can run the line above yourself."
    fi
  fi
fi

# Until December 2026 this app was called Demo Recorder. Move its settings, and clear its old menu entry.
old=io.github.haseebullahbutt.DemoRecorder
if [ -f "$settings/demo-recorder/settings.json" ]; then
  mkdir -p "$settings/send"
  [ -e "$settings/send/settings.json" ] || mv "$settings/demo-recorder/settings.json" "$settings/send/"
  rm -f "$settings/demo-recorder/settings.json"
  rmdir "$settings/demo-recorder" 2>/dev/null || true
fi
rm -rf "$data/demo-recorder"
rm -f "$bin/demo-recorder" "$data/applications/$old.desktop" "$data/icons/hicolor/scalable/apps/$old.svg"

mkdir -p "$app" "$bin" "$data/applications" "$data/icons/hicolor/scalable/apps"
rm -rf "$app/send_recorder"
cp -r "$here/send_recorder" "$app/"
rm -rf "$app/send_recorder/__pycache__"
cat > "$bin/$command" <<S
#!/bin/sh
PYTHONPATH="$app" exec /usr/bin/env python3 -m send_recorder "\$@"
S
chmod +x "$bin/$command"
cp "$here/data/$id.svg" "$data/icons/hicolor/scalable/apps/"
sed "s|^Exec=.*|Exec=$bin/$command|" "$here/data/$id.desktop" > "$data/applications/$id.desktop"
update-desktop-database "$data/applications" 2>/dev/null || true
gtk-update-icon-cache -q "$data/icons/hicolor" 2>/dev/null || true

echo "Send is ready. Open it from your app menu, or type: $command"
if [ -n "$other" ]; then
  echo "You already have another program called send ($other). It was not changed."
  echo "So the command for this app is send-recorder. Use that name in place of send."
fi
case ":$PATH:" in *":$bin:"*) ;; *) echo "To use the command, add $bin to your PATH." ;; esac
if [ -n "${NIRI_SOCKET:-}" ] && ! grep -qs "cfg/send.kdl" "$settings/niri/config.kdl"; then
  echo
  echo "On niri, Send can add shortcut keys that work in every app, and keep its side bar out of your videos."
  echo "It adds one small file to your niri settings, and makes a backup first."
  answer=y
  [ "${1:-}" = --niri ] || { [ -r /dev/tty ] && read -rp "Turn this on? [Y/n] " answer </dev/tty; } 2>/dev/null || answer=n
  if [[ ! $answer =~ ^[Nn] ]]; then "$bin/$command" niri || true
  else echo "You can turn it on later, from the bar or from Options."; fi
fi
lost=$(missing || true)
[ -z "$lost" ] || echo "Still missing: $lost"
