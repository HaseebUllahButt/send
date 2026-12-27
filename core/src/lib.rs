//! The parts of Send that every computer shares. Nothing here knows about windows, cameras or video files.

pub mod budget;
pub mod settings;
pub mod sound;
pub mod take;
pub mod timeline;

pub use settings::{Bar, Face, Settings};
pub use take::{Part, Piece, Take, TakeInfo};
pub use timeline::Timeline;

/// "3:07"
pub fn clock(seconds: f64) -> String {
    let whole = (seconds + 0.001).max(0.0) as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

#[cfg(test)]
mod tests {
    #[test]
    fn clock() {
        assert_eq!(super::clock(187.9), "3:07");
        assert_eq!(super::clock(59.9995), "1:00");
        assert_eq!(super::clock(-1.0), "0:00");
    }
}
