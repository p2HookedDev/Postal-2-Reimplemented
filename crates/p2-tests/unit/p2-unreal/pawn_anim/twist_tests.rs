use super::{FootTwist, TWIST_MAX, TWIST_START};

const STILL: FootTwist = FootTwist { rot: 1000, turn_dir: 0, turning: false, still: true };

#[test]
fn standing_feet_stay_until_the_body_is_far_enough_round() {
    assert_eq!(STILL.step(1000 + TWIST_START - 1, true, 0.1), STILL);
    let turned = STILL.step(1000 + TWIST_START, true, 0.1);
    assert!(turned.turning && turned.turn_dir == 1 && turned.rot == 1000);
    assert_eq!(STILL.step(1000 - TWIST_START, true, 0.1).turn_dir, -1);
}

#[test]
fn turning_feet_follow_within_the_limit_and_stop_near_the_body() {
    let turning = FootTwist { turning: true, ..STILL };
    assert_eq!(turning.step(1000 + TWIST_MAX + 500, true, 0.1).rot, 1500);
    assert_eq!(turning.step(1000 + 4096, true, 0.5).rot, 1000 + 8192);
    let done = turning.step(1000 + 100, true, 0.5);
    assert!(!done.turning && done.rot == 1000);
}

#[test]
fn the_short_way_round_counts_and_starting_to_stand_puts_the_feet_on_the_body() {
    let wrapped = FootTwist { rot: 65000, ..STILL }.step(100, true, 0.1);
    assert!(!wrapped.turning);
    let stood = FootTwist { rot: 0, turn_dir: 0, turning: false, still: false }.step(30000, true, 0.1);
    assert!(stood.still && !stood.turning && stood.rot == 30000);
    assert!(STILL.step(1000 + 4096, false, 0.1).turning);
}
