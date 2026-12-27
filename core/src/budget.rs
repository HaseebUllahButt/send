//! How many bits to spend, so the file looks good and stays under its limit.

pub const AUDIO_KBPS: u32 = 160;
const LOWEST_KBPS: f64 = 200.0;

/// Kilobits per second for this picture. The base is 1920x1080 at 30 frames.
pub fn quality_kbps(quality: &str, width: u32, height: u32, fps: u32) -> u32 {
    let base = match quality {
        "small" => 2500.0,
        "best" => 12000.0,
        _ => 6000.0,
    };
    let share = (width as f64 * height as f64) / (1920.0 * 1080.0);
    (base * share.powf(0.75) * (fps as f64 / 30.0).powf(0.6)) as u32
}

/// Kilobits per second that keep the file under its limit.
///
/// Spreads what is left over the time that is left, but always keeps enough for another
/// half of the planned time. A talk that runs over gets a softer picture and still fits,
/// up to twice the planned length.
pub fn budget_kbps(top: u32, limit_bytes: f64, written: f64, elapsed: f64, planned: f64) -> u32 {
    if limit_bytes <= 0.0 {
        return top;
    }
    let left = limit_bytes * 0.94 - written;
    let seconds = (planned - elapsed).max(planned / 2.0);
    let video = left * 8.0 / 1000.0 / seconds - AUDIO_KBPS as f64;
    video.max(LOWEST_KBPS).min(top as f64) as u32
}

/// The rate for encoding a finished take of this length again, to fit the limit.
pub fn fit_kbps(top: u32, limit_bytes: f64, seconds: f64) -> u32 {
    if limit_bytes <= 0.0 {
        return top;
    }
    (limit_bytes * 0.93 * 8.0 / 1000.0 / seconds.max(1.0) - AUDIO_KBPS as f64).min(top as f64).max(100.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_under_the_limit() {
        // Second by second, even when the talk runs twice as long as planned.
        for (minutes, least) in [(5, 75e6), (10, 90e6)] {
            let mut written = 0.0;
            for second in 0..minutes * 60 {
                let kbps = budget_kbps(6000, 100e6, written, second as f64, 300.0);
                written += (kbps as f64 * 1.03 + AUDIO_KBPS as f64) * 125.0;
            }
            assert!(written < 100e6 && written > least, "{minutes} minutes: {written}");
        }
    }
}
