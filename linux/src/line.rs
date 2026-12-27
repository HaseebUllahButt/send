//! How the command and the app talk: one line there, one answer back. Both programs use this file.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::env;

pub const HELP: &str = "Send: records your screen, your face and your voice.

  send                open Send
  send go             open Send, then record, then stop (for one key)
  send start          start with your last choices
  send stop           finish and save
  send pause          pause
  send resume         continue
  send toggle         pause or continue
  send rewind         go back 5 seconds and record on (again to go further)
  send rewind 20      go back 20 seconds
  send rewind mark    go back to the last mark
  send undo           undo the last rewind
  send mark           mark a good point
  send retry          start again, and keep this take
  send discard        delete this take
  send mute           mute or unmute the microphone
  send face top-left  put the face in a corner (also top-right, bottom-left, bottom-right)
  send face hide      hide or show the face (also: mirror, circle, rounded, square)
  send status         say what is going on
  send quit           close Send
  send niri           add the shortcut keys to niri (send niri remove takes them out)
";

pub fn socket() -> PathBuf {
    let place = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let screen = env::var("WAYLAND_DISPLAY").or_else(|_| env::var("DISPLAY")).unwrap_or_default();
    place.join(format!("send-{}.sock", screen.replace(['/', ':'], "-")))
}

/// Ask the app that runs. None when there is none.
pub fn ask(words: &[String]) -> Option<(bool, String)> {
    let mut line = UnixStream::connect(socket()).ok()?;
    line.write_all((words.join("\x1f") + "\n").as_bytes()).ok()?;
    let mut answer = String::new();
    line.read_to_string(&mut answer).ok()?;
    let (good, said) = answer.split_at_checked(1)?;
    Some((good == "+", said.to_owned()))
}
