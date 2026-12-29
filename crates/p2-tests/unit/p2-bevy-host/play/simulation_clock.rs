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
