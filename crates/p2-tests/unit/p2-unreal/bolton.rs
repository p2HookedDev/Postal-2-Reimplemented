use super::*;

#[test]
fn thrown_backwards_from_facing() {
    let east = thrown_back(Vector::new(10.0, 0.0, 5.0), 0);
    assert!((east[0] - (10.0 - DEATH_BACK)).abs() < 1e-3 && east[1].abs() < 1e-3 && east[2] == 5.0);
    let north = thrown_back(Vector::ZERO, 16384);
    assert!(north[0].abs() < 1e-3 && (north[1] + DEATH_BACK).abs() < 1e-3);
}

#[test]
fn throw_clamped_to_max() {
    let slow = Vector::new(300.0, 400.0, 0.0);
    assert_eq!(clamp_throw(slow), slow);
    let fast = clamp_throw(Vector::new(3000.0, 4000.0, 0.0));
    assert!((fast.size() - THROW_MAX).abs() < 1e-2 && (fast[0] - 900.0).abs() < 1e-2);
}

#[test]
fn cap_retires_oldest() {
    let mut bodies = VecDeque::new();
    for i in 0..CAP as u32 {
        assert_eq!(admit(&mut bodies, ObjectId(i)), None);
    }
    assert_eq!(admit(&mut bodies, ObjectId(99)), Some(ObjectId(0)));
    assert_eq!(bodies.len(), CAP);
    assert_eq!(bodies.back(), Some(&ObjectId(99)));
}

#[test]
fn struck_scaled_like_a_limb() {
    let push = struck_velocity(5.0, Vector::new(9000.0, 0.0, 4500.0)).unwrap_or(Vector::ZERO);
    assert!((push[0] - 100.0).abs() < 1e-3 && (push[2] - 50.0).abs() < 1e-3);
    assert_eq!(struck_velocity(0.0, Vector::new(9000.0, 0.0, 0.0)), None);
    assert_eq!(struck_velocity(5.0, Vector::ZERO), None);
    let blast = struck_velocity(50.0, Vector::new(0.0, 0.0, 1.0e6)).unwrap_or(Vector::ZERO);
    assert!((blast.size() - THROW_MAX).abs() < 1e-2);
}

#[test]
fn hull_size_about_origin() {
    assert_eq!(hull_size(&[[3.0, 4.0, -2.0], [-1.0, 0.0, 6.0]]), [5.0, 6.0]);
    assert_eq!(hull_size(&[]), [0.0, 0.0]);
}
