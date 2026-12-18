#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Volume {
    pub(super) level: f64,
    pub(super) muted: bool,
}

impl Volume {
    /// Choosing a level unmutes, so the change is heard. A non-finite level
    /// changes nothing.
    pub(super) fn set_level(&mut self, level: f64) {
        if level.is_finite() {
            self.level = level.clamp(0.0, 1.0);
            self.muted = false;
        }
    }

    pub(super) fn toggle_mute(&mut self) {
        self.muted = !self.muted;
    }

    pub(super) fn output(self) -> f64 {
        if self.muted { 0.0 } else { self.level }
    }
}

#[cfg(test)]
#[path = "../../tests/state/player/volume_test.rs"]
mod tests;
