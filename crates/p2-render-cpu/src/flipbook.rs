use p2_assets::TextureTiming;

const LOWEST_RATE: f32 = 0.1;
const HIGHEST_RATE: f32 = 100.0;
/// Retail steps a flipbook with `MaxFrameRate` 0 on every drawn frame; ours steps it at this fixed rate.
const UNSET_RATE: f32 = 60.0;

#[derive(Debug, Clone)]
pub struct FlipbookClock {
    frames: usize,
    shown: usize,
    repeat_from: usize,
    prime_count: u8,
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
        Self { frames: frames.max(1), shown: 0, repeat_from: 0, prime_count: 0, accumulator: 0.0, step, catch_up: frame_time(min_frame_rate) }
    }

    pub fn for_chain(frames: usize, repeat_from: usize, timing: TextureTiming) -> Self {
        Self {
            repeat_from: if repeat_from < frames { repeat_from } else { 0 },
            prime_count: timing.prime_count,
            ..Self::new(frames, timing.min_frame_rate, timing.max_frame_rate)
        }
    }

    pub fn shown(&self) -> usize {
        self.shown
    }

    fn advance(&mut self) {
        self.shown += 1;
        if self.shown == self.frames {
            self.shown = self.repeat_from;
        }
    }

    pub fn tick(&mut self, seconds: f32) -> bool {
        let before = self.shown;
        if seconds > 0.0 {
            for _ in 0..std::mem::take(&mut self.prime_count) {
                self.advance();
            }
        }
        self.accumulator += seconds;
        if self.accumulator < self.step {
            return self.shown != before;
        }
        self.accumulator = if self.accumulator < self.catch_up { 0.0 } else { (self.accumulator - self.catch_up).min(self.catch_up) };
        self.advance();
        true
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-render-cpu/flipbook.rs"]
mod tests;
