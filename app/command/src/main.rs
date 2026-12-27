//! The `send` command. It loads no toolkit, so a shortcut key reaches the open app at once.
//! When the app is not open, it becomes the app.

#[path = "../../src/line.rs"]
mod line;

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, exit};
use std::{env, fs};

const PROGRAM: &str = if cfg!(target_os = "macos") { "Applications/Send.app/Contents/MacOS/send-app" } else { ".local/lib/send/send-app" };

/// macOS starts the app. Then ask it, because it may need a moment.
fn on_mac(words: &[String]) {
    let app = Path::new(&env::var_os("HOME").unwrap_or_default()).join("Applications/Send.app");
    if !Command::new("open").arg("-g").arg(&app).status().is_ok_and(|s| s.success()) {
        eprintln!("Send could not start {}.", app.display());
        exit(1);
    }
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Some((good, said)) = line::ask(words) {
            if !said.is_empty() {
                if good { println!("{said}") } else { eprintln!("{said}") }
            }
            exit(if good { 0 } else { 1 });
        }
    }
    eprintln!("Send does not answer.");
    exit(1);
}

fn main() {
    let words: Vec<String> = env::args().skip(1).collect();
    let words = if words.is_empty() { vec!["open".to_owned()] } else { words };
    match words[0].as_str() {
        "help" | "--help" | "-h" => return print!("{}", line::HELP),
        "niri" | "check" | "--version" => {}
        _ => if let Some((good, said)) = line::ask(&words) {
            if !said.is_empty() {
                if good { println!("{said}") } else { eprintln!("{said}") }
            }
            exit(if good { 0 } else { 1 });
        },
    }
    if cfg!(target_os = "macos") && !matches!(words[0].as_str(), "check" | "--version" | "status" | "quit") {
        return on_mac(&words);
    }
    let me = env::current_exe().and_then(fs::canonicalize).unwrap_or_default();
    let beside = me.with_file_name("send-app");
    let home = Path::new(&env::var_os("HOME").unwrap_or_default()).join(PROGRAM);
    let app = if beside.exists() { beside } else { home };
    let why = Command::new(&app).args(&words).env("SEND_COMMAND", &me).exec();
    eprintln!("Send could not start {}. {why}", app.display());
    exit(1);
}
