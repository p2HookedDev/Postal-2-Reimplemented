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
#[path = "../../p2-tests/unit/p2-render-cpu/flipbook.rs"]
mod tests;
