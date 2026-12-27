//! The choices that are remembered. The file is ~/.config/send/settings.json.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::{env, fs, io};

/// Where the face is. `corner` wins when it is set; else `x` and `y` are parts (0 to 1) of the free room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Face {
    pub corner: Option<String>, // top-left, top-right, bottom-left, bottom-right
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub shape: String, // circle, rounded, square
    pub mirror: bool,
    pub visible: bool,
}

impl Default for Face {
    fn default() -> Self {
        Face {
            corner: Some("bottom-right".into()),
            x: 1.0,
            y: 1.0,
            size: 220.0,
            shape: "circle".into(),
            mirror: true,
            visible: true,
        }
    }
}

/// Space between the face and the edge of the screen, and how near a corner pulls it in.
pub const MARGIN: f64 = 28.0;
const SNAP: f64 = 60.0;
pub const SIZES: (f64, f64) = (100.0, 560.0);

impl Face {
    fn corner_place(&self, free: (f64, f64), scale: f64) -> Option<(f64, f64)> {
        let name = self.corner.as_deref()?;
        let margin = MARGIN * scale;
        let at = |far: bool, free: f64| if far { (free - margin).max(0.0) } else { margin };
        Some((at(name.ends_with("right"), free.0), at(name.starts_with("bottom"), free.1)))
    }

    fn free(&self, width: f64, height: f64, scale: f64, room: [f64; 4]) -> (f64, f64) {
        let size = self.size * scale;
        (((room[2] - room[0]) * width - size).max(1.0), ((room[3] - room[1]) * height - size).max(1.0))
    }

    /// Top left of the face in a screen of this size. `room` is the part it may use, 0 to 1.
    pub fn place(&self, width: f64, height: f64, scale: f64, room: [f64; 4]) -> (f64, f64) {
        let free = self.free(width, height, scale, room);
        let (x, y) = self.corner_place(free, scale).unwrap_or((self.x * free.0, self.y * free.1));
        (room[0] * width + x, room[1] * height + y)
    }

    /// Put the top left here. With `snap`, a place near a corner goes into the corner.
    pub fn move_to(&mut self, x: f64, y: f64, width: f64, height: f64, room: [f64; 4], snap: bool) {
        let free = self.free(width, height, 1.0, room);
        let x = (x - room[0] * width).clamp(0.0, free.0);
        let y = (y - room[1] * height).clamp(0.0, free.1);
        self.x = x / free.0;
        self.y = y / free.1;
        self.corner = None;
        if snap {
            for name in ["top-left", "top-right", "bottom-left", "bottom-right"] {
                let there = Face { corner: Some(name.into()), ..self.clone() };
                let (cx, cy) = there.corner_place(free, 1.0).unwrap_or_default();
                if (x - cx).abs() < SNAP && (y - cy).abs() < SNAP {
                    self.corner = there.corner;
                }
            }
        }
    }

    pub fn resize(&mut self, size: f64) {
        self.size = size.clamp(SIZES.0, SIZES.1).round();
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bar {
    pub side: String, // left, right
    pub height: f64,
}

impl Default for Bar {
    fn default() -> Self {
        Bar { side: "right".into(), height: 0.5 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub record: String, // screen, area, window
    pub monitor: String, // empty means the first one
    pub area: Option<[f64; 4]>, // left, top, right, bottom as parts of the screen
    pub camera: String, // auto, none, or an id
    pub microphone: String, // default, none, or an id
    pub system_sound: bool,
    pub muted: bool,
    pub face: Face,
    pub bar: Bar,
    pub rewind_seconds: f64,
    pub welcomed: bool,
    pub fps: u32,
    pub quality: String, // small, good, best
    pub resolution: String, // full, 1080, 720
    pub countdown: u32,
    pub limit_mb: f64, // 0 means no limit
    pub planned_minutes: f64, // 0 means no plan
    pub voice_delay_ms: f64,
    pub folder: String, // empty means Videos/Send
    pub notes: String,
    pub hardware: bool,
    /// What the desktop gave us, so it does not ask again which screen to share.
    pub restore: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            record: "screen".into(),
            monitor: String::new(),
            area: None,
            camera: "auto".into(),
            microphone: "default".into(),
            system_sound: false,
            muted: false,
            face: Face::default(),
            bar: Bar::default(),
            rewind_seconds: 5.0,
            welcomed: false,
            fps: 30,
            quality: "good".into(),
            resolution: "full".into(),
            countdown: 3,
            limit_mb: 100.0,
            planned_minutes: 5.0,
            voice_delay_ms: 80.0,
            folder: String::new(),
            notes: String::new(),
            hardware: true,
            restore: Map::new(),
        }
    }
}

fn home() -> PathBuf {
    PathBuf::from(env::var_os("HOME").unwrap_or_default())
}

impl Settings {
    pub fn file() -> PathBuf {
        let base = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
        base.unwrap_or_else(|| home().join(".config")).join("send/settings.json")
    }

    pub fn load() -> Settings {
        Self::load_from(&Self::file())
    }

    /// Takes each value that makes sense and leaves the rest at its default.
    pub fn load_from(file: &Path) -> Settings {
        let Ok(Value::Object(saved)) = fs::read(file).map_err(drop).and_then(|t| serde_json::from_slice(&t).map_err(drop))
        else {
            return Settings::default();
        };
        let mut whole = serde_json::to_value(Settings::default()).unwrap_or_default();
        for (key, value) in saved {
            let Some(old) = whole.get(&key).cloned() else { continue };
            whole[&key] = match (&old, value) {
                (Value::Object(old), Value::Object(new)) if key != "restore" => {
                    let mut both = old.clone();
                    both.extend(new);
                    Value::Object(both)
                }
                (_, value) => value,
            };
            if serde_json::from_value::<Settings>(whole.clone()).is_err() {
                whole[&key] = old;
            }
        }
        serde_json::from_value(whole).unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&Self::file())
    }

    pub fn save_to(&self, file: &Path) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        let temp = file.with_extension("new");
        fs::write(&temp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temp, file)
    }

    /// Where finished videos go.
    pub fn save_folder(&self) -> PathBuf {
        if self.folder.is_empty() { videos().join("Send") } else { PathBuf::from(&self.folder) }
    }

    /// Where takes are kept until they are saved.
    pub fn takes_folder(&self) -> PathBuf {
        self.save_folder().join(".takes")
    }

    /// The most lines the video may have. 0 means the real size.
    pub fn tallest(&self) -> u32 {
        self.resolution.parse().unwrap_or(0)
    }

    pub fn planned_seconds(&self) -> f64 {
        self.planned_minutes * 60.0
    }
}

#[cfg(target_os = "macos")]
fn videos() -> PathBuf {
    home().join("Movies")
}

#[cfg(not(target_os = "macos"))]
fn videos() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let list = base.unwrap_or_else(|| home().join(".config")).join("user-dirs.dirs");
    let text = fs::read_to_string(list).unwrap_or_default();
    let named = text.lines().find_map(|l| l.trim().strip_prefix("XDG_VIDEOS_DIR=")).map(|v| v.trim_matches('"').to_owned());
    match named {
        Some(path) if path.starts_with("$HOME/") && path.len() > 6 => home().join(&path[6..]),
        Some(path) if path.starts_with('/') => PathBuf::from(path),
        _ => home().join("Videos"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_face_snaps_to_a_corner() {
        let all = [0.0, 0.0, 1.0, 1.0];
        let mut face = Face::default();
        assert_eq!(face.place(1600.0, 900.0, 1.0, all), (1352.0, 652.0));
        face.move_to(400.0, 300.0, 1600.0, 900.0, all, true);
        let (x, y) = face.place(1600.0, 900.0, 1.0, all);
        assert!(face.corner.is_none() && (x - 400.0).abs() < 1e-6 && (y - 300.0).abs() < 1e-6);
        face.move_to(50.0, 60.0, 1600.0, 900.0, all, true);
        assert_eq!(face.corner.as_deref(), Some("top-left"));
        // In an area, the face stays inside it.
        assert_eq!(face.place(1600.0, 900.0, 1.0, [0.5, 0.0, 1.0, 1.0]), (828.0, 28.0));
    }

    #[test]
    fn keeps_good_values_and_drops_bad_ones() {
        let file = env::temp_dir().join(format!("send-settings-{}.json", std::process::id()));
        fs::write(&file, r#"{"fps": "many", "quality": "best", "old": 1, "face": {"size": 300}, "area": [0, 0, 0.5, 1]}"#).unwrap();
        let mut read = Settings::load_from(&file);
        assert_eq!((read.fps, read.quality.as_str(), read.face.size, read.face.mirror), (30, "best", 300.0, true));
        assert_eq!(read.area, Some([0.0, 0.0, 0.5, 1.0]));
        read.resolution = "720".into();
        read.save_to(&file).unwrap();
        assert_eq!(Settings::load_from(&file), read);
        assert_eq!(read.tallest(), 720);
        fs::remove_file(file).unwrap();
        assert_eq!(Settings::load_from(Path::new("/none")), Settings::default());
    }
}
