#!/usr/bin/env bash
# Runs a command inside a private, invisible Sway desktop. It has its own message bus and its
# own PipeWire, with no real camera, microphone or speakers. Nothing touches your real desktop.
#   tests/desktop.sh python3 tests/check.py
# The portal comes from the xdg-desktop-portal-wlr package, or from the folder in XDPW.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
XDPW=${XDPW:-}
missing=""
for tool in sway pipewire wireplumber dbus-run-session wayland-scanner cc ffmpeg; do
  command -v "$tool" >/dev/null || missing="$missing $tool"
done
[ -x "$XDPW/usr/lib/xdg-desktop-portal-wlr" ] || missing="$missing xdg-desktop-portal-wlr"
if [ -n "$missing" ]; then
  echo "Skipped: the desktop test needs these packages:$missing"
  echo "You can also unpack xdg-desktop-portal-wlr into a folder and set XDPW to that folder."
  exit 0
fi
work=$(mktemp -d /tmp/dr.XXXXXX)
mkdir -m 700 "$work/run"; mkdir -p "$work/config/xdg-desktop-portal-wlr" "$work/config/wireplumber/wireplumber.conf.d" "$work/config/xdg-desktop-portal" "$work/portals"
cat > "$work/sway" <<S
output HEADLESS-1 resolution ${SIZE:-1920x1080} position 0 0 scale ${SCALE:-1.2} bg #7a8b99 solid_color
default_border none
S
cat > "$work/config/xdg-desktop-portal-wlr/config" <<S
[screencast]
chooser_type=none
output_name=HEADLESS-1
max_fps=60
S
printf '[preferred]\ndefault=wlr\n' > "$work/config/xdg-desktop-portal/portals.conf"
cat > "$work/config/wireplumber/wireplumber.conf.d/none.conf" <<S
wireplumber.profiles = { main = { monitor.alsa = disabled, monitor.alsa-midi = disabled, monitor.v4l2 = disabled, monitor.libcamera = disabled, monitor.bluez = disabled, monitor.bluez-midi = disabled } }
S
cp "$XDPW/usr/share/xdg-desktop-portal/portals/wlr.portal" "$work/portals/"
"$here/tests/build_pointer.sh" "$work"
export WORK=$work HERE=$here XDPW
cat > "$work/inside.sh" <<'S'
pids=()
pipewire >"$WORK/pipewire.log" 2>&1 & pids+=($!)
sleep 0.3
wireplumber >"$WORK/wireplumber.log" 2>&1 & pids+=($!)
sway -c "$WORK/sway" >"$WORK/sway.log" 2>&1 & pids+=($!)
for _ in $(seq 80); do ls "$XDG_RUNTIME_DIR"/wayland-? >/dev/null 2>&1 && ls "$XDG_RUNTIME_DIR"/sway-ipc* >/dev/null 2>&1 && break; sleep 0.05; done
export WAYLAND_DISPLAY=$(basename "$(ls "$XDG_RUNTIME_DIR"/wayland-? | head -1)") SWAYSOCK=$(ls "$XDG_RUNTIME_DIR"/sway-ipc*)
dbus-update-activation-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP SWAYSOCK >/dev/null 2>&1 || true
# Version 0.8.4 can crash. systemd starts it again on a real desktop, so do the same here.
(trap 'kill $(jobs -p) 2>/dev/null; exit' TERM
 while :; do "$XDPW/usr/lib/xdg-desktop-portal-wlr" -l "${XDPW_LOG:-INFO}" >>"$WORK/xdpw.log" 2>&1 & wait $!; echo "portal ended" >>"$WORK/xdpw.log"; sleep 0.1; done) & pids+=($!)
sleep 0.3
/usr/lib/xdg-desktop-portal >"$WORK/portal.log" 2>&1 & pids+=($!)
sleep 0.5
"$@"; code=$?
kill "${pids[@]}" 2>/dev/null
wait 2>/dev/null
exit $code
S
code=0
env -u NIRI_SOCKET -u DISPLAY -u WAYLAND_DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE -u PULSE_SERVER -u DBUS_SESSION_BUS_ADDRESS \
  XDG_RUNTIME_DIR="$work/run" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" HOME="$work" \
  XDG_CURRENT_DESKTOP=sway XDG_SESSION_TYPE=wayland WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 \
  XDG_DESKTOP_PORTAL_DIR="$work/portals" PYTHONPATH="$here/linux" GSETTINGS_BACKEND=memory NO_AT_BRIDGE=1 \
  dbus-run-session -- bash "$work/inside.sh" "$@" || code=$?
if [ -n "${KEEP:-}" ]; then echo "kept $work"; else fusermount3 -uq "$work/run/doc" "$work/run/gvfs" 2>/dev/null || true; rm -rf "$work"; fi
exit $code
