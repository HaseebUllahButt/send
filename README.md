# Send

Records your whole screen, your face and your voice. Your face sits on the screen in a bubble. Drag it anywhere, even while you record. The video shows it where you put it.

## Install on Linux

Download `send-linux-x86_64.tar.gz` from the releases page and unpack it. Then run:

    send/install.sh

With the GitHub command line tool, this does all of it:

    gh release download -R HaseebUllahButt/send -p '*linux*' -O - | tar xz && send/install.sh

It says which packages are missing and asks before it adds them. Run it again to update.
To remove Send: `send/install.sh --remove`. Your recordings stay.

To build it yourself, clone this repository and run `./install.sh`. The first build takes some minutes.

## Record

1. Open **Send** from your app menu, or press Super+Alt+S.
2. Press the red button. It counts 3, 2, 1.
3. Talk. Press the red square to stop.

The finished video opens on a small card. Play it, trim it, show it in its folder, or record again.
Videos are in `Videos/Send`. They are MP4 files (H.264 and AAC), ready to upload.

While you record, the bar has:

| Button | Key on niri | What it does |
| --- | --- | --- |
| Stop | Super+Alt+S | Finish and show the video |
| Pause | Super+Alt+Space or Super+Alt+P | Pause, and continue |
| Rewind | Super+Alt+Z | Go back 5 seconds and record on. Press again to go further |
| Retry | Super+Alt+R | Start again. The old take is kept |
| Gear | | Mute (Super+Alt+A), mark a point (Super+Alt+X), undo, notes, delete |

The bar fades when you do not use it. Drag it to the other side of the screen if it is in the way.
Drag your face to move it. Drag its edge to change its size. Rest the pointer on it for the shape, mirror and hide buttons.

If one of these keys is in use on your computer, Send takes a free one. The gear, **More**, **Shortcut keys** shows yours.

## Good to know

- **Size limit.** The default is 100 MB. A 5 minute video stays under it.
- **Notes.** Press the gear, More, Notes. On niri you can open them while you record, and the video does not show them.
- **Crash.** The video up to that moment is safe. Send saves it the next time you open it.
- **An area or one window.** Press the gear, More, Record.

## What works where

| Desktop | State |
| --- | --- |
| niri | Tested. The bar, tips, countdown and notes are not in the video |
| Sway | Tested. This desktop cannot keep the bar out of a video, so the bar goes away while you record. Move the mouse to its place to use it |
| X11 | Tested on a small X server with the picom compositor. The bar goes away while you record, as on Sway. Without a compositor Send does not open, and says so |
| Hyprland, KDE Plasma | Expected to work like Sway, not tested |
| GNOME | GNOME does not let an app place its windows, so Send runs through X11 there. Expected to work, not tested |
| macOS | Not ready yet |

It uses the graphics card to make the video when it can, and the processor when it cannot.

## For scripts

`send help` lists the commands, such as `send start`, `send pause` and `send stop`.

## Packages

GStreamer 1.22 or newer (Ubuntu 24.04, Debian 12, Fedora 38 and later have it) with its good, bad, ugly and libav parts, the PipeWire part of GStreamer, and a Vulkan driver for the graphics card. To build it: Rust 1.88 or newer.

The windows are drawn with [Rune](https://github.com/anomalyco/rune). Rune is not released yet, so Send uses one fixed version of it.

## Licence

MIT. The icons are from [Lucide](https://lucide.dev) (ISC licence).
