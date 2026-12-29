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
mod tests {
    use super::*;

    #[test]
    fn frame_schedules_advance_the_same_number_of_ticks() {
        for fps in [30, 60, 144, 267] {
            let mut clock = SimulationClock::default();
            let mut ticks = 0;
            let mut previous = 0;
            for frame in 1..=15 * fps {
                let now = frame * ONE_TICK / fps;
                clock.advance(Duration::from_nanos(now - previous));
                previous = now;
                if let Some(batch) = clock.take() {
                    assert_eq!(batch.step, 1.0 / 60.0);
                    ticks += batch.count;
                }
            }
            assert_eq!(ticks, 900);
            assert!(clock.take().is_none());
            assert!(clock.drain_dropped().is_zero());
        }
    }

    #[test]
    fn busy_worker_retains_bounded_time_and_reports_overflow_once() {
        let mut clock = SimulationClock::default();
        clock.advance(Duration::from_millis(80));
        assert_eq!(clock.take().unwrap().count, 4);
        clock.advance(Duration::from_millis(4));
        assert_eq!(clock.take().unwrap().count, 1);
        assert!(clock.drain_dropped().is_zero());
        let mut clock = SimulationClock::default();
        clock.advance(Duration::from_millis(150));
        assert_eq!(clock.take().unwrap().count, 4);
        assert_eq!(clock.take().unwrap().count, 2);
        assert!(clock.take().is_none());
        assert_eq!(clock.drain_dropped(), Duration::from_millis(50));
        assert!(clock.drain_dropped().is_zero());
    }
}
