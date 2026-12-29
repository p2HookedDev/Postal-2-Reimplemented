use super::*;

#[test]
fn a_landed_actor_levels_on_flat_floor_and_tilts_on_a_slope() {
    let facing = Rotator { pitch: 1000, yaw: 16384, roll: 500 };
    assert_eq!(slope_rotation(Vector::new(0.0, 0.0, 1.0), facing), Rotator { pitch: 0, yaw: 16384, roll: 0 });
    let up_the_slope = slope_rotation(Vector::new(0.0, -0.5, 0.866), facing);
    assert!(up_the_slope.pitch > 0 && up_the_slope.yaw == 16384);
    let across = slope_rotation(Vector::new(0.5, 0.0, 0.866), facing);
    assert!(across.pitch == 0 && across.roll != 0);
}

#[test]
fn a_decoration_slides_off_a_ledge_only_when_both_diagonals_overhang() {
    assert_eq!(ledge_push([1.0, 0.0, 0.0, 0.0], 100.0, 20.0), None);
    assert_eq!(ledge_push([1.0, 0.0, 1.0, 0.0], 100.0, 20.0), None);
    assert_eq!(ledge_push([1.0, 0.0, 0.0, 1.0], 100.0, 20.0), Some(Vector::new(2.0, 0.0, 0.5) * 100.0));
    assert_eq!(ledge_push([1.0, 1.0, 0.0, 0.0], 10.0, 20.0), Some(Vector::new(0.0, 2.0, 0.5) * 60.0));
}

#[test]
fn water_slows_a_projectile_before_its_acceleration_adds() {
    let (velocity, acceleration) = (Vector::new(1000.0, 0.0, 0.0), Vector::new(0.0, 0.0, -100.0));
    assert_eq!(pass_velocity(velocity, acceleration, 0.5, 0.0), Vector::new(1000.0, 0.0, -50.0));
    assert_eq!(pass_velocity(velocity, acceleration, 0.5, 2.4), Vector::new(760.0, 0.0, -50.0));
}
