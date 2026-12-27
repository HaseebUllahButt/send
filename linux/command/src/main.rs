//! The `send` command. It loads no toolkit, so a shortcut key reaches the open app at once.
//! When the app is not open, it becomes the app.

#[path = "../../src/line.rs"]
mod line;

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, exit};
use std::{env, fs};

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
    let me = env::current_exe().and_then(fs::canonicalize).unwrap_or_default();
    let beside = me.with_file_name("send-app");
    let home = Path::new(&env::var_os("HOME").unwrap_or_default()).join(".local/lib/send/send-app");
    let app = if beside.exists() { beside } else { home };
    let why = Command::new(&app).args(&words).env("SEND_COMMAND", &me).exec();
    eprintln!("Send could not start {}. {why}", app.display());
    exit(1);
}
