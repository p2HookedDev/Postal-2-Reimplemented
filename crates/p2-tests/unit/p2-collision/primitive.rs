use super::*;

#[test]
fn line_enters_cylinder_wall_and_cap() {
    let hit = segment_cylinder(Vector::new(-100.0, 0.0, 0.0), Vector::new(100.0, 0.0, 0.0), Vector::ZERO, 10.0, 20.0).unwrap();
    assert!((hit.location.x + 10.0).abs() < 1e-4 && hit.normal == Vector::new(-1.0, 0.0, 0.0));
    let hit = segment_cylinder(Vector::new(0.0, 0.0, 100.0), Vector::new(0.0, 0.0, -100.0), Vector::ZERO, 10.0, 20.0).unwrap();
    assert!((hit.location.z - 20.0).abs() < 1e-4 && hit.normal == Vector::new(0.0, 0.0, 1.0));
    assert!(segment_cylinder(Vector::new(-100.0, 50.0, 0.0), Vector::new(100.0, 50.0, 0.0), Vector::ZERO, 10.0, 20.0).is_none());
}

#[test]
fn line_from_inside_hits_only_heading_inward() {
    assert!(segment_cylinder(Vector::ZERO, Vector::new(300.0, 0.0, 0.0), Vector::ZERO, 10.0, 20.0).is_none());
    assert!(segment_cylinder(Vector::new(5.0, 0.0, 0.0), Vector::new(300.0, 0.0, 0.0), Vector::ZERO, 10.0, 20.0).is_none());
    let hit = segment_cylinder(Vector::new(5.0, 0.0, 0.0), Vector::new(-300.0, 0.0, 0.0), Vector::ZERO, 10.0, 20.0).unwrap();
    assert!(hit.time == 0.0 && hit.location == Vector::new(5.0, 0.0, 0.0) && hit.normal == Vector::new(1.0, 0.0, 0.0));
}

#[test]
fn world_to_local_inverts_the_placement() {
    let (location, scale, pre_pivot) = (Vector::new(100.0, -50.0, 20.0), Vector::new(2.0, 1.0, 0.5), Vector::new(1.0, 0.0, 4.0));
    let local = Vector::new(3.0, 4.0, 5.0);
    let axes = p2_math::Rotator::new(0, 16384, 0).axes();
    let s = (local - pre_pivot) * scale;
    let world = location + axes[0] * s.x + axes[1] * s.y + axes[2] * s.z;
    let back = world_to_local(world, location, &axes, scale, pre_pivot).unwrap_or(Vector::new(f32::NAN, f32::NAN, f32::NAN));
    for i in 0..3 {
        assert!((back[i] - local[i]).abs() < 1e-3, "{back:?} != {local:?}");
    }
    assert_eq!(world_to_local(world, location, &axes, Vector::new(0.0, 1.0, 1.0), pre_pivot), None);
}
