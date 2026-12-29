use super::*;

#[test]
fn the_game_keeps_the_first_pose_and_reads_it_before_the_drawn_one() {
    let actor = ObjectId::from_index(1);
    let (animated, corrected) = (Mat4::from_translation(Vec3::Z), Mat4::from_translation(Vec3::X));
    let mut kept = FxHashMap::default();
    assert_eq!(told_bone(&kept, actor, 0, corrected), corrected);
    keep_for_game(&mut kept, actor, &[animated]);
    assert_eq!(keep_for_game(&mut kept, actor, &[corrected]), &[animated]);
    assert_eq!(told_bone(&kept, actor, 0, corrected), animated);
    assert_eq!(told_bone(&kept, actor, 5, corrected), corrected);
}

#[test]
fn a_turn_moves_only_the_marked_bones() {
    let mut bones = [Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0)].map(Mat4::from_translation);
    turn_about(&mut bones, &[false, true], Vec3::ZERO, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
    assert_eq!(bones[0], Mat4::IDENTITY);
    assert!(bones[1].w_axis.truncate().distance(Vec3::new(0.0, -10.0, 0.0)) < 1e-4, "{}", bones[1]);
}

#[test]
fn a_restart_forgets_the_people_and_a_drop_marks_them_for_the_step() {
    let (one, two) = (ObjectId::from_index(1), ObjectId::from_index(2));
    let mut layer = Layer::<()>::default();
    layer.people.insert(one, ());
    assert!(!layer.restarted(0));
    assert!(layer.restarted(1));
    assert!(layer.people.is_empty());
    layer.people.insert(two, ());
    let mut poses = Poses::default();
    layer.drop_all(&mut poses);
    assert!(layer.people.is_empty());
    assert!(poses.relayer.contains(&two) && !poses.relayer.contains(&one));
}
