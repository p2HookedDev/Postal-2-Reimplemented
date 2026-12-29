use super::*;

#[test]
fn attached_actors_follow_the_base() {
    assert_eq!(attached_turn([0, 3, 0].into(), [0, 16387, 0].into()), [0, 16384, 0]);
    assert_eq!(attached_turn([0, 0, 0].into(), [0, -4, 0].into()), [0, 0xfffc, 0]);
    let kept = carried_motion([10.0, 0.0, 0.0].into(), [0, 500, 0].into(), [0, 500, 0].into(), [100.0, 0.0, 0.0].into());
    assert!(kept[0] == 10.0 && kept[1] == 0.0 && kept[2] == 0.0, "{kept:?}");
    let swung = carried_motion([10.0, 0.0, 0.0].into(), [0, 0, 0].into(), [0, 16384, 0].into(), [100.0, 0.0, 0.0].into());
    assert!((swung[0] + 90.0).abs() < 1e-3 && (swung[1] - 100.0).abs() < 1e-3 && swung[2].abs() < 1e-3, "{swung:?}");
}

#[test]
fn set_physics_mode_table() {
    let based: Vec<EPhysics> = (0..=14).filter_map(EPhysics::from_byte).filter(|&p| keeps_base(p)).collect();
    assert_eq!(based, [EPhysics::None, EPhysics::Walking, EPhysics::Rotating, EPhysics::Spider, EPhysics::RootMotion]);
    let stopped: Vec<EPhysics> = (0..=14).filter_map(EPhysics::from_byte).filter(|&p| stops(p)).collect();
    assert_eq!(stopped, [EPhysics::None, EPhysics::Rotating]);
}

#[test]
fn fixed_turn_takes_the_short_way() {
    assert_eq!(fixed_turn(0, 1000, 300, Toward::Desired, false), 300);
    assert_eq!(fixed_turn(0, 65000, 300, Toward::Desired, false), 65236);
    assert_eq!(fixed_turn(100, 120, 300, Toward::Desired, false), 120);
    assert_eq!(fixed_turn(65500, 100, 300, Toward::Desired, false), 100);
    assert_eq!(fixed_turn(65500, 1000, 300, Toward::Desired, false), 264);
    assert_eq!(fixed_turn(10, 5000, 300, Toward::Spin, false), 10);
    assert_eq!(fixed_turn(65400, 0, 300, Toward::Spin, true), 164);
}

#[test]
fn corner_slides_along_the_crease() {
    let wall = two_wall_adjust([1.0, 0.0, 0.0].into(), [10.0, 10.0, 0.0].into(), [0.0, -1.0, 0.0].into(), [-0.7, -0.7, 0.0].into(), 0.5);
    assert!((wall[0] - 5.0).abs() < 1e-4 && wall[1].abs() < 1e-4);
}

#[test]
fn a_wide_corner_slides_along_the_new_wall_unless_that_turns_back() {
    let slide = two_wall_adjust([1.0, 0.0, 0.0].into(), [10.0, 10.0, 0.0].into(), [0.0, -1.0, 0.0].into(), [0.6, -0.8, 0.0].into(), 0.5);
    assert!((slide[0] - 5.0).abs() < 1e-4 && slide[1].abs() < 1e-4 && slide[2].abs() < 1e-4, "{slide:?}");
    let back = two_wall_adjust([-1.0, 0.0, 0.0].into(), [10.0, 10.0, 0.0].into(), [0.0, -1.0, 0.0].into(), [0.6, -0.8, 0.0].into(), 0.5);
    assert_eq!(back, Vector::ZERO);
}
