//! Draws the face into recordings of one window, where the bubble on the screen is not in the picture.

use crate::pipe::Pipeline;
use crate::{DrawnFace, Frame};
use gst::prelude::*;
use std::sync::{Arc, Mutex};

/// The newest picture from the camera.
pub type Newest = Arc<Mutex<Option<Arc<Frame>>>>;

pub struct Bubble {
    pub camera: Newest,
    pub face: Arc<Mutex<Option<DrawnFace>>>,
    out: Option<(gst_app::AppSrc, gst::Element, u32)>,
    size: Mutex<u32>,
}

impl Bubble {
    pub fn new(camera: Newest, face: Arc<Mutex<Option<DrawnFace>>>) -> Bubble {
        Bubble { camera, face, out: None, size: Mutex::new(0) }
    }

    pub fn connect(mut self, pipeline: &Pipeline, fps: u32) -> Bubble {
        self.out = Some((pipeline.source("bubble"), pipeline.get("face"), fps));
        self
    }

    pub fn end(&self) {
        if let Some((source, ..)) = &self.out {
            let _ = source.end_of_stream();
        }
    }

    /// The mixer needs a picture for every frame, so with no face it gets a tiny clear one.
    pub fn push(&self, at: gst::ClockTime, long: gst::ClockTime) {
        let Some((source, mixer, fps)) = &self.out else { return };
        let face = *self.face.lock().unwrap();
        let picture = self.camera.lock().unwrap().clone();
        let (pixels, size, x, y) = match (face, picture) {
            (Some(face), Some(picture)) if face.size >= 2 => (paint(&picture, &face), face.size, face.x, face.y),
            _ => (vec![0; 16], 2, 0, 0),
        };
        let mut before = self.size.lock().unwrap();
        if *before != size {
            *before = size;
            let caps = gst::Caps::builder("video/x-raw")
                .field("format", "BGRA")
                .field("width", size as i32)
                .field("height", size as i32)
                .field("framerate", gst::Fraction::new(*fps as i32, 1))
                .build();
            source.set_caps(Some(&caps));
        }
        if let Some(pad) = mixer.static_pad("sink_1") {
            pad.set_property("xpos", x);
            pad.set_property("ypos", y);
        }
        let mut buffer = gst::Buffer::from_slice(pixels);
        {
            let buffer = buffer.get_mut().expect("a new buffer");
            buffer.set_pts(at);
            buffer.set_dts(at);
            buffer.set_duration(long);
        }
        let _ = source.push_buffer(buffer);
    }
}

/// The picture scaled to a square with round corners and a soft edge.
pub fn paint(picture: &Frame, face: &DrawnFace) -> Vec<u8> {
    let size = face.size as usize;
    let mut out = vec![0u8; size * size * 4];
    let (wide, high) = (picture.width as usize, picture.height as usize);
    if picture.data.len() < picture.stride * high || wide < 2 || high < 2 {
        return out;
    }
    let half = size as f32 / 2.0;
    let radius = (face.radius as f32).clamp(0.0, half);
    let step = wide.min(high) as f32 / size as f32;
    // Average a few points when the picture gets much smaller, so it does not shimmer.
    let points = if step > 1.4 { 2 } else { 1 };
    for y in 0..size {
        let dy = ((y as f32 + 0.5 - half).abs() - (half - radius)).max(0.0);
        for x in 0..size {
            let dx = ((x as f32 + 0.5 - half).abs() - (half - radius)).max(0.0);
            let cover = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            let cover = if radius < 0.5 { 1.0 } else { cover };
            if cover == 0.0 {
                continue;
            }
            let from = if face.mirror { size - 1 - x } else { x };
            let mut sum = [0.0f32; 3];
            for py in 0..points {
                for px in 0..points {
                    let sx = (from as f32 + (px as f32 + 0.5) / points as f32) * step - 0.5;
                    let sy = (y as f32 + (py as f32 + 0.5) / points as f32) * step - 0.5;
                    let (sx, sy) = (sx.clamp(0.0, wide as f32 - 1.001), sy.clamp(0.0, high as f32 - 1.001));
                    let (left, top) = (sx as usize, sy as usize);
                    let (fx, fy) = (sx - left as f32, sy - top as f32);
                    let at = top * picture.stride + left * 4;
                    let d = &picture.data;
                    for (c, sum) in sum.iter_mut().enumerate() {
                        let up = d[at + c] as f32 * (1.0 - fx) + d[at + 4 + c] as f32 * fx;
                        let low = at + picture.stride + c;
                        let down = d[low] as f32 * (1.0 - fx) + d[low + 4] as f32 * fx;
                        *sum += up * (1.0 - fy) + down * fy;
                    }
                }
            }
            let at = (y * size + x) * 4;
            for c in 0..3 {
                out[at + c] = (sum[c] / (points * points) as f32 + 0.5) as u8;
            }
            out[at + 3] = (cover * 255.0 + 0.5) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mirrored_circle() {
        // Left half dark, right half light.
        let data = (0..64 * 64).flat_map(|i| if i % 64 < 32 { [10, 10, 10, 255] } else { [240, 240, 240, 255] }).collect();
        let picture = Frame { width: 64, height: 64, stride: 256, data };
        let face = DrawnFace { x: 0, y: 0, size: 32, radius: 16.0, mirror: true };
        let out = paint(&picture, &face);
        let at = |x: usize, y: usize| (out[(y * 32 + x) * 4], out[(y * 32 + x) * 4 + 3]);
        assert_eq!((at(8, 16), at(24, 16)), ((240, 255), (10, 255)));
        assert_eq!((at(0, 0).1, at(31, 31).1), (0, 0));
        assert_eq!(paint(&picture, &DrawnFace { radius: 0.0, ..face })[3], 255);
    }
}
