use super::*;

#[test]
fn the_nearest_joint_within_reach_names_the_limb() {
    let joints = [
        Vector::new(0.0, -15.0, 50.0),
        Vector::new(5.0, -18.0, 30.0),
        Vector::new(0.0, 15.0, 50.0),
        Vector::new(5.0, 18.0, 30.0),
        Vector::new(0.0, -8.0, 0.0),
        Vector::new(2.0, -8.0, -35.0),
        Vector::new(0.0, 8.0, 0.0),
        Vector::new(2.0, 8.0, -35.0),
    ];
    assert_eq!(wounded_limb(Vector::new(0.0, 28.0, 32.0), &joints, 28.0), Some(Wound::Arm));
    assert_eq!(wounded_limb(Vector::new(0.0, -28.0, -30.0), &joints, 28.0), Some(Wound::Leg));
    assert_eq!(wounded_limb(Vector::new(28.0, 0.0, 70.0), &joints, 28.0), None);
    assert_eq!(wounded_limb(Vector::new(0.0, 28.0, 32.0), &[], 28.0), None);
}

#[test]
fn low_health_is_retails_crawl_share() {
    assert!(low_health(40.0, 100.0) && low_health(1.0, 100.0));
    assert!(!low_health(41.0, 100.0) && !low_health(0.0, 100.0));
}

#[test]
fn a_pistol_bullet_near_a_limb_disarms_or_fells() {
    let (arm, leg) = (|| Some(Wound::Arm), || Some(Wound::Leg));
    let (armed, may_fall) = (true, true);
    assert_eq!(reaction(18, arm, armed, !may_fall), Some(Reaction::Disarm));
    assert_eq!(reaction(25, leg, !armed, may_fall), Some(Reaction::Fall));
    assert_eq!(reaction(11, arm, armed, may_fall), None, "a shotgun pellet");
    assert_eq!(reaction(18, arm, !armed, may_fall), None, "unarmed");
    assert_eq!(reaction(18, leg, armed, !may_fall), None, "healthy or already down");
    assert_eq!(reaction(18, || None, armed, may_fall), None);
    assert_eq!(reaction(8, || -> Option<Wound> { unreachable!("joints read for a weak hit") }, armed, may_fall), None);
}

#[test]
fn a_bleed_ticks_once_a_period_then_stops() {
    let mut bleed = Bleed::new(ObjectId(1), Vector::ZERO);
    let ticks = (0..40).filter(|_| bleed.due(0.25)).count();
    assert_eq!(ticks, usize::from(BLEED_TICKS));
    let mut slow = Bleed::new(ObjectId(1), Vector::ZERO);
    assert!(!slow.due(0.5) && slow.due(0.5) && !slow.due(0.75) && slow.due(0.25));
}

#[test]
fn standing_in_a_puddle_needs_its_radius_and_floor() {
    let puddle = Vector::new(0.0, 0.0, 0.0);
    assert!(stands_in(Vector::new(20.0, 0.0, 2.0), puddle, 30.0));
    assert!(!stands_in(Vector::new(31.0, 0.0, 2.0), puddle, 30.0));
    assert!(!stands_in(Vector::new(0.0, 0.0, 60.0), puddle, 30.0));
}
