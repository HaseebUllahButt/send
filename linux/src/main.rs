//! Send. The same program is the app and the command: the command talks to the app that runs, or becomes it.

mod app;
mod area;
mod bar;
mod card;
mod face;
mod glyph;
mod keys;
mod options;
mod place;
mod theme;

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;
use std::{env, fs, process, thread};

pub const ID: &str = "io.github.haseebullahbutt.Send";

const HELP: &str = "Send: records your screen, your face and your voice.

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

fn socket() -> PathBuf {
    let place = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let screen = env::var("WAYLAND_DISPLAY").or_else(|_| env::var("DISPLAY")).unwrap_or_default();
    place.join(format!("send-{}.sock", screen.replace(['/', ':'], "-")))
}

/// The local date and time, for file names.
pub fn stamp() -> String {
    gtk::glib::DateTime::now_local().and_then(|t| t.format("%Y%m%d-%H%M%S")).map(Into::into).unwrap_or_default()
}

/// Ask the app that runs. None when there is none.
fn ask(words: &[String]) -> Option<(bool, String)> {
    let mut line = UnixStream::connect(socket()).ok()?;
    line.write_all((words.join("\x1f") + "\n").as_bytes()).ok()?;
    let mut answer = String::new();
    line.read_to_string(&mut answer).ok()?;
    let (good, said) = answer.split_at_checked(1)?;
    Some((good == "+", said.to_owned()))
}

fn say(answer: (bool, String)) -> ! {
    if !answer.1.is_empty() {
        if answer.0 { println!("{}", answer.1) } else { eprintln!("{}", answer.1) }
    }
    process::exit(if answer.0 { 0 } else { 1 })
}

fn main() {
    let words: Vec<String> = env::args().skip(1).collect();
    let words = if words.is_empty() { vec!["open".to_owned()] } else { words };
    match words[0].as_str() {
        "help" | "--help" | "-h" => return print!("{HELP}"),
        "--version" => return println!("send {}", env!("CARGO_PKG_VERSION")),
        "niri" => {
            let done = if words.get(1).is_some_and(|w| w == "remove") { keys::remove() } else { keys::add() };
            say(match done { Ok(said) => (true, said), Err(why) => (false, why) })
        }
        "check" => {
            let missing = missing();
            say((missing.is_empty(), missing.join(" ")))
        }
        _ => {}
    }
    if let Some(answer) = ask(&words) {
        say(answer);
    }
    match words[0].as_str() {
        "status" => say((true, "Nothing is recording.".into())),
        "quit" => return,
        "open" | "go" | "start" => {}
        _ if HELP.contains(&format!("  send {} ", words[0])) => say((false, "Send is not open.".into())),
        other => say((false, format!("Send does not know \"{other}\". Try: send help"))),
    }

    // Become the app. The command returns at once, or for "start" when it records.
    let path = socket();
    let _ = fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(why) => say((false, format!("Send could not start. {why}"))),
    };
    if env::var_os("SEND_STAY").is_none() {
        // SAFETY: there is only this one thread yet.
        unsafe {
            match libc::fork() {
                0 => {
                    libc::setsid();
                    quiet();
                }
                child if child > 0 => {
                    if words[0] == "start" {
                        thread::sleep(Duration::from_millis(100));
                        say(ask(&["wait".into()]).unwrap_or((false, "Send could not start.".into())));
                    }
                    libc::_exit(0)
                }
                _ => {}
            }
        }
    }
    app::run(listener, words);
    let _ = fs::remove_file(&path);
}

/// For the installer: the GStreamer parts that this computer does not have.
fn missing() -> Vec<&'static str> {
    if gst::init().is_err() {
        return vec!["gstreamer"];
    }
    let lost = |all: &[&'static str]| !all.iter().any(|name| gst::ElementFactory::find(name).is_some());
    let needed: [&[&str]; 10] = [
        &["pipewiresrc"], &["v4l2src"], &["pulsesrc"], &["mp4mux"], &["h264parse"], &["aacparse"], &["jpegdec"],
        &["ximagesrc"], &["x264enc", "openh264enc"], &["avenc_aac", "fdkaacenc", "voaacenc"],
    ];
    needed.iter().filter(|all| lost(all)).map(|all| all[0]).collect()
}

/// The app outlives the terminal, so its words go to a file.
fn quiet() {
    let log = socket().with_extension("log");
    let (Ok(log), Ok(nothing)) = (fs::File::create(log), fs::File::open("/dev/null")) else { return };
    use std::os::fd::AsRawFd;
    // SAFETY: plain descriptors that this process owns.
    unsafe {
        libc::dup2(nothing.as_raw_fd(), 0);
        libc::dup2(log.as_raw_fd(), 1);
        libc::dup2(log.as_raw_fd(), 2);
    }
}
