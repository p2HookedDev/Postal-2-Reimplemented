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
fn the_first_update_can_both_prime_the_loop_and_advance_a_timed_frame() {
    let timing = TextureTiming { min_frame_rate: 0.0, max_frame_rate: 2.0, prime_count: u8::MAX };
    let mut clock = FlipbookClock::for_chain(3, 1, timing);
    assert!(!clock.tick(0.0));
    assert_eq!(clock.shown(), 0);
    assert!(clock.tick(0.5));
    assert_eq!(clock.shown(), 2, "255 steps reach frame 1, then the interval reaches frame 2");
    assert!(clock.tick(0.5));
    assert_eq!(clock.shown(), 1);
    assert!(!clock.tick(0.25));
}

#[test]
fn an_unprimed_intro_runs_once_even_when_the_last_frame_links_to_itself() {
    let timing = TextureTiming { min_frame_rate: 0.0, max_frame_rate: 4.0, prime_count: 0 };
    for (repeat_from, frames) in [(1, [1, 2, 1, 2]), (2, [1, 2, 2, 2]), (3, [1, 2, 0, 1])] {
        let mut clock = FlipbookClock::for_chain(3, repeat_from, timing);
        for shown in frames {
            assert!(clock.tick(0.25));
            assert_eq!(clock.shown(), shown);
        }
    }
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
