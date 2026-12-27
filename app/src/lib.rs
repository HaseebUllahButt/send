//! Send: the interface. `main.rs` is the program.

pub mod app;
pub mod area;
pub mod bar;
pub mod card;
pub mod face;
pub mod glyph;
pub mod keys;
pub mod line;
pub mod options;
pub mod panel;
pub mod say;
pub mod theme;

pub const ID: &str = "io.github.haseebullahbutt.Send";

/// The local date and time, for file names.
pub fn stamp() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    when(now.as_secs() as i64, "%Y%m%d-%H%M%S")
}

/// A moment in local time, in the form that strftime knows.
pub fn when(seconds: i64, form: &str) -> String {
    let form = std::ffi::CString::new(form).unwrap_or_default();
    let mut words = [0u8; 64];
    // SAFETY: the buffer and its size belong together, and both calls only write to what is given.
    let long = unsafe {
        let seconds = seconds as libc::time_t;
        let mut parts = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut parts);
        libc::strftime(words.as_mut_ptr().cast(), words.len(), form.as_ptr(), &parts)
    };
    String::from_utf8_lossy(&words[..long]).into_owned()
}
