#!/bin/bash
# Installs Send on a Mac for this user. Run it again to update.
#   install.sh --remove   remove the app (your recordings and settings stay)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
app=$HOME/Applications/Send.app
command=$HOME/.local/bin/send

if [ -x "$app/Contents/MacOS/send" ] && "$app/Contents/MacOS/send" status 2>/dev/null | grep -qE '^(starting|recording|paused|saving)'; then
  echo "Send is recording now. Finish that first, then run this again."
  exit 1
fi
[ -x "$app/Contents/MacOS/send" ] && "$app/Contents/MacOS/send" quit >/dev/null 2>&1 || true
ours() { [ -L "$command" ] && [[ $(readlink "$command") == *Send.app* ]]; }
if [ "${1:-}" = --remove ]; then
  rm -rf "$app"
  if ours; then rm "$command"; fi
  echo "Send is removed. Your recordings are still there."
  exit
fi

ask() { local answer; read -rp "$1 [Y/n] " answer </dev/tty && [[ ! $answer =~ ^[Nn] ]]; }
brew=$(command -v brew || ls /opt/homebrew/bin/brew /usr/local/bin/brew 2>/dev/null | head -1 || true)
if [ -z "$brew" ]; then
  echo "Send uses Homebrew to get its video parts. Install it from https://brew.sh, then run this again."
  exit 1
fi
if ! "$brew" list gstreamer >/dev/null 2>&1; then
  echo "Send needs GStreamer, which makes the videos:  brew install gstreamer"
  ask "Do it now?" && "$brew" install gstreamer
fi

ready=$here/Send.app
if [ ! -d "$ready" ] || ! "$ready/Contents/MacOS/send-app" --version >/dev/null 2>&1; then
  root=$(dirname "$here")
  if [ ! -f "$root/Cargo.toml" ]; then echo "The ready program does not start on this Mac. Get the source and run this again."; exit 1; fi
  if ! command -v cargo >/dev/null; then
    echo "Send is built on this Mac. That needs Rust:  brew install rust pkgconf"
    ask "Do it now?" && "$brew" install rust pkgconf
  fi
  echo "Building Send. The first time takes some minutes."
  PATH="$(dirname "$brew"):$PATH" cargo build --release --quiet --manifest-path "$root/Cargo.toml" -p send-app -p send
  made=$(mktemp -d); bash "$here/bundle.sh" "${CARGO_TARGET_DIR:-$root/target}/release" "$made" >/dev/null; ready=$made/Send.app
fi
mkdir -p "$HOME/Applications" "$(dirname "$command")"
rm -rf "$app"; cp -R "$ready" "$app"
xattr -cr "$app"
if [ ! -e "$command" ] || ours; then ln -sf "$app/Contents/MacOS/send" "$command"; fi
echo "Send is ready. It is in the Applications folder of your home folder."
echo "The first time, macOS asks to allow the screen, the camera and the microphone. After you allow the screen, open Send again."
open "$app"
