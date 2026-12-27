#!/usr/bin/env bash
# Installs Demo Recorder for this user. Run it again to update.
#   install.sh            install, and ask before adding missing system packages
#   install.sh --remove   remove the app (your recordings and settings stay)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
id=io.github.haseebullahbutt.DemoRecorder
data=${XDG_DATA_HOME:-$HOME/.local/share}
app=$data/demo-recorder
bin=$HOME/.local/bin

if [ "${1:-}" = --remove ]; then
  rm -rf "$app" "$bin/demo-recorder" "$data/applications/$id.desktop" "$data/icons/hicolor/scalable/apps/$id.svg"
  echo "Demo Recorder is removed. Your recordings are still there."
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

mkdir -p "$app" "$bin" "$data/applications" "$data/icons/hicolor/scalable/apps"
rm -rf "$app/demo_recorder"
cp -r "$here/demo_recorder" "$app/"
rm -rf "$app/demo_recorder/__pycache__"
cat > "$bin/demo-recorder" <<S
#!/bin/sh
PYTHONPATH="$app" exec /usr/bin/env python3 -m demo_recorder "\$@"
S
chmod +x "$bin/demo-recorder"
cp "$here/data/$id.svg" "$data/icons/hicolor/scalable/apps/"
sed "s|^Exec=.*|Exec=$bin/demo-recorder|" "$here/data/$id.desktop" > "$data/applications/$id.desktop"
update-desktop-database "$data/applications" 2>/dev/null || true
gtk-update-icon-cache -q "$data/icons/hicolor" 2>/dev/null || true

echo "Demo Recorder is ready. Open it from your app menu, or type: demo-recorder"
case ":$PATH:" in *":$bin:"*) ;; *) echo "To use the command, add $bin to your PATH." ;; esac
lost=$(missing || true)
[ -z "$lost" ] || echo "Still missing: $lost"
