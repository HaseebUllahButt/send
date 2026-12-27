//! Lists cameras, microphones and windows.

use crate::screen::{self, Kind};
use crate::{Device, camera, pipe, sound, x11};
use gst::prelude::*;
use serde_json::Value;
use std::fs;
use std::os::fd::AsRawFd;

fn device(id: &str, name: &str) -> Device {
    Device { id: id.into(), name: name.into() }
}

/// Reads what the system already knows, and does not open the cameras.
pub fn cameras() -> Vec<Device> {
    if camera::fake() {
        return vec![device("/dev/fake", "Test camera")];
    }
    if cfg!(target_os = "macos") {
        return known("Video/Source", "device-index");
    }
    let mut found: Vec<(u32, Device)> = Vec::new();
    for entry in fs::read_dir("/sys/class/video4linux").into_iter().flatten().flatten() {
        let node = entry.file_name().to_string_lossy().into_owned();
        let Some(number) = node.strip_prefix("video").and_then(|n| n.parse().ok()) else { continue };
        let read = |name: &str| fs::read_to_string(entry.path().join(name)).unwrap_or_default().trim().to_owned();
        let notes = fs::read_to_string(format!("/run/udev/data/c{}", read("dev"))).unwrap_or_default();
        let known = notes.lines().find_map(|l| l.strip_prefix("E:ID_V4L_CAPABILITIES="));
        let path = format!("/dev/{node}");
        if known.map_or_else(|| takes_pictures(&path), |list| list.contains(":capture:")) {
            found.push((number, device(&path, &read("name"))));
        }
    }
    found.sort_by_key(|(number, _)| *number);
    found.into_iter().map(|(_, device)| device).collect()
}

/// Asks the device itself. Only for systems without udev.
fn takes_pictures(path: &str) -> bool {
    const ASK: libc::c_ulong = 0x80685600; // VIDIOC_QUERYCAP
    let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(path) else { return false };
    let mut answer = [0u32; 26];
    let good = unsafe { libc::ioctl(file.as_raw_fd(), ASK as _, answer.as_mut_ptr()) } == 0;
    good && answer[22] & 0x1001 != 0 // device_caps: takes pictures, on one or more planes
}

pub fn microphones() -> Vec<Device> {
    if sound::fake() {
        return vec![device("fake", "Test microphone")];
    }
    known("Audio/Source", "device")
}

/// The devices that GStreamer lists. `setting` is the setting that picks one, a number on a Mac and a name on Linux.
fn known(class: &str, setting: &str) -> Vec<Device> {
    if pipe::init().is_err() {
        return Vec::new();
    }
    let monitor = gst::DeviceMonitor::new();
    monitor.add_filter(Some(class), None);
    let mut found: Vec<Device> = Vec::new();
    if monitor.start().is_ok() {
        for one in monitor.devices() {
            let class = one.properties().and_then(|p| p.get::<String>("device.class").ok());
            if class.as_deref() == Some("monitor") {
                continue;
            }
            let part = one.create_element(None).ok().filter(|e| e.find_property(setting).is_some());
            let value = part.map(|e| e.property_value(setting));
            let id = value.and_then(|v| v.get::<String>().ok().or_else(|| v.get::<i32>().ok().map(|n| n.to_string()))).unwrap_or_default();
            if !id.is_empty() && !id.ends_with(".monitor") && found.iter().all(|d| d.id != id) {
                found.push(device(&id, &one.display_name()));
            }
        }
        monitor.stop();
    }
    found
}

/// The windows that can be recorded. Empty when the desktop shows its own picker.
pub fn windows() -> Vec<Device> {
    match screen::kind() {
        Kind::Niri => niri_windows(),
        Kind::X11 => x11::windows().unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn niri_windows() -> Vec<Device> {
    let Some(Value::Array(list)) = screen::niri("Windows") else { return Vec::new() };
    let text = |w: &Value, key: &str| w[key].as_str().unwrap_or_default().to_owned();
    list.iter()
        .filter(|w| !text(w, "app_id").to_lowercase().split('.').any(|part| part == "send"))
        .map(|w| {
            let words = [text(w, "app_id"), text(w, "title")];
            let name = words.iter().filter(|t| !t.is_empty()).map(String::as_str).collect::<Vec<_>>().join(" – ");
            device(&w["id"].to_string(), if name.is_empty() { "Window" } else { &name })
        })
        .collect()
}
