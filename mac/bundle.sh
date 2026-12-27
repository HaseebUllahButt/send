#!/bin/bash
# Makes Send.app from the built programs: mac/bundle.sh <folder with the programs> <where to put Send.app>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); app=$2/Send.app
rm -rf "$app"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$1/send" "$1/send-app" "$app/Contents/MacOS/"
cp "$here/Info.plist" "$app/Contents/"
icons=$(mktemp -d)/Send.iconset; mkdir "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size "$here/icon.png" --out "$icons/icon_${size}x$size.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) "$here/icon.png" --out "$icons/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Send.icns"
codesign --force --deep --sign - "$app"
echo "$app"
