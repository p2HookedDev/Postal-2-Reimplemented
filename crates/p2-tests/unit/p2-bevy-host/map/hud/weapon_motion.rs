use super::*;

#[test]
fn muzzle_lift_peaks_after_the_initial_pull_and_eases_back() {
    let weapon = ObjectId::from_index(1);
    let mut motion = WeaponMotion::default();
    motion.step(0.0, 5, Some((weapon, 400.0)), |_| true);
    let first = motion.offset(weapon).unwrap();
    motion.step(0.025, 5, None, |_| true);
    let next = motion.offset(weapon).unwrap();
    assert!(first.w_axis.z > next.w_axis.z && next.w_axis.z > 2.0);
    assert!(next.transform_vector3(Vec3::NEG_Z).y > first.transform_vector3(Vec3::NEG_Z).y);
}

#[test]
fn recovery_tracks_game_time_and_stops_at_rest() {
    let weapon = ObjectId::from_index(1);
    let after = |rate: u32, shake| {
        let mut motion = WeaponMotion::default();
        motion.step(0.01, 5, Some((weapon, shake)), |_| true);
        for _ in 0..rate / 5 {
            motion.step(1.0 / rate as f32, 5, None, |_| true);
        }
        let at = motion.amount;
        motion.step(0.0, 5, None, |_| true);
        assert_eq!(motion.amount, at);
        motion.step(1.0, 5, None, |_| true);
        assert!(motion.offset(weapon).is_none());
        at
    };
    assert!((after(30, 220.0) - after(165, 220.0)).abs() < 1e-5);
    assert!(after(60, 400.0) > after(60, 220.0) && after(60, 220.0) > after(60, 50.0));
}

#[test]
fn rapid_shots_are_bounded_and_never_transfer_to_a_new_weapon() {
    let (one, two) = (ObjectId::from_index(1), ObjectId::from_index(2));
    let mut motion = WeaponMotion::default();
    for _ in 0..100 {
        motion.step(0.01, 5, Some((one, 50.0)), |_| true);
    }
    assert!(motion.amount > 0.4 && motion.amount <= 1.25);
    assert!(motion.offset(two).is_none());
    motion.step(0.01, 5, Some((two, 100.0)), |_| true);
    assert_eq!(motion.amount, 0.5);
    assert!(motion.offset(one).is_none());
    motion.step(0.01, 5, None, |_| false);
    assert!(motion.offset(two).is_none());
    for (level, shake) in [(0, 50.0), (5, 0.0), (5, f32::NAN)] {
        motion.step(0.01, level, Some((one, shake)), |_| true);
        assert!(motion.offset(one).is_none());
    }
}
