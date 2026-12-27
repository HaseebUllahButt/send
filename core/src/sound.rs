//! Plain sound: 48 kHz, two channels, 16 bits. Every cut gets a soft edge, so it cannot click.

pub const RATE: usize = 48000;
/// Bytes in one sample of both channels.
pub const FRAME: usize = 4;
/// Samples in a soft edge: 5 ms.
pub const FADE: usize = RATE / 200;

fn scale(data: &mut [u8], sample: usize, part: usize, whole: usize) {
    for side in 0..2 {
        let at = sample * FRAME + side * 2;
        let value = i16::from_le_bytes([data[at], data[at + 1]]) as i32;
        let soft = (value * part as i32 / whole as i32) as i16;
        data[at..at + 2].copy_from_slice(&soft.to_le_bytes());
    }
}

/// Fade the start in. `risen` says how many samples have already had their fade.
pub fn fade_in(data: &mut [u8], risen: usize) {
    let count = (data.len() / FRAME).min(FADE.saturating_sub(risen));
    for n in 0..count {
        scale(data, n, risen + n, FADE);
    }
}

pub fn fade_out(data: &mut [u8]) {
    let samples = data.len() / FRAME;
    let length = FADE.min(samples);
    for n in 0..length {
        scale(data, samples - 1 - n, n, length);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_are_soft() {
        let loud = || 10000i16.to_le_bytes().repeat(2 * 1000);
        let at = |d: &[u8], n: usize| i16::from_le_bytes([d[n * 4], d[n * 4 + 1]]);
        let mut data = loud();
        fade_in(&mut data, 0);
        fade_out(&mut data);
        assert_eq!((at(&data, 0), at(&data, 500), at(&data, 999)), (0, 10000, 0));
        // A fade that is spread over two pieces has no step between them.
        let mut second = loud();
        fade_in(&mut second, 100);
        assert_eq!(at(&second, 0), (10000 * 100 / FADE as i32) as i16);
    }
}
