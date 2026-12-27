//! Times the engine, in milliseconds. Records the first screen twice for 3 seconds, into the folder SEND_OUT.
//! Set SEND_FAKE=camera,mic to leave the real camera and microphone off.

use send_engine::{Event, Settings, Studio, Target};
use std::sync::Mutex;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn main() {
    let start = Instant::now();
    let took = |from: Instant, what: &str| println!("{what}: {:.1} ms", from.elapsed().as_secs_f64() * 1000.0);
    let (tell, events) = channel();
    let tell = Mutex::new(tell);
    let studio = Studio::new(move |event| drop(tell.lock().unwrap().send(event)));
    took(start, "Studio::new");
    studio.warm();
    let wait = |name: &str| loop {
        match (events.recv_timeout(Duration::from_secs(20)).expect("an event"), name) {
            (Event::Camera(_), "camera") | (Event::Armed, "armed") | (Event::Recording, "recording") => return None,
            (Event::Held, "held") => return None,
            (Event::Saved(saved), "saved") => return Some(saved),
            (Event::Failed(text) | Event::Notice(text), _) => panic!("{text}"),
            _ => {}
        }
    };
    let at = Instant::now();
    println!("cameras: {}", send_engine::cameras().len());
    took(at, "list cameras");
    let at = Instant::now();
    println!("microphones: {}", send_engine::microphones().len());
    took(at, "list microphones, with the start of GStreamer");
    studio.camera(Some("/dev/fake".into()));
    studio.microphone(Some("default".into()), false);
    let at = Instant::now();
    wait("camera");
    took(at, "first camera picture");
    let folder = std::env::var("SEND_OUT").expect("SEND_OUT");
    let settings = Settings { folder, ..Default::default() };
    for turn in 1..=2 {
        let at = Instant::now();
        studio.arm(settings.clone(), Target::Monitor(String::new()));
        wait("armed");
        took(at, &format!("arm to Armed, turn {turn}"));
        let at = Instant::now();
        studio.go();
        wait("recording");
        while studio.seconds() <= 0.0 {}
        took(at, "go to Recording");
        std::thread::sleep(Duration::from_millis(1000));
        let at = Instant::now();
        studio.rewind(0.3);
        wait("held");
        took(at, "rewind to ready");
        studio.go();
        wait("recording");
        std::thread::sleep(Duration::from_millis(2300));
        let at = Instant::now();
        let shown = studio.seconds();
        studio.finish();
        let saved = wait("saved").expect("a video");
        took(at, "stop to Saved");
        println!("shown {shown:.2} s, saved {:.2} s, {} {:?}", saved.seconds, saved.bytes, saved.path);
        send_engine::release(&saved.take);
    }
}
