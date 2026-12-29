use super::*;

fn chain() -> (Vec<Mat4>, Leg) {
    let parents = [0, 0, 1, 2];
    let bones = [Vec3::new(0.0, 0.0, 100.0), Vec3::new(0.0, 0.0, 90.0), Vec3::new(5.0, 0.0, 50.0), Vec3::new(0.0, 0.0, 10.0)]
        .map(Mat4::from_translation)
        .to_vec();
    let leg = Leg {
        thigh: 1,
        calf: 2,
        foot: 3,
        thigh_tree: subtree(&parents, Some(1)),
        calf_tree: subtree(&parents, Some(2)),
        foot_tree: subtree(&parents, Some(3)),
    };
    (bones, leg)
}

fn at(bones: &[Mat4], bone: usize) -> Vec3 {
    bones[bone].w_axis.truncate()
}

#[test]
fn a_raised_foot_reaches_its_target_with_the_bones_unchanged_in_length() {
    let (mut bones, leg) = chain();
    let lengths = |bones: &[Mat4]| (at(bones, 1).distance(at(bones, 2)), at(bones, 2).distance(at(bones, 3)));
    let before = lengths(&bones);
    let target = Vec3::new(0.0, 0.0, 22.0);
    solve_leg(&mut bones, &leg, target, Quat::IDENTITY);
    let after = lengths(&bones);
    assert!(at(&bones, 3).distance(target) < 1e-3, "{:?}", at(&bones, 3));
    assert!((before.0 - after.0).abs() < 1e-3 && (before.1 - after.1).abs() < 1e-3);
    assert!(at(&bones, 2).x > 5.0, "the knee bends further the way it bent");
    assert_eq!(at(&bones, 0), Vec3::new(0.0, 0.0, 100.0));
}

#[test]
fn a_target_out_of_reach_straightens_the_leg_toward_it() {
    let (mut bones, leg) = chain();
    let full = at(&bones, 1).distance(at(&bones, 2)) + at(&bones, 2).distance(at(&bones, 3));
    solve_leg(&mut bones, &leg, Vec3::new(0.0, 0.0, -200.0), Quat::IDENTITY);
    let foot = at(&bones, 3);
    assert!((at(&bones, 1).distance(foot) - full).abs() < 0.05, "{foot:?}");
    assert!(foot.x.abs() < 0.5);
}

#[test]
fn the_foot_keeps_its_turn_and_takes_the_tilt() {
    let (mut bones, leg) = chain();
    let tilt = Quat::from_rotation_x(0.2);
    solve_leg(&mut bones, &leg, Vec3::new(0.0, 0.0, 20.0), tilt);
    let (_, rotation, _) = bones[3].to_scale_rotation_translation();
    assert!(rotation.angle_between(tilt) < 1e-3, "{rotation:?}");
}

#[test]
fn offsets_stop_at_the_step_height_and_a_lifted_foot_is_left_alone() {
    assert_eq!(foot_offset(100.0, 0.0, 1.0), STEP);
    assert_eq!(foot_offset(-100.0, 0.0, 1.0), -STEP);
    assert_eq!(foot_offset(10.0, 4.0, 1.0), 6.0);
    assert_eq!(plant(0.0), 1.0);
    assert_eq!(plant(PLANT_NONE + 1.0), 0.0);
    assert_eq!(foot_offset(10.0, 0.0, plant(PLANT_NONE)), 0.0);
}

#[test]
fn a_steep_ground_turns_the_foot_by_at_most_the_limit() {
    let steep = Vec3::new(1.0, 0.0, 0.2).normalize();
    assert!(Vec3::Z.angle_between(limit_tilt(steep, 1.0)) <= MAX_TILT + 1e-4);
    assert_eq!(limit_tilt(steep, 0.0), Vec3::Z);
    assert_eq!(limit_tilt(Vec3::Z, 1.0), Vec3::Z);
}

#[test]
fn a_body_lying_down_is_not_standing() {
    let (standing, _) = chain();
    let rig = Rig { legs: [chain().1, chain().1], sole: Vec3::ZERO, bind_ankles: [Vec3::new(0.0, 0.0, 10.0); 2], bind_hips: [Vec3::new(0.0, 0.0, 90.0); 2] };
    assert!(rig.standing(&standing, Mat4::IDENTITY));
    let lying: Vec<Mat4> = standing.iter().map(|bone| Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2) * *bone).collect();
    assert!(!rig.standing(&lying, Mat4::IDENTITY));
}

#[test]
fn the_correction_settles_back_to_rest() {
    let mut shown = ([10.0, -8.0], [Vec3::new(0.3, 0.0, 1.0).normalize(); 2]);
    for _ in 0..200 {
        shown = ease(shown, REST, 0.25);
    }
    assert!(shown == REST);
}

#[test]
fn a_ragdoll_takes_over_the_correction_without_a_jump_and_loses_it_by_the_end() {
    let from = ([-10.0, -4.0], [Vec3::new(0.2, 0.0, 1.0).normalize(); 2]);
    let first = hand_over(from, 0.0);
    assert!((first.0[0] - from.0[0]).abs() < 1e-5 && first.1[0].distance(from.1[0]) < 1e-5, "{first:?}");
    let next = hand_over(from, 1.0 / 60.0);
    assert!((next.0[0] - from.0[0]).abs() < 0.02 * from.0[0].abs(), "{next:?}");
    assert!(ease(from, REST, 1.0 - (-BLEND_RATE / 60.0f32).exp()).0[0] > next.0[0]);
    assert!(hand_over(from, HAND_OVER) == REST);
    assert!(hand_over(REST, 0.0) == REST && hand_over(REST, 0.2) == REST);
}
