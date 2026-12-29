use super::*;

#[test]
fn landing_velocity_adds_a_tick_of_gravity_and_drags_in_water() {
    let v = landing_velocity(Vector::new(100.0, 0.0, 0.0), Vector::new(0.0, 0.0, -1500.0), 0.0);
    assert_eq!((v.x, v.y, v.z), (100.0, 0.0, -150.0));
    let v = landing_velocity(Vector::new(100.0, 0.0, 0.0), Vector::ZERO, 2.0);
    assert!((v.x - 80.0).abs() < 1e-4);
}

#[test]
fn single_precision_point_seven_is_not_a_floor() {
    assert!(!on_floor(Vector::new(0.0, 0.0, 0.7)));
    assert!(on_floor(Vector::new(0.0, 0.0, 0.71)));
    assert!(on_floor(Vector::new(0.0, 0.0, 1.0)));
}
