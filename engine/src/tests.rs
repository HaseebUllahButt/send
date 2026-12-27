//! Records made-up pictures and sound. No screen, camera or microphone is used.

use crate::pipe::{init, now};
use crate::recorder::{Latest, Plan, Recorder};
use crate::render::render;
use crate::{Event, Saved, Settings, Studio, Target, encoder, recover, still};
use send_core::Take;
use send_core::sound::RATE;
use serde_json::Value;
use std::f64::consts::TAU;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};
use std::time::Duration;
use std::{env, fs};

const SIZE: (u32, u32) = (640, 360);

fn wait(seconds: f64) {
    sleep(Duration::from_secs_f64(seconds));
}

/// A folder that is removed at the end.
struct Room(PathBuf);

impl Room {
    fn new(name: &str) -> Room {
        let path = env::temp_dir().join(format!("send-test-{}-{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Room(path)
    }
    fn video(&self) -> PathBuf {
        self.0.join("out.mp4")
    }
    fn take(&self) -> Take {
        let data = format!(
            r#"{{"state": "recording", "created": 1, "size": [{}, {}], "fps": 30, "quality": "good", "limit_mb": 0,
                "planned": 300, "pieces": [], "markers": [], "count": 0, "saved": null}}"#,
            SIZE.0, SIZE.1
        );
        Take::new(&self.0.join(".takes"), "take", serde_json::from_str(&data).unwrap()).unwrap()
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A white flash and a beep together, each half second, on the shared clock.
/// `steady`: a tone with no breaks, to hear clicks.
struct Clapper {
    latest: Latest,
    done: Arc<AtomicBool>,
}

impl Clapper {
    fn new() -> Clapper {
        init().unwrap();
        let picture = |level: u8| {
            let count = (SIZE.0 * SIZE.1) as usize;
            let mut data = vec![level; count];
            data.resize(count * 3 / 2, 128);
            gst::Buffer::from_slice(data)
        };
        let (dark, light) = (picture(90), picture(235));
        let latest: Latest = Arc::new(Mutex::new(Some(dark.clone())));
        let done = Arc::new(AtomicBool::new(false));
        let (to, end) = (latest.clone(), done.clone());
        thread::spawn(move || {
            while !end.load(SeqCst) {
                *to.lock().unwrap() = Some(if now() % 0.5 < 0.1 { light.clone() } else { dark.clone() });
                wait(0.001);
            }
        });
        Clapper { latest, done }
    }

    fn sound(&self, recorder: &Recorder, steady: bool) {
        let (inner, end) = (recorder.inner.clone(), self.done.clone());
        thread::spawn(move || {
            let step = RATE / 100;
            let mut at = (now() * 100.0).ceil() / 100.0;
            while !end.load(SeqCst) {
                while now() < at + 0.01 {
                    wait(0.002);
                }
                let mut data = Vec::new();
                for n in 0..step {
                    let t = at + n as f64 / RATE as f64;
                    let value = if steady {
                        12000.0 * (TAU * 200.0 * t).sin()
                    } else if t % 0.5 < 0.1 {
                        12000.0 * (TAU * 1000.0 * n as f64 / RATE as f64).sin()
                    } else {
                        0.0
                    };
                    let value = (value as i16).to_le_bytes();
                    data.extend([value, value].concat());
                }
                inner.add_sound(at, &data);
                at += 0.01;
            }
        });
    }
}

impl Drop for Clapper {
    fn drop(&mut self) {
        self.done.store(true, SeqCst);
    }
}

fn recorder(take: &mut Take, clap: &Clapper, hardware: bool, steady: bool) -> Recorder {
    let plan = Plan {
        path: take.next_piece().unwrap(),
        size: SIZE,
        fps: 30,
        quality: "good".into(),
        limit_mb: 0.0,
        planned: 300.0,
        delay: 0.0,
        before: (0.0, 0),
        encoder: encoder::choose(hardware).unwrap(),
    };
    let recorder = Recorder::new(plan, clap.latest.clone(), None, |_| {}).unwrap();
    clap.sound(&recorder, steady);
    recorder
}

/// Record one piece. `script`: seconds to record, seconds to pause, seconds to record, and so on.
fn piece(take: &mut Take, script: &[f64], hardware: bool, steady: bool) -> f64 {
    let clap = Clapper::new();
    let mut recorder = recorder(take, &clap, hardware, steady);
    for (n, long) in script.iter().enumerate() {
        if n % 2 == 0 { recorder.begin() } else { recorder.pause(now()) }
        wait(*long);
    }
    recorder.pause(now());
    let length = recorder.inner.timeline.lock().unwrap().length(0.0);
    let (frames, trouble) = recorder.stop();
    assert_eq!(trouble, None);
    take.end_piece(frames).unwrap();
    length
}

fn run(program: &str, words: &[&str]) -> Vec<u8> {
    let out = Command::new(program).args(words).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

struct Facts {
    video: Value,
    audio: Value,
}

fn number(value: &Value) -> f64 {
    value.as_str().and_then(|v| v.parse().ok()).or(value.as_f64()).unwrap()
}

fn probe(path: &Path) -> Facts {
    let path = path.to_str().unwrap();
    let out = run("ffprobe", &["-v", "error", "-show_streams", "-of", "json", path]);
    let all: Value = serde_json::from_slice(&out).unwrap();
    let kind = |kind: &str| all["streams"].as_array().unwrap().iter().find(|s| s["codec_type"] == kind).unwrap().clone();
    Facts { video: kind("video"), audio: kind("audio") }
}

/// The brightness of each frame.
fn light(path: &Path) -> Vec<u8> {
    let filter = "scale=1:1";
    run("ffmpeg", &["-v", "error", "-i", path.to_str().unwrap(), "-vf", filter, "-pix_fmt", "gray", "-f", "rawvideo", "-"])
}

fn heard(path: &Path, rate: &str) -> Vec<i32> {
    let raw = run("ffmpeg", &["-v", "error", "-i", path.to_str().unwrap(), "-ac", "1", "-ar", rate, "-f", "s16le", "-"]);
    raw.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32).collect()
}

fn near(a: f64, b: f64, most: f64) {
    assert!((a - b).abs() <= most, "{a} is not near {b}");
}

/// Each flash has its beep within 50 ms.
fn in_step(path: &Path) {
    let light = light(path);
    let flashes: Vec<f64> = (1..light.len()).filter(|i| light[*i] > 128 && light[i - 1] <= 128).map(|i| i as f64 / 30.0).collect();
    let loud: Vec<bool> = heard(path, "8000").chunks(40).map(|c| c.iter().any(|v| v.abs() > 3000)).collect(); // 5 ms steps
    let beeps: Vec<f64> =
        (8..loud.len()).filter(|i| loud[*i] && !loud[i - 8..*i].contains(&true)).map(|i| i as f64 * 0.005).collect();
    assert!(flashes.len() >= 4, "{flashes:?}");
    // A flash that is cut by a join has no start of its own, so leave the first and last out.
    for flash in &flashes[1..flashes.len() - 1] {
        let off = beeps.iter().map(|b| (b - flash).abs()).fold(f64::MAX, f64::min);
        assert!(off < 0.05, "the beep at {flash} is {off} s away. {beeps:?}");
    }
}

#[test]
fn pause_leaves_no_gap() {
    let room = Room::new("pause");
    let mut take = room.take();
    let length = piece(&mut take, &[1.6, 1.27, 1.6], true, false);
    render(&take, &room.video(), 0.0, None, true).unwrap();
    let Facts { video, audio } = probe(&room.video());
    assert_eq!((video["codec_name"].as_str(), audio["codec_name"].as_str()), (Some("h264"), Some("aac")));
    assert_eq!((number(&video["width"]), number(&video["height"])), (640.0, 360.0));
    near(length, 3.2, 0.1);
    near(number(&video["duration"]), length, 0.05);
    near(number(&audio["duration"]), length, 0.1);
    in_step(&room.video());
    let still = still(&room.video(), 1.0, 90).unwrap();
    assert_eq!((still.width, still.height, still.data.len()), (160, 90, 160 * 90 * 4));
}

#[test]
fn software_encoder() {
    let room = Room::new("software");
    let mut take = room.take();
    piece(&mut take, &[3.0], false, false);
    render(&take, &room.video(), 0.0, None, false).unwrap();
    near(number(&probe(&room.video()).video["duration"]), 3.0, 0.1);
    in_step(&room.video());
}

#[test]
fn a_skipped_frame_moves_nothing() {
    let room = Room::new("skip");
    let mut take = room.take();
    let clap = Clapper::new();
    let mut recorder = recorder(&mut take, &clap, true, false);
    recorder.begin();
    wait(1.15);
    recorder.inner.frames.fetch_add(6, SeqCst);
    wait(1.6);
    take.end_piece(recorder.stop().0).unwrap();
    piece(&mut take, &[1.0], true, false);
    render(&take, &room.video(), 0.0, None, true).unwrap();
    let Facts { video, audio } = probe(&room.video());
    assert_eq!(number(&video["nb_frames"]) as u64, take.frames() - 6);
    near(number(&audio["duration"]), take.seconds(), 0.06);
    in_step(&room.video());
}

#[test]
fn rewind_joins_cleanly() {
    let room = Room::new("rewind");
    let mut take = room.take();
    piece(&mut take, &[2.4], true, false);
    take.rewind(1.73, false).unwrap();
    piece(&mut take, &[1.5], true, false);
    take.rewind(take.seconds() - 0.6, false).unwrap();
    piece(&mut take, &[1.8], true, false);
    near(take.seconds(), 1.73 + 0.9 + 1.8, 0.15);
    render(&take, &room.video(), 0.0, None, true).unwrap();
    let Facts { video, audio } = probe(&room.video());
    assert_eq!(number(&video["nb_frames"]) as u64, take.frames());
    near(number(&audio["duration"]), take.seconds(), 0.06);
    assert!(light(&room.video()).iter().all(|v| *v > 70), "a dark frame");
    in_step(&room.video());
}

#[test]
fn trim() {
    let room = Room::new("trim");
    let mut take = room.take();
    piece(&mut take, &[3.6], true, false);
    render(&take, &room.video(), 0.71, Some(3.2), true).unwrap();
    near(number(&probe(&room.video()).video["duration"]), 2.49, 0.04);
    assert!(light(&room.video()).iter().all(|v| *v > 70), "a dark frame");
    in_step(&room.video());
}

#[test]
fn joins_and_pauses_have_no_click() {
    let room = Room::new("click");
    let mut take = room.take();
    for _ in 0..3 {
        piece(&mut take, &[0.5, 0.1013, 0.5], true, true);
        take.rewind(take.seconds() - 0.137, false).unwrap();
    }
    render(&take, &room.video(), 0.0, None, true).unwrap();
    let natural = 12000.0 * TAU * 200.0 / RATE as f64;
    let sound = heard(&room.video(), "48000");
    let step = sound[4000..sound.len() - 4000].windows(2).map(|w| (w[1] - w[0]).abs()).max().unwrap();
    assert!((step as f64) < natural * 1.7, "the biggest step is {step}, {natural:.0} is normal");
}

#[test]
fn a_crash_keeps_the_video() {
    let room = Room::new("crash");
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "tests::crash_child", "--ignored"])
        .env("SEND_CRASH", &room.0)
        .spawn()
        .unwrap();
    wait(5.5);
    child.kill().unwrap();
    child.wait().unwrap();
    let settings = Settings { folder: room.0.to_string_lossy().into(), ..Default::default() };
    let saved = recover(&settings);
    assert_eq!(saved.len(), 1);
    assert!(number(&probe(&saved[0]).video["duration"]) > 2.0);
    in_step(&saved[0]);
}

#[test]
#[ignore = "only started by the crash test"]
fn crash_child() {
    let Some(folder) = env::var_os("SEND_CRASH") else { return };
    let room = Room(folder.into());
    let mut take = room.take();
    let clap = Clapper::new();
    recorder(&mut take, &clap, true, false).begin();
    wait(20.0);
}

#[test]
#[ignore = "needs a camera, real or virtual"]
fn finds_a_camera() {
    init().unwrap();
    let (tell, news) = channel();
    let (picture, lost) = (tell.clone(), tell);
    let camera = crate::camera::Camera::open("auto".into(), None, move |f| drop(picture.send(Ok(f.width))), move |why| drop(lost.send(Err(why))));
    assert_eq!(news.recv_timeout(Duration::from_secs(10)), Ok(Ok(crate::camera::SIDE)), "cameras: {:?}", crate::cameras());
    camera.close();
}

#[test]
#[ignore = "records the screen of this computer for two seconds"]
fn records_this_screen() {
    let room = Room::new("screen");
    let settings = Settings { folder: room.0.to_string_lossy().into(), microphone: "none".into(), ..Default::default() };
    let (tell, events) = channel();
    let studio = Studio::new(move |event| drop(tell.send(event)));
    studio.arm(settings, Target::Monitor(String::new()));
    next(&events, "Armed");
    studio.go();
    next(&events, "Recording");
    wait(2.0);
    studio.finish();
    let saved = next(&events, "Saved").unwrap();
    println!("{:?}", probe(&saved.path).video);
    near(saved.seconds, 2.0, 0.4);
}

/// Waits for an event. Fails on a problem, or after ten seconds.
fn next(events: &Receiver<Event>, wanted: &str) -> Option<Saved> {
    loop {
        let event = events.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("no {wanted} came"));
        let name = match event {
            Event::Armed => "Armed",
            Event::Recording => "Recording",
            Event::Held => "Held",
            Event::Discarded => "Discarded",
            Event::Saved(saved) => return (wanted == "Saved").then_some(saved),
            Event::Failed(text) | Event::Notice(text) => panic!("{text}"),
            _ => continue,
        };
        if name == wanted {
            return None;
        }
    }
}

/// The whole studio, from the first press to the finished file, with made-up devices.
#[test]
fn studio() {
    unsafe { env::set_var("SEND_FAKE", "screen,camera,mic") };
    let room = Room::new("studio");
    let settings = Settings {
        folder: room.0.to_string_lossy().into(),
        resolution: "720".into(),
        rewind_seconds: 1.0,
        ..Default::default()
    };
    let (tell, events) = channel();
    let tell = Mutex::new(tell);
    let faces = Arc::new(Mutex::new(0));
    let seen = faces.clone();
    let studio = Studio::new(move |event| match event {
        Event::Camera(frame) => {
            assert_eq!(frame.width, frame.height);
            *seen.lock().unwrap() += 1;
        }
        event => drop(tell.lock().unwrap().send(event)),
    });
    studio.camera(Some("/dev/fake".into()));
    studio.microphone(Some("default".into()), true);
    studio.arm(settings.clone(), Target::Monitor(String::new()));
    next(&events, "Armed");
    assert_eq!((studio.size(), studio.seconds()), (Some((1280, 720)), 0.0));
    studio.go();
    next(&events, "Recording");
    wait(1.5);
    studio.mark();
    studio.hold();
    next(&events, "Held");
    near(studio.seconds(), 1.5, 0.15);
    studio.go();
    next(&events, "Recording");
    wait(0.6);
    // Two presses go two steps back, and one undo covers both.
    let before = studio.seconds();
    studio.rewind(0.5);
    studio.rewind(0.5);
    next(&events, "Held");
    next(&events, "Held");
    near(studio.seconds(), before - 1.0, 0.1);
    assert_eq!((studio.markers().len(), studio.can_undo()), (0, true));
    studio.undo();
    next(&events, "Held");
    near(studio.seconds(), before, 0.1);
    assert_eq!(studio.markers().len(), 1);
    studio.undo();
    next(&events, "Held");
    studio.go();
    next(&events, "Recording");
    wait(0.5);
    // Retry keeps the first take.
    studio.retry();
    next(&events, "Held");
    assert_eq!(studio.seconds(), 0.0);
    studio.go();
    next(&events, "Recording");
    wait(1.0);
    let length = studio.seconds();
    studio.finish();
    let saved = next(&events, "Saved").unwrap();
    near(saved.seconds, length, 0.15);
    let Facts { video, .. } = probe(&saved.path);
    near(number(&video["duration"]), length, 0.15);
    assert_eq!((number(&video["width"]), saved.bytes), (1280.0, fs::metadata(&saved.path).unwrap().len()));
    studio.trim(saved.take.clone(), 0.2, 0.7);
    let cut = next(&events, "Saved").unwrap();
    near(number(&probe(&cut.path).video["duration"]), 0.5, 0.05);
    crate::release(&saved.take);
    let kept = crate::earlier_takes(&settings.takes_folder());
    assert_eq!((kept.len(), saved.take.exists()), (1, false));
    near(kept[0].seconds, before - 1.0 + 0.5, 0.2);
    studio.save_take(kept[0].folder.clone());
    near(next(&events, "Saved").unwrap().seconds, kept[0].seconds, 0.01);
    // A part of the screen.
    let area = Target::Area { monitor: String::new(), area: [0.25, 0.0, 0.75, 0.5] };
    studio.arm(settings.clone(), area);
    next(&events, "Armed");
    assert_eq!(studio.size(), Some((960, 540)));
    studio.discard();
    next(&events, "Discarded");
    assert_eq!((studio.size(), crate::earlier_takes(&settings.takes_folder()).len()), (None, 0));
    // A window: the face is drawn into the video.
    studio.arm(Settings { record: "window".into(), ..settings }, Target::Window("1".into()));
    studio.face(Some(crate::DrawnFace { x: 40, y: 500, size: 180, radius: 90.0, mirror: true }));
    studio.go();
    next(&events, "Recording");
    wait(0.7);
    studio.finish();
    let saved = next(&events, "Saved").unwrap();
    let shot = still(&saved.path, 0.5, 720).unwrap();
    let at = |x: usize, y: usize| shot.data[y * shot.stride + x * 4..][..3].iter().map(|v| *v as u32).sum::<u32>();
    assert!(at(130, 540) > 200 && at(43, 503) < 60, "{} {}", at(130, 540), at(43, 503));
    assert!(*faces.lock().unwrap() > 30);
}
