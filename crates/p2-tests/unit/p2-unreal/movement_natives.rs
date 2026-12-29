use super::*;

#[test]
fn pitch_wraps_only_above_half_a_turn() {
    assert_eq!(signed_pitch(0xf000), -4096);
    assert_eq!(signed_pitch(0x8000), 0x8000);
    assert_eq!(signed_pitch(-100), -100);
}

#[test]
fn stair_targets_need_a_second_step() {
    assert_eq!(stair_pitch_rising(500, 50.0, 30.0), STAIR_PITCH_UP);
    assert_eq!(stair_pitch_rising(500, 50.0, 45.0), 500);
    assert_eq!(stair_pitch_rising(-500, 50.0, 45.0), 0);
    assert_eq!(stair_pitch_falling(-500, 50.0, 70.0), STAIR_PITCH_DOWN);
    assert_eq!(stair_pitch_falling(-500, 50.0, 55.0), -500);
    assert_eq!(stair_pitch_falling(500, 50.0, 55.0), 0);
}

#[test]
fn stair_step_turns_after_the_wait() {
    assert_eq!(stair_step(0, 3600, 0.1, 1.0), (1440, false));
    assert_eq!(stair_step(500, 0, 0.01, 1.0), (460, false));
    assert_eq!(stair_step(0, 3600, 0.3, 1.0), (3600, false));
    assert_eq!(stair_step(500, 0, 0.1, 0.1), (500, false));
}

#[test]
fn stair_step_restarts_the_time_when_settled() {
    assert_eq!(stair_step(5, 0, 0.1, 0.1), (5, true));
    assert_eq!(stair_step(STAIR_PITCH_DOWN, STAIR_PITCH_DOWN, 0.1, 0.1), (STAIR_PITCH_DOWN, true));
    assert_eq!(stair_step(STAIR_PITCH_UP, STAIR_PITCH_UP, 0.1, 0.1), (STAIR_PITCH_UP, false));
}

#[test]
fn jump_straight_up_without_distance_or_speed() {
    let velocity = suggest_jump_velocity(Vector::new(0.0, 0.0, 50.0), 400.0, 100.0, 340.0, 500.0, -950.0);
    assert_eq!(velocity, Vector::new(0.0, 0.0, 340.0));
    let velocity = suggest_jump_velocity(Vector::new(100.0, 0.0, 0.0), 0.0, 500.0, 340.0, 500.0, -950.0);
    assert_eq!(velocity, Vector::new(0.0, 0.0, 500.0));
}

#[test]
fn jump_without_downward_gravity_is_horizontal() {
    let velocity = suggest_jump_velocity(Vector::new(100.0, 0.0, 50.0), 200.0, 100.0, 340.0, 500.0, 0.0);
    assert_eq!(velocity, Vector::new(200.0, 0.0, 0.0));
}

#[test]
fn jump_vertical_speed_is_capped() {
    let velocity = suggest_jump_velocity(Vector::new(400.0, 0.0, 0.0), 400.0, 100.0, 340.0, 500.0, -950.0);
    assert_eq!(velocity, Vector::new(400.0, 0.0, 440.0));
}

#[test]
fn jump_below_base_speed_slows_the_horizontal() {
    let velocity = suggest_jump_velocity(Vector::new(100.0, 0.0, 0.0), 1000.0, 300.0, 340.0, 600.0, -950.0);
    assert_eq!(velocity, Vector::new(600.0, 0.0, 300.0));
}
