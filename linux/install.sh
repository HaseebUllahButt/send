#!/usr/bin/env bash
# Installs Send for this user. Run it again to update.
#   install.sh            install, and ask before it adds missing system packages
#   install.sh --niri     also add the niri shortcut keys, with no question
#   install.sh --remove   remove the app (your recordings and settings stay)
# SEND_BIN=/a/folder uses programs that are already built (send and send-app).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
id=io.github.haseebullahbutt.Send
data=${XDG_DATA_HOME:-$HOME/.local/share}
settings=${XDG_CONFIG_HOME:-$HOME/.config}
bin=$HOME/.local/bin
lib=$HOME/.local/lib/send

# Another program may already be called "send" (some mail tools are). Never replace it.
ours() { grep -qs "io.github.haseebullahbutt.Send\|send_recorder" "$1"; }
command=send
other=$(type -ap send | while read -r found; do ours "$found" || { echo "$found"; break; }; done || true)
[ -z "$other" ] || command=send-recorder

# Never change the app under a recording.
if [ -x "$bin/$command" ] && "$bin/$command" status 2>/dev/null | grep -qE '^(starting|recording|paused|saving|working)'; then
  echo "Send is recording now. Finish that first, then run this again."
  exit 1
fi

if [ "${1:-}" = --remove ]; then
  if [ -x "$bin/$command" ]; then
    "$bin/$command" quit >/dev/null 2>&1 || true
    "$bin/$command" niri remove
    rm "$bin/$command"
  fi
  rm -rf "$lib" "$data/send" "$data/applications/$id.desktop" "$data/icons/hicolor/scalable/apps/$id.svg"
  echo "Send is removed. Your recordings are still there."
  exit
fi

ask() { # question: yes unless the answer is no. No terminal means no.
  local answer
  [ -r /dev/tty ] && read -rp "$1 [Y/n] " answer </dev/tty 2>/dev/null && [[ ! $answer =~ ^[Nn] ]]
}

# The packages that Send uses, for each family of systems. The second list is only to build it.
if command -v pacman >/dev/null; then
  add="pacman -S --needed"
  use="vulkan-icd-loader gst-plugins-base gst-plugins-good gst-plugins-bad-libs gst-plugins-ugly gst-libav gst-plugin-pipewire gst-plugin-va xdg-desktop-portal-gtk"
  build="git rust pkgconf gcc"
  # A graphics driver that works on every computer, when there is none.
  ls /usr/share/vulkan/icd.d/*.json >/dev/null 2>&1 || use="$use vulkan-swrast"
elif command -v dnf >/dev/null; then
  add="dnf install --skip-unavailable"
  use="vulkan-loader mesa-vulkan-drivers gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugins-ugly gstreamer1-plugin-openh264 gstreamer1-plugin-libav pipewire-gstreamer xdg-desktop-portal-gtk"
  build="git cargo gcc gstreamer1-devel gstreamer1-plugins-base-devel"
elif command -v apt-get >/dev/null; then
  add="apt-get install"
  use="libvulkan1 mesa-vulkan-drivers gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav gstreamer1.0-pipewire xdg-desktop-portal-gtk"
  build="git cargo gcc pkg-config libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev"
elif command -v zypper >/dev/null; then
  add="zypper install"
  use="libvulkan1 gstreamer-plugins-base gstreamer-plugins-good gstreamer-plugins-bad gstreamer-plugins-ugly gstreamer-plugins-libav gstreamer-plugin-pipewire xdg-desktop-portal-gtk"
  build="git cargo gcc gstreamer-devel gstreamer-plugins-base-devel"
else
  add="" use="" build=""
fi

get() { # why, packages
  echo "$1"
  if [ -z "$add" ]; then
    echo "Install them with your package manager (the README lists them), then run this again."
    return 1
  fi
  echo "  sudo $add $2"
  # shellcheck disable=SC2086
  ask "Do it now?" && sudo $add $2 </dev/tty
}

# The program: one that is given, a ready one from the download page, or build it here.
program=${SEND_BIN:-}
works() { [ -x "$1/send-app" ] && "$1/send-app" --version >/dev/null 2>&1; }
if [ -z "$program" ] && [ -x "$here/send-app" ]; then
  program=$here # from the download
  works "$program" || get "Send needs these packages:" "$use" || true
  works "$program" || { echo "The ready program does not start on this system. Get the source and run this again."; exit 1; }
fi
if [ -z "$program" ]; then
  root=$(dirname "$here")
  can_build() { command -v cargo >/dev/null && command -v git >/dev/null && pkg-config --exists gstreamer-app-1.0 gstreamer-video-1.0; }
  can_build || get "Send is built on this computer. That needs these packages:" "$use $build" || true
  can_build || { echo "Send cannot be built yet. Add the packages above, then run this again."; exit 1; }
  echo "Building Send. The first time takes some minutes."
  cargo build --release --quiet --manifest-path "$root/Cargo.toml" -p send-app -p send
  program=${CARGO_TARGET_DIR:-$root/target}/release
fi

if lost=$("$program/send-app" check 2>&1); then :; else
  get "Some video and sound parts are missing: $lost" "$use" || true
  "$program/send-app" check >/dev/null 2>&1 || echo "Still missing: $("$program/send-app" check 2>&1 || true)"
fi

if [ -x "$bin/$command" ]; then "$bin/$command" quit >/dev/null 2>&1 || true; fi
mkdir -p "$bin" "$lib" "$data/applications" "$data/icons/hicolor/scalable/apps"
rm -rf "$data/send" # an older version lived here
install -m 755 "$program/send-app" "$lib/send-app"
install -m 755 "$program/send" "$bin/$command"
cp "$here/data/$id.svg" "$data/icons/hicolor/scalable/apps/"
sed "s|^Exec=.*|Exec=$bin/$command|" "$here/data/$id.desktop" > "$data/applications/$id.desktop"
update-desktop-database "$data/applications" 2>/dev/null || true
gtk-update-icon-cache -q "$data/icons/hicolor" 2>/dev/null || true

echo "Send is ready. Open it from your app menu."
if [ -n "$other" ]; then
  echo "You already have another program called send ($other). It was not changed."
  echo "So the command for this app is send-recorder. Use that name in place of send."
fi
if [ -n "${NIRI_SOCKET:-}" ] && ! grep -qs "cfg/send.kdl" "$settings/niri/config.kdl"; then
  echo
  echo "On niri, Send can add shortcut keys that work in every app, and keep its bar out of your videos."
  echo "It adds one small file to your niri settings, and makes a backup first."
  if [ "${1:-}" = --niri ] || ask "Turn this on?"; then "$bin/$command" niri || true
  else echo "You can turn it on later, in Settings."; fi
fi
