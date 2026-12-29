use super::*;

#[test]
fn bounds_fold_join_and_overlap() {
    let b = Bounds::from_points([Vector::new(1.0, -2.0, 3.0), Vector::new(-1.0, 4.0, 0.5)]);
    assert_eq!(b, Bounds { min: Vector::new(-1.0, -2.0, 0.5), max: Vector::new(1.0, 4.0, 3.0) });
    assert_eq!(Bounds::from_points(std::iter::empty()), Bounds::EMPTY);
    let touching = Bounds { min: Vector::new(1.0, 0.0, 0.0), max: Vector::new(3.0, 1.0, 1.0) };
    let apart = Bounds { min: Vector::new(1.5, 0.0, 0.0), max: Vector::new(3.0, 1.0, 1.0) };
    assert!(b.overlaps(touching) && touching.overlaps(b));
    assert!(!b.overlaps(apart) && !Bounds::EMPTY.overlaps(b));
    assert_eq!(b.union(apart), Bounds { min: Vector::new(-1.0, -2.0, 0.0), max: Vector::new(3.0, 4.0, 3.0) });
}

#[test]
fn plane_distance_is_signed() {
    let (plane, p) = (Plane::from([0.0, 0.0, 1.0, 2.0]), Vector::new(5.0, -3.0, 5.0));
    assert_eq!((plane.distance(p), plane.flipped().distance(p)), (3.0, -3.0));
}

fn near(a: Vector, b: Vector) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
}

#[test]
fn axes_follow_the_engine_conventions() {
    assert!(near(Rotator::new(0, 16384, 0).rotate(Vector::new(1.0, 0.0, 0.0)), Vector::new(0.0, 1.0, 0.0)));
    assert!(near(Rotator::new(16384, 0, 0).vector(), Vector::new(0.0, 0.0, 1.0)));
    assert!(near(Rotator::new(0, 0, 16384).axes()[1], Vector::new(0.0, 0.0, -1.0)));
}

#[test]
fn the_sine_table_steps_every_four_units() {
    assert_eq!(table_sin(3), 0.0);
    assert_eq!(table_sin(QUARTER_TURN), 1.0);
    assert_eq!(table_sin(-QUARTER_TURN), -1.0);
    assert_eq!(table_sin(65536 + 4), table_sin(4));
}

#[test]
fn rotation_truncates_and_does_not_wrap() {
    assert_eq!(Vector::new(1.0, 0.0, 0.0).rotation(), Rotator::new(0, 0, 0));
    assert_eq!(Vector::new(0.0, 1.0, 0.0).rotation(), Rotator::new(0, 16383, 0));
    assert_eq!(Vector::new(0.0, -1.0, 0.0).rotation(), Rotator::new(0, -16383, 0));
    assert_eq!(Vector::new(-1.0, 0.0, 0.0).rotation(), Rotator::new(0, 32767, 0));
    assert_eq!(Vector::new(0.0, 0.0, 1.0).rotation(), Rotator::new(16383, 0, 0));
    assert_eq!(Vector::new(0.0, 0.0, -1.0).rotation(), Rotator::new(-16383, 0, 0));
}

#[test]
fn rotator_quaternion_round_trip() {
    for r in [[0, 0, 0], [0, 16384, 0], [4000, -9000, 2000], [-12000, 30000, -15000], [8192, 0, 32000]] {
        let q = rotator_to_quat(r.into());
        for v in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.3, -0.5, 0.8]] {
            let (a, b) = (quat_rotate(q, v.into()), Rotator::from(r).rotate(v.into()));
            assert!((0..3).all(|i| (a[i] - b[i]).abs() < 1e-4), "{r:?} {v:?}: {a:?} vs {b:?}");
        }
        let back = quat_to_rotator(q);
        assert!((0..3).all(|i| (back[i] - r[i]).rem_euclid(65536).min((r[i] - back[i]).rem_euclid(65536)) <= 2), "{r:?} -> {back:?}");
    }
}

#[test]
fn safe_normal_is_zero_for_tiny_vectors() {
    assert_eq!(Vector::new(5e-5, 0.0, 0.0).safe_normal(), Vector::ZERO);
    assert!(near(Vector::new(0.0, 3.0, 4.0).safe_normal(), Vector::new(0.0, 0.6, 0.8)));
    assert_eq!(Vector::new(1e-4, 0.0, 0.0).safe_normal(), Vector::ZERO);
    assert_eq!(Vector::new(5e-5, 0.0, 0.0).normalize(), Vector::new(5e-5, 0.0, 0.0));
}

#[test]
fn operators_are_per_component() {
    let (a, b) = (Vector::new(1.0, -2.0, 3.5), Vector::new(0.25, 4.0, -1.0));
    assert_eq!(a + b, Vector::new(1.25, 2.0, 2.5));
    assert_eq!(a - b, Vector::new(0.75, -6.0, 4.5));
    assert_eq!(a * b, Vector::new(0.25, -8.0, -3.5));
    assert_eq!(a * 2.0, Vector::new(2.0, -4.0, 7.0));
    assert_eq!(a.dot(b), 0.25 - 8.0 - 3.5);
    assert_eq!(Vector::new(1.0, 0.0, 0.0).cross(Vector::new(0.0, 1.0, 0.0)), Vector::new(0.0, 0.0, 1.0));
    assert_eq!((a.lerp(b, 0.0), a.lerp(b, 1.0)), (a, b));
}
