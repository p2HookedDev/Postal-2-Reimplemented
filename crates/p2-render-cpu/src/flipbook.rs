const LOWEST_RATE: f32 = 0.1;
const HIGHEST_RATE: f32 = 100.0;
/// Retail steps a flipbook with `MaxFrameRate` 0 on every drawn frame; ours steps it at this fixed rate.
const UNSET_RATE: f32 = 60.0;

#[derive(Debug, Clone)]
pub struct FlipbookClock {
    frames: usize,
    shown: usize,
    accumulator: f32,
    step: f32,
    catch_up: f32,
}

fn frame_time(rate: f32) -> f32 {
    1.0 / rate.clamp(LOWEST_RATE, HIGHEST_RATE)
}

impl FlipbookClock {
    pub fn new(frames: usize, min_frame_rate: f32, max_frame_rate: f32) -> Self {
        let step = frame_time(if max_frame_rate == 0.0 { UNSET_RATE } else { max_frame_rate });
        Self { frames: frames.max(1), shown: 0, accumulator: 0.0, step, catch_up: frame_time(min_frame_rate) }
    }

    pub fn shown(&self) -> usize {
        self.shown
    }

    pub fn tick(&mut self, seconds: f32) -> bool {
        self.accumulator += seconds;
        if self.accumulator < self.step {
            return false;
        }
        self.accumulator = if self.accumulator < self.catch_up { 0.0 } else { (self.accumulator - self.catch_up).min(self.catch_up) };
        self.shown = (self.shown + 1) % self.frames;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_once_a_frame_time_has_passed_and_starts_over() {
        let mut clock = FlipbookClock::new(3, 0.0, 12.0);
        assert!(!clock.tick(0.05));
        assert!(clock.tick(0.05));
        assert_eq!(clock.shown(), 1);
        assert!(!clock.tick(0.05), "the remainder is dropped");
        assert!(clock.tick(0.04));
        assert!(clock.tick(0.1));
        assert_eq!(clock.shown(), 0, "the chain wraps to its first frame");
    }

    #[test]
    fn a_minimum_rate_at_or_above_the_maximum_keeps_the_remainder() {
        let mut clock = FlipbookClock::new(2, 15.0, 15.0);
        assert!(clock.tick(0.1));
        assert!(!clock.tick(0.0), "0.1 - 1/15 is kept, below one frame time");
        assert!(clock.tick(0.04));
    }

    #[test]
    fn rates_are_clamped_and_an_unset_rate_is_fixed() {
        let mut slow = FlipbookClock::new(2, 0.0, 0.01);
        assert!(!slow.tick(9.9));
        assert!(slow.tick(0.2), "0.01 frames a second is clamped to 0.1");
        let mut unset = FlipbookClock::new(2, 0.0, 0.0);
        assert!(!unset.tick(0.01));
        assert!(unset.tick(0.01));
    }
}
