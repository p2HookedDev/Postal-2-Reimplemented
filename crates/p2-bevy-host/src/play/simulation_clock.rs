use super::Duration;

const RATE: u64 = 60;
const ONE_TICK: u64 = 1_000_000_000;
const LIMIT: u64 = 6 * ONE_TICK;
const BATCH: u64 = 4;

#[derive(Default)]
pub(super) struct SimulationClock {
    credit: u64,
    dropped: u64,
}

#[derive(Clone, Copy)]
pub(super) struct TickBatch {
    pub(super) step: f32,
    pub(super) count: u32,
}

impl SimulationClock {
    pub(super) fn advance(&mut self, elapsed: Duration) {
        // Scale nanoseconds before division to keep fractional 60 Hz ticks across frames.
        let total = self.credit + elapsed.min(Duration::from_secs(1)).as_nanos() as u64 * RATE;
        self.credit = total.min(LIMIT);
        self.dropped += total - self.credit;
    }

    pub(super) fn take(&mut self) -> Option<TickBatch> {
        let ticks = (self.credit / ONE_TICK).min(BATCH);
        if ticks == 0 {
            return None;
        }
        self.credit -= ticks * ONE_TICK;
        Some(TickBatch { step: 1.0 / RATE as f32, count: ticks as u32 })
    }

    pub(super) fn drain_dropped(&mut self) -> Duration {
        Duration::from_nanos(std::mem::take(&mut self.dropped) / RATE)
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/play/simulation_clock.rs"]
mod tests;
