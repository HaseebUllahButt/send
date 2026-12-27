//! The Send app. The small `send` command starts it (see command/).

use send_app::line::{HELP, ask, socket};
use send_app::{app, keys};
use std::os::unix::net::UnixListener;
use std::time::Duration;
use std::{env, fs, process, thread};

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

    if env::var_os("WAYLAND_DISPLAY").is_none() && !send_engine::composited() {
        let why = "Send needs see-through windows. Start a compositor such as picom, then open Send again.";
        let _ = process::Command::new("notify-send").args(["Send", why]).status();
        say((false, why.into()));
    }

    // Become the app. The command returns at once, or for "start" when it records.
    let path = socket();
    let _ = fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(why) => say((false, format!("Send could not start. {why}"))),
    };
    // A Mac app may not split itself. There the `send` command starts it in the background.
    if env::var_os("SEND_STAY").is_none() && !cfg!(target_os = "macos") {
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

/// For the installer: the parts that this computer does not have.
fn missing() -> Vec<&'static str> {
    if gst::init().is_err() {
        return vec!["gstreamer"];
    }
    let lost = |all: &[&'static str]| !all.iter().any(|name| gst::ElementFactory::find(name).is_some());
    if cfg!(target_os = "macos") {
        let parts = [["avfvideosrc"], ["osxaudiosrc"], ["mp4mux"], ["h264parse"], ["aacparse"], ["x264enc"], ["avenc_aac"]];
        return parts.iter().filter(|part| lost(*part)).map(|part| part[0]).collect();
    }
    let needed: [&[&str]; 11] = [
        &["videoconvertscale"], &["pipewiresrc"], &["v4l2src"], &["pulsesrc"], &["mp4mux"], &["h264parse"], &["aacparse"],
        &["jpegdec"], &["ximagesrc"], &["x264enc", "openh264enc"], &["avenc_aac", "fdkaacenc", "voaacenc"],
    ];
    let mut missing: Vec<_> = needed.iter().filter(|all| lost(all)).map(|all| all[0]).collect();
    let drivers = ["/usr/share", "/usr/local/share", "/etc", "/run/opengl-driver/share"];
    let found = |place: &&str| fs::read_dir(format!("{place}/vulkan/icd.d")).is_ok_and(|mut files| files.next().is_some());
    if !drivers.iter().any(|place| found(&place)) {
        missing.push("vulkan");
    }
    missing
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
