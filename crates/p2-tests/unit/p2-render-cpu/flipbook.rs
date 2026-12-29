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
fn a_procedural_clock_can_owe_at_most_one_step_at_matching_rates() {
    let mut clock = FlipbookClock::new(1, 30.0, 30.0);
    assert!(!clock.tick(0.02));
    assert!(clock.tick(0.02));
    assert!(clock.tick(1.0));
    assert!(clock.tick(0.0));
    assert!(!clock.tick(0.0));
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
