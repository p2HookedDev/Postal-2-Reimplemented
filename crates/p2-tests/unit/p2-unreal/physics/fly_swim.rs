use super::*;

fn close(a: Vector, b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
}

#[test]
fn a_pawn_enters_water_with_twice_its_average_velocity_less_the_old_one() {
    assert!(close(entry_velocity([0.0, 0.0, -100.0].into(), [0.0, 0.0, -50.0].into(), 1000.0), [0.0, 0.0, -150.0]));
}

#[test]
fn the_entry_velocity_is_capped_at_terminal_velocity() {
    assert!(close(entry_velocity([0.0, 0.0, -1000.0].into(), Vector::ZERO, 500.0), [0.0, 0.0, -500.0]));
}

#[test]
fn only_a_slow_sink_bobs() {
    assert!(close(sink_bob([30.0, 40.0, -100.0].into()), [30.0, 40.0, -115.0]));
    assert!(close(sink_bob([30.0, 40.0, -200.0].into()), [30.0, 40.0, -200.0]));
    assert!(close(sink_bob([30.0, 40.0, 10.0].into()), [30.0, 40.0, 10.0]));
}

#[test]
fn the_water_line_lies_inside_the_pawns_own_volume_and_outside_any_other() {
    let (in_water, out_of_water) = (Vector::ZERO, Vector::new(0.0, 0.0, 100.0));
    assert!(close(water_line_point(in_water, out_of_water, 0.5, true), [0.0, 0.0, 49.9]));
    assert!(close(water_line_point(in_water, out_of_water, 0.5, false), [0.0, 0.0, 50.1]));
}
