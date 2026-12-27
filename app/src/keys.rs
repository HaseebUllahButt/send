//! The shortcut keys, and the small niri file that holds them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// command, key, words, keys to use when the settings already use the first one
pub const KEYS: [(&str, &str, &str, &[&str]); 6] = [
    ("go", "S", "Open Send, record, stop", &["V", "O"]),
    ("rewind", "Z", "Rewind", &["B", "W"]),
    ("retry", "R", "Retry", &["T", "N"]),
    ("toggle", "Space", "Pause and continue", &["P", "C"]),
    ("mark", "X", "Mark this point", &["K", "M"]),
    ("mute", "A", "Mute", &["U", "Q"]),
];
const INCLUDE: &str = "include \"./cfg/send.kdl\" // Send: side bar and shortcuts";

pub fn on_niri() -> bool {
    env::var_os("NIRI_SOCKET").is_some() && env::var_os("WAYLAND_DISPLAY").is_some()
}

/// On a Mac and on X11 the app takes the keys itself. This is what is held down with them.
pub fn direct() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        return Some("Ctrl+Alt");
    }
    env::var_os("WAYLAND_DISPLAY").is_none().then_some("Super+Alt")
}

fn folder() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    base.unwrap_or_else(|| Path::new(&env::var_os("HOME").unwrap_or_default()).join(".config")).join("niri")
}

fn settings_files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            settings_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "kdl") {
            found.push(path);
        }
    }
}

/// The keys that other niri files already use together with Super+Alt.
fn used(folder: &Path) -> HashSet<String> {
    let mut files = Vec::new();
    settings_files(folder, &mut files);
    let mut used = HashSet::new();
    for file in files.iter().filter(|f| f.file_name().is_none_or(|n| n != "send.kdl")) {
        for line in fs::read_to_string(file).unwrap_or_default().lines().filter(|l| l.contains('{')) {
            let keys = line.split_whitespace().next().unwrap_or("").trim_matches('"').to_lowercase();
            let mut held: Vec<_> = keys.split('+').map(|k| if k == "super" || k == "win" { "mod" } else { k }).collect();
            let key = held.pop().unwrap_or("").to_owned();
            held.sort();
            if held == ["alt", "mod"] {
                used.insert(key);
            }
        }
    }
    used
}

fn choose(folder: &Path) -> Vec<(&'static str, &'static str, &'static str)> {
    let used = used(folder);
    let free = |key: &&&str| !used.contains(&key.to_lowercase());
    KEYS.iter()
        .filter_map(|(name, key, words, spare)| {
            std::iter::once(key).chain(spare.iter()).find(free).map(|key| (*name, *key, *words))
        })
        .collect()
}

fn text(folder: &Path, command: &str) -> String {
    let mut lines = vec![
        "// Made by Send. It keeps the controls out of your videos and adds the shortcut keys.".to_owned(),
        "// To remove it: send niri remove".into(), String::new(),
        "layer-rule {".into(), "    match namespace=\"^send-private$\"".into(),
        "    block-out-from \"screencast\"".into(), "}".into(), String::new(), "binds {".into(),
    ];
    let used = used(folder);
    for (name, key, words) in choose(folder) {
        let mut bind = |key: &str, title: String| lines.push(format!(
            "    Mod+Alt+{key} repeat=false hotkey-overlay-title={title} {{ spawn \"{command}\" \"{name}\"; }}"));
        bind(key, format!("\"Send: {words}\""));
        // P is easy to remember for pause, so it works too.
        if name == "toggle" && key != "P" && !used.contains("p") {
            bind("P", "null".into());
        }
    }
    lines.extend(["}".into(), String::new()]);
    lines.join("\n")
}

fn included(config: &str) -> bool {
    config.lines().any(|l| l.trim_start().starts_with("include") && l.contains("cfg/send.kdl"))
}

pub fn installed() -> bool {
    on_niri() && fs::read_to_string(folder().join("config.kdl")).is_ok_and(|t| included(&t))
}

/// "Super+Alt+Z" when that key works here, else nothing.
pub fn shortcut(name: &str) -> Option<String> {
    if let Some(held) = direct() {
        let held = if cfg!(target_os = "macos") { "Control+Option" } else { held };
        return KEYS.iter().find(|k| k.0 == name).map(|k| format!("{held}+{}", k.1));
    }
    if !installed() {
        return None;
    }
    let text = fs::read_to_string(folder().join("cfg/send.kdl")).ok()?;
    let ending = format!("\"{name}\"; }}");
    let line = text.lines().find(|l| l.trim_end().ends_with(&ending))?;
    Some(line.split_whitespace().next()?.replace("Mod", "Super"))
}

fn check(config: &Path) -> Result<(), String> {
    let done = Command::new("niri").args(["validate", "-c"]).arg(config).output().map_err(|e| e.to_string())?;
    if done.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&done.stderr).into_owned()) }
}

/// Puts everything back when niri does not accept the result.
pub fn add() -> Result<String, String> {
    let (folder, words) = (folder(), |e: std::io::Error| e.to_string());
    let (config, extra) = (folder.join("config.kdl"), folder.join("cfg/send.kdl"));
    let before = fs::read_to_string(&config)
        .map_err(|_| format!("There is no niri settings file at {}.", config.display()))?;
    check(&config).map_err(|_| "Your niri settings already have an error, so nothing was changed. Run: niri validate")?;
    let had = fs::read_to_string(&extra).ok();
    fs::create_dir_all(folder.join("cfg")).map_err(words)?;
    let command = env::var_os("SEND_COMMAND").map(PathBuf::from).map_or_else(env::current_exe, Ok).map_err(words)?;
    fs::write(&extra, text(&folder, &command.display().to_string())).map_err(words)?;
    let mut said = "The side bar stays out of your videos, and the shortcut keys work now.".to_owned();
    if !included(&before) {
        let backup = config.with_file_name(format!("config.kdl.bak.{}-send", crate::stamp()));
        fs::copy(&config, &backup).map_err(words)?;
        fs::write(&config, format!("{}\n{INCLUDE}\n", before.trim_end_matches('\n'))).map_err(words)?;
        said += &format!(" Backup: {}", backup.display());
    }
    if let Err(why) = check(&config) {
        let _ = fs::write(&config, before);
        let _ = match had {
            Some(text) => fs::write(&extra, text),
            None => fs::remove_file(&extra),
        };
        return Err(format!("niri did not accept the change, so everything was put back. {}", why.trim()));
    }
    Ok(said)
}

pub fn remove() -> Result<String, String> {
    let config = folder().join("config.kdl");
    if let Ok(text) = fs::read_to_string(&config) && included(&text) {
        let kept: String = text.split_inclusive('\n').filter(|l| !included(l)).collect();
        fs::write(&config, kept).map_err(|e| e.to_string())?;
    }
    let _ = fs::remove_file(folder().join("cfg/send.kdl"));
    Ok("The Send part of your niri settings is removed.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_aside_for_a_key_in_use() {
        let folder = env::temp_dir().join(format!("send-keys-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("config.kdl"), "binds {\n  \"Mod+Alt+Space\" hotkey-overlay-title=\"Menu\" { spawn \"menu\"; }\n  \
                  Alt+Super+Z { quit; }\n  Mod+Shift+S { screenshot; }\n}\n").unwrap();
        let chosen = choose(&folder);
        let first = text(&folder, "send");
        fs::write(folder.join("config.kdl"), "").unwrap();
        let free = text(&folder, "send");
        fs::remove_dir_all(&folder).unwrap();
        let key = |name| chosen.iter().find(|c| c.0 == name).unwrap().1;
        assert_eq!((key("go"), key("toggle"), key("rewind")), ("S", "P", "B"));
        assert_eq!(chosen.iter().map(|c| c.1).collect::<HashSet<_>>().len(), 6);
        assert_eq!((first.matches("\"toggle\"").count(), free.matches("\"toggle\"").count()), (1, 2), "Space and P both pause");
    }
}
