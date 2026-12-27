//! Maps clock time to recording time, across pauses. A pause is time that is not on the timeline.

#[derive(Clone, Copy, Debug)]
pub struct Stretch {
    pub start: f64,
    pub end: Option<f64>,
    /// Recording time at the start.
    pub before: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Timeline {
    pub parts: Vec<Stretch>,
}

impl Timeline {
    pub fn begin(&mut self, at: f64) {
        if !self.running() {
            let before = self.length(at);
            self.parts.push(Stretch { start: at, end: None, before });
        }
    }

    pub fn end(&mut self, at: f64) {
        if let Some(last) = self.parts.last_mut()
            && last.end.is_none()
        {
            last.end = Some(at.max(last.start));
        }
    }

    pub fn running(&self) -> bool {
        self.parts.last().is_some_and(|p| p.end.is_none())
    }

    pub fn length(&self, at: f64) -> f64 {
        self.parts.last().map_or(0.0, |p| p.before + (p.end.unwrap_or(at) - p.start).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_is_not_counted() {
        let mut line = Timeline::default();
        line.begin(10.0);
        line.end(12.0);
        assert_eq!(line.length(50.0), 2.0);
        line.begin(60.0);
        assert!(line.running());
        assert_eq!(line.length(61.0), 3.0);
    }
}
