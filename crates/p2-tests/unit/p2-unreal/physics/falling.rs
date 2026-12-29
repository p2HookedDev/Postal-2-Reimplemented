use super::*;

#[test]
fn a_pawn_inside_a_trigger_volume_falls_as_fast_as_outside() {
    let (old, tick) = (Vector::new(100.0, 0.0, 550.0), 0.05);
    let outside = fall_velocity(old, Vector::new(0.0, 0.0, -1500.0), tick, 0.0, 0.0);
    assert_eq!(outside, Vector::new(100.0, 0.0, 550.0 - 1500.0 * 0.025));
    let inside = fall_velocity(old, Vector::new(0.0, 0.0, -3000.0), tick, 99.0 * 0.5 / 100.0, 0.3 * 0.5);
    assert!((inside[2] - (550.0 * 0.9925 - 3000.0 * 0.505 * 0.025)).abs() < 1e-3 && (inside[0] - 99.25).abs() < 1e-3, "{inside:?}");
}
