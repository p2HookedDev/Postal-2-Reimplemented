use super::*;

fn near(a: Vector, b: Vector) -> bool {
    (a - b).size() < 1e-3
}

#[test]
fn sub_action_window_starts_now_and_lasts_its_duration() {
    assert_eq!(sub_action_window(2.0, 1.0, 8.0), (0.25, 0.375));
}

#[test]
fn an_effect_at_a_bone_offsets_along_the_bone_axes() {
    let axes = [Vector::new(0.0, 1.0, 0.0), Vector::new(-1.0, 0.0, 0.0), Vector::new(0.0, 0.0, 1.0)];
    let (at, facing) = effect_placement(Vector::new(5.0, 0.0, 0.0), &axes, Vector::new(1.0, 2.0, 3.0), Rotator::ZERO);
    assert!(near(at, Vector::new(3.0, 1.0, 3.0)));
    assert!(facing.axes().iter().zip(&axes).all(|(&got, &want)| near(got, want)));
}

#[test]
fn an_effect_turn_is_composed_in_the_owner_frame_not_added() {
    let (owner, turn) = (Rotator::new(0, 0, 16384), Rotator::new(0, 8192, 0));
    let (_, facing) = effect_placement(Vector::ZERO, &owner.axes(), Vector::ZERO, turn);
    let [x, y, _] = owner.axes();
    assert!(near(facing.axes()[0], (x + y) * std::f32::consts::FRAC_1_SQRT_2));
    assert!(!near(facing.axes()[0], Rotator::new(0, 8192, 16384).axes()[0]));
}
