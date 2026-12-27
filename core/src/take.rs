//! Takes: what was recorded, kept in pieces until you are happy with it.
//!
//! Each rewind ends one piece and starts another. A piece is a normal MP4 plus its plain
//! sound, so a crash loses nothing. `take.json` says which frames of which piece are used.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::io::{Read, Seek, SeekFrom};
use std::{fs, io};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub file: String,
    /// How many frames are used. None: a crash ended this piece.
    pub frames: Option<u64>,
    /// How many frames the file holds, when a rewind left some out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Data {
    pub state: String, // recording, parked, saved
    pub created: f64,
    pub size: (u32, u32),
    pub fps: u32,
    pub quality: String,
    pub limit_mb: f64,
    pub planned: f64,
    pub pieces: Vec<Piece>,
    pub markers: Vec<f64>,
    pub count: u32,
    pub saved: Option<PathBuf>,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A stretch of one piece: from frame `begin` up to `end` (None: to the end of the file).
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub file: PathBuf,
    pub begin: u64,
    pub end: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct TakeInfo {
    pub folder: PathBuf,
    pub seconds: f64,
    /// Seconds since 1970.
    pub created: f64,
    pub saved: Option<PathBuf>,
}

type Before = (Vec<Piece>, Vec<f64>);

#[derive(Clone, Debug)]
pub struct Take {
    pub folder: PathBuf,
    pub data: Data,
    before: Option<Before>, // what one undo brings back
}

impl Take {
    /// `name` is the folder name, such as the date and time.
    pub fn new(root: &Path, name: &str, data: Data) -> io::Result<Take> {
        let mut folder = root.join(name);
        let mut name = name.to_owned();
        while folder.exists() {
            name.push('+');
            folder = root.join(&name);
        }
        fs::create_dir_all(&folder)?;
        let take = Take { folder, data, before: None };
        take.save()?;
        Ok(take)
    }

    pub fn open(folder: &Path) -> io::Result<Take> {
        let data = serde_json::from_slice(&fs::read(folder.join("take.json"))?)?;
        Ok(Take { folder: folder.to_owned(), data, before: None })
    }

    /// All takes in this folder, oldest first. Leaves out what cannot be read.
    pub fn every(root: &Path) -> Vec<Take> {
        let mut folders: Vec<_> = fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).collect();
        folders.sort();
        folders.iter().filter_map(|f| Take::open(f).ok()).collect()
    }

    pub fn save(&self) -> io::Result<()> {
        let temp = self.folder.join("take.new");
        fs::write(&temp, serde_json::to_vec(&self.data)?)?;
        fs::rename(temp, self.folder.join("take.json"))
    }

    pub fn delete(self) {
        let _ = fs::remove_dir_all(&self.folder);
    }

    pub fn info(&self) -> TakeInfo {
        TakeInfo {
            folder: self.folder.clone(),
            seconds: self.seconds(),
            created: self.data.created,
            saved: self.data.saved.clone(),
        }
    }

    // Pieces

    /// The file for the next piece. It is listed first, so a crash cannot hide it.
    pub fn next_piece(&mut self) -> io::Result<PathBuf> {
        self.data.count += 1;
        let file = format!("{}.mp4", self.data.count);
        self.data.pieces.push(Piece { file: file.clone(), frames: None, whole: None });
        self.save()?;
        Ok(self.folder.join(file))
    }

    /// The piece ended with this many frames. An empty one is forgotten.
    pub fn end_piece(&mut self, frames: u64) -> io::Result<()> {
        if frames == 0 {
            self.data.pieces.pop();
        } else if let Some(last) = self.data.pieces.last_mut() {
            last.frames = Some(frames);
        }
        self.save()
    }

    pub fn frames(&self) -> u64 {
        self.data.pieces.iter().filter_map(|p| p.frames).sum()
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / self.data.fps as f64
    }

    /// About how big the used parts are.
    pub fn bytes(&self) -> u64 {
        self.data
            .pieces
            .iter()
            .map(|p| {
                let size = fs::metadata(self.folder.join(&p.file)).map_or(0, |m| m.len()) as f64;
                match (p.frames, p.whole.or(p.frames)) {
                    (Some(used), Some(whole)) if whole > 0 => (size * used as f64 / whole as f64) as u64,
                    _ => size as u64,
                }
            })
            .sum()
    }

    /// The file and the seconds inside it for a moment in the take.
    pub fn locate(&self, seconds: f64) -> Option<(PathBuf, f64)> {
        let mut frame = self.frame_at(seconds).min(self.frames().saturating_sub(1));
        for piece in &self.data.pieces {
            let count = piece.frames.unwrap_or(0);
            if frame < count {
                return Some((self.folder.join(&piece.file), frame as f64 / self.data.fps as f64));
            }
            frame -= count;
        }
        None
    }

    fn frame_at(&self, seconds: f64) -> u64 {
        (seconds * self.data.fps as f64).round().max(0.0) as u64
    }

    // Rewind

    /// Keep everything before this moment. Nothing is deleted, so undo can bring it back.
    /// `more`: this press goes further back than the last one, and one undo covers both.
    pub fn rewind(&mut self, seconds: f64, more: bool) -> io::Result<()> {
        if !(more && self.before.is_some()) {
            self.before = Some((self.data.pieces.clone(), self.data.markers.clone()));
        }
        let mut left = self.frame_at(seconds).min(self.frames());
        let mut kept = Vec::new();
        for piece in &self.data.pieces {
            if left == 0 {
                break;
            }
            let used = left.min(piece.frames.unwrap_or(0));
            kept.push(Piece { frames: Some(used), whole: piece.whole.or(piece.frames), ..piece.clone() });
            left -= used;
        }
        self.data.pieces = kept;
        self.data.markers.retain(|m| *m <= seconds + 0.01);
        self.save()
    }

    pub fn can_undo(&self) -> bool {
        self.before.is_some()
    }

    /// Swap with how it was before the last rewind. Doing it twice goes back again.
    pub fn undo(&mut self) -> io::Result<()> {
        if let Some((pieces, markers)) = self.before.take() {
            let pieces = std::mem::replace(&mut self.data.pieces, pieces);
            let markers = std::mem::replace(&mut self.data.markers, markers);
            self.before = Some((pieces, markers));
            self.save()?;
        }
        Ok(())
    }

    pub fn mark(&mut self, seconds: f64) -> io::Result<()> {
        self.data.markers.push((seconds * 100.0).round() / 100.0);
        self.save()
    }

    /// After a crash: cut off the part that was only half written, so that the file opens.
    pub fn mend(&self) {
        for piece in self.data.pieces.iter().filter(|p| p.frames.is_none()) {
            let _ = mend(&self.folder.join(&piece.file));
        }
    }

    // The plan for the finished file

    /// The parts to join, for the whole take or for a trimmed one.
    pub fn plan(&self, start: f64, end: Option<f64>) -> Vec<Part> {
        let (first, last) = (self.frame_at(start), end.map(|e| self.frame_at(e)));
        let (mut parts, mut at) = (Vec::new(), 0);
        for piece in &self.data.pieces {
            let file = self.folder.join(&piece.file);
            if fs::metadata(&file).map_or(0, |m| m.len()) < 1000 {
                continue;
            }
            let Some(count) = piece.frames else {
                parts.push(Part { file, begin: 0, end: None });
                continue;
            };
            let begin = first.saturating_sub(at);
            let stop = last.map_or(count, |l| l.saturating_sub(at).min(count));
            if stop > begin {
                parts.push(Part { file, begin, end: Some(stop) });
            }
            at += count;
        }
        parts
    }
}

/// An MP4 is a row of boxes, each with its length in front. Keep the ones that are complete.
fn mend(file: &Path) -> io::Result<()> {
    let mut file = fs::OpenOptions::new().read(true).write(true).open(file)?;
    let whole = file.metadata()?.len();
    let (mut at, mut good) = (0u64, 0u64);
    let mut head = [0u8; 16];
    while at + 8 <= whole {
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut head[..if at + 16 <= whole { 16 } else { 8 }])?;
        let size = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64 {
            1 => u64::from_be_bytes(head[8..].try_into().unwrap_or_default()),
            size => size,
        };
        if size < 8 || at + size > whole {
            break;
        }
        at += size;
        // A "moof" is only the list for the pictures and sound that follow it.
        if &head[4..8] != b"moof" {
            good = at;
        }
    }
    if good > 0 && good < whole {
        file.set_len(good)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> Data {
        // Exactly what an older version wrote.
        serde_json::from_str(
            r#"{"state": "recording", "created": 1.5, "size": [640, 360], "fps": 30, "quality": "good", "limit_mb": 0,
                "planned": 300, "pieces": [], "markers": [], "count": 0, "saved": null}"#,
        )
        .unwrap()
    }

    #[test]
    fn rewind_undo_and_plan() {
        let root = std::env::temp_dir().join(format!("send-take-{}", std::process::id()));
        let mut take = Take::new(&root, "a", data()).unwrap();
        for frames in [60, 45] {
            let file = take.next_piece().unwrap();
            fs::write(file, vec![0; 6000]).unwrap();
            take.end_piece(frames).unwrap();
        }
        take.mark(1.0).unwrap();
        take.mark(3.0).unwrap();
        assert_eq!((take.seconds(), take.bytes()), (3.5, 12000));
        assert_eq!(take.locate(2.5).unwrap(), (take.folder.join("2.mp4"), 0.5));

        take.rewind(2.5, false).unwrap();
        take.rewind(1.5, true).unwrap();
        assert_eq!((take.frames(), take.data.pieces.len(), take.data.markers.len(), take.bytes()), (45, 1, 1, 4500));
        take.undo().unwrap(); // one undo covers both presses
        assert_eq!((take.frames(), take.data.markers.len()), (105, 2));
        take.undo().unwrap();
        assert_eq!(take.frames(), 45);
        take.undo().unwrap();

        let plan = take.plan(1.0, Some(2.5));
        assert_eq!((plan[0].begin, plan[0].end, plan[1].begin, plan[1].end), (30, Some(60), 0, Some(15)));
        assert_eq!(take.plan(2.5, None).len(), 1);
        assert_eq!(Take::new(&root, "a", data()).unwrap().folder, root.join("a+"));
        assert_eq!(Take::every(&root).len(), 2);
        assert_eq!(Take::open(&take.folder).unwrap().data.pieces, take.data.pieces);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_half_written_end_is_cut_off() {
        let file = std::env::temp_dir().join(format!("send-mend-{}", std::process::id()));
        let part = |kind: &[u8], long: usize| [&(long as u32 + 8).to_be_bytes(), kind, &vec![0; long]].concat();
        let good = [part(b"ftyp", 20), part(b"moov", 50), part(b"moof", 30), part(b"mdat", 99)].concat();
        for rest in [part(b"moof", 30)[..20].to_vec(), part(b"moof", 30), [part(b"moof", 30), part(b"mdat", 40)[..9].to_vec()].concat(), vec![]] {
            fs::write(&file, [good.clone(), rest].concat()).unwrap();
            mend(&file).unwrap();
            assert_eq!(fs::read(&file).unwrap(), good);
        }
        fs::remove_file(file).unwrap();
    }
}
