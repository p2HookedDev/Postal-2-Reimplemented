use super::*;
use p2_physics::{Shape, World};

#[test]
fn only_a_severed_target_falls_back_to_the_trace_or_nearest_part() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let mut body = || world.add_mover(&[Shape::Sphere(p2_math::Vector::ZERO, 1.0)], p2_math::Vector::ZERO, [0.0, 0.0, 0.0, 1.0]).unwrap();
    let (root, arm) = (body(), body());
    let names = ["cut".into(), "root".into(), "arm".into()];
    let bodies = [None, Some(root), Some(arm)];
    let mut last = Some((arm, p2_math::Vector::ZERO));
    let target = |last: &mut Option<(BodyId, p2_math::Vector)>, named: Option<&str>| impulse_target(&names, &bodies, &[true, false, false], last, named, || Some(root));
    assert_eq!(target(&mut last, Some("ROOT")), Some(root));
    assert!(last.is_none());
    last = Some((arm, p2_math::Vector::ZERO));
    assert_eq!(target(&mut last, Some("cut")), Some(arm));
    assert_eq!(target(&mut last, Some("cut")), Some(root));
    assert_eq!(target(&mut last, Some("missing")), None);
    assert_eq!(target(&mut last, None), Some(root));
    last = Some((arm, p2_math::Vector::ZERO));
    assert_eq!(target(&mut last, None), Some(arm));
    assert!(last.is_none());
}
