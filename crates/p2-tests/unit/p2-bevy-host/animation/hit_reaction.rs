use super::*;

fn run(spring: &mut Spring, seconds: f32, strength: f32) {
    for _ in 0..(seconds * 60.0).round() as u32 {
        spring.step(1.0 / 60.0, strength);
    }
}

#[test]
fn pellets_group_by_victim_in_one_tick_and_stop_on_death() {
    use p2_math::Vector;
    let hit = PersonHit { person: ObjectId::from_index(1), at: Vector::ZERO, momentum: Vector::new(1.0, 0.0, 0.0), damage: 2.0, alive: true, headshot: false };
    let other = PersonHit { person: ObjectId::from_index(2), ..hit };
    let mut batch = Vec::new();
    group_hits(&[hit, other, PersonHit { at: Vector::new(4.0, 0.0, 0.0), damage: 6.0, ..hit }], &mut batch);
    assert_eq!(batch.len(), 2);
    assert_eq!((batch[0].at.x, batch[0].momentum.x), (3.0, 2.0));
    group_hits(&[hit, PersonHit { alive: false, ..hit }], &mut batch);
    assert!(!batch[0].alive);
    group_hits(&[], &mut batch);
    assert!(batch.is_empty());
}

#[test]
fn a_cut_branch_transfers_the_kick_to_the_remaining_joint() {
    let gone = Mat4::from_scale(Vec3::splat(0.001));
    let pose = [Mat4::IDENTITY, Mat4::IDENTITY, gone, gone];
    assert_eq!(visible_parent(3, &[0, 0, 1, 2], &pose), Some(1));
    assert_eq!(visible_parent(3, &[0, 0, 3, 2], &pose), None);
}

#[test]
fn a_kick_turns_the_bone_a_few_degrees_and_settles_within_half_a_second() {
    let mut spring = Spring::default();
    spring.kick(Vec3::X * KICK, 1.0);
    run(&mut spring, 0.07, 1.0);
    let peak = spring.shown(1.0).x;
    assert!(peak > 0.08 && peak < 0.15, "{spring:?}");
    run(&mut spring, 0.43, 1.0);
    assert!(spring.angle.length() < 0.01, "{spring:?}");
    run(&mut spring, 0.3, 1.0);
    assert!(spring.settled(), "{spring:?}");
}

#[test]
fn the_return_passes_rest_at_most_once_and_only_a_little() {
    let mut spring = Spring::default();
    spring.kick(Vec3::X * KICK, 1.0);
    let (mut lowest, mut peak, mut back) = (0.0f32, 0.0f32, 0.0f32);
    for _ in 0..120 {
        spring.step(1.0 / 120.0, 1.0);
        let now = spring.angle.x;
        if lowest < 0.0 {
            back = back.max(now);
        }
        (lowest, peak) = (lowest.min(now), peak.max(now));
    }
    assert!(-lowest < 0.05 * peak, "{lowest} {peak}");
    assert!(back < 0.002 * peak, "{back} {peak}");
}

#[test]
fn hits_add_up_and_the_drawn_turn_stays_below_the_limit() {
    let strength = 1.0;
    let mut spring = Spring::default();
    let mut single = Spring::default();
    single.kick(Vec3::Y * KICK * strength, strength);
    run(&mut single, 0.05, strength);
    for _ in 0..30 {
        spring.kick(Vec3::Y * KICK * strength, strength);
        assert!(spring.speed.length() <= 2.0 * KICK * strength + 1e-4);
        spring.step(1.0 / 120.0, strength);
        assert!(spring.shown(strength).length() < MAX_ANGLE * strength, "{spring:?}");
    }
    assert!(spring.angle.y > single.angle.y, "{spring:?} {single:?}");
    let half = Spring { angle: Vec3::Y * MAX_ANGLE, speed: Vec3::ZERO };
    assert!(half.shown(0.5).length() < MAX_ANGLE * 0.5);
    let small = Spring { angle: Vec3::Y * 0.01, speed: Vec3::ZERO };
    assert!((small.shown(1.0).y - 0.01).abs() < 1e-4);
}

#[test]
fn the_chain_climbs_the_spine_and_never_turns_the_pelvis_or_a_leg() {
    let parents = [0, 0, 1, 2, 3, 4, 1, 6, 7];
    let feet = [8];
    assert_eq!(bone_chain(&parents, &feet, 5), vec![(5, 1.0), (4, FALLOFF), (3, FALLOFF * FALLOFF), (2, FALLOFF * FALLOFF * FALLOFF)]);
    assert_eq!(bone_chain(&parents, &feet, 3), vec![(3, 1.0), (2, FALLOFF)]);
    assert!(bone_chain(&parents, &feet, 7).is_empty());
    assert!(bone_chain(&parents, &feet, 1).is_empty());
}

#[test]
fn a_mirrored_mesh_turns_the_way_the_world_does() {
    let place = Mat4::from_rotation_z(0.7) * Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0));
    let (axis, point) = (Vec3::new(0.3, 0.5, 0.8).normalize(), Vec3::new(4.0, 1.0, 2.0));
    let in_world = Quat::from_axis_angle(axis, 0.3) * place.transform_point3(point);
    let in_mesh = place.transform_point3(Quat::from_axis_angle(mesh_axis(place, axis), 0.3) * point);
    assert!(in_world.distance(in_mesh) < 1e-4, "{in_world} {in_mesh}");
}

#[test]
fn no_time_no_change() {
    let mut spring = Spring { angle: Vec3::new(0.1, 0.0, 0.0), speed: Vec3::new(0.0, 2.0, 0.0) };
    let before = spring;
    spring.step(0.0, 1.0);
    assert_eq!(spring, before);
}

#[test]
fn a_turn_moves_the_children_about_the_bone_and_leaves_its_parent() {
    let parents = [0, 0, 1];
    let mut bones = [Vec3::ZERO, Vec3::new(0.0, 0.0, 50.0), Vec3::new(0.0, 0.0, 80.0)].map(Mat4::from_translation);
    let spring = Spring { angle: Vec3::X * std::f32::consts::FRAC_PI_2, speed: Vec3::ZERO };
    turn_bones(&mut bones, &[Bone { index: 1, tree: subtree(&parents, Some(1)), share: 1.0, spring }], 1000.0);
    assert_eq!(bones[0], Mat4::IDENTITY);
    assert!(bones[1].w_axis.truncate().distance(Vec3::new(0.0, 0.0, 50.0)) < 1e-4);
    assert!(bones[2].w_axis.truncate().distance(Vec3::new(0.0, -30.0, 50.0)) < 1e-3, "{}", bones[2]);
}
