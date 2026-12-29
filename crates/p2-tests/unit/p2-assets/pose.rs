use super::*;

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
}

#[test]
fn child_follows_turned_root() {
    let half = std::f32::consts::FRAC_PI_4;
    let turn = [0.0, 0.0, half.sin(), half.cos()];
    let frames = bone_frames(&[0, 0], &[(turn, [0.0; 3]), ([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0])], |_| 1.0, &[]);
    assert!(close(frames[1].origin, [0.0, 10.0, 0.0]), "{:?}", frames[1]);
    assert!(close(frames[1].axes[0], [0.0, 1.0, 0.0]));
}

#[test]
fn turn_of_identity_is_the_rotator_matrix() {
    let turn = [3000, -12000, 7000];
    let turned = Frame::from_quat(turn_local([0.0, 0.0, 0.0, 1.0], turn), 1.0, [0.0; 3]);
    for (axis, expected) in turned.axes.iter().zip(Frame::from_rotator(turn).axes) {
        assert!(close(*axis, expected), "{turned:?}");
    }
}

#[test]
fn turned_bones_move_as_the_engine_turns_them() {
    let identity = [0.0, 0.0, 0.0, 1.0];
    let quarter = [0, 16384, 0];
    let frames = bone_frames(&[0, 0], &[(turn_local(identity, quarter), [0.0; 3]), (identity, [10.0, 0.0, 0.0])], |_| 1.0, &[]);
    assert!(close(frames[1].origin, [0.0, 10.0, 0.0]), "{:?}", frames[1]);
    let frames = bone_frames(&[0, 0], &[(identity, [0.0; 3]), (turn_local(identity, quarter), [10.0, 0.0, 0.0])], |_| 1.0, &[]);
    assert!(close(frames[1].origin, [10.0, 0.0, 0.0]), "{:?}", frames[1]);
    assert!(close(frames[1].axes[0], [0.0, -1.0, 0.0]), "{:?}", frames[1]);
}

#[test]
fn half_turn_angles_keep_the_old_bits() {
    for u in [i32::MIN, i32::MAX, -65536, 65535, 65536].into_iter().chain((-140_000..=140_000).step_by(37)) {
        assert_eq!((p2_math::radians(u) / 2.0).to_bits(), (u as f32 * std::f32::consts::PI / 65536.0).to_bits(), "{u}");
    }
}

#[test]
fn bone_controls_turn_and_shift_the_local_bone() {
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    let bone = ([0.0, 0.0, 0.0, 1.0], [1.0, 2.0, 3.0]);
    let control = |turn_alpha: f32, shift_alpha: f32| controlled(bone, [0, 16384, 0], turn_alpha, [4.0, 0.0, -2.0], shift_alpha);
    let quarter = std::f32::consts::FRAC_PI_4;
    let eighth = std::f32::consts::FRAC_PI_8;
    let full = control(1.0, 0.0);
    assert!(near(full.0, [0.0, 0.0, quarter.sin(), quarter.cos()]), "{full:?}");
    assert_eq!(full.1, bone.1);
    let half = control(0.5, 0.0);
    assert!(near(half.0, [0.0, 0.0, eighth.sin(), eighth.cos()]), "{half:?}");
    assert_eq!(control(0.0, 0.5), (bone.0, [3.0, 2.0, 2.0]));
    assert_eq!(control(0.0, 0.0), bone);
}

#[test]
fn a_direction_gives_the_bone_its_world_turn_and_the_children_follow() {
    let world = mesh_to_world(Vector::new(50.0, 0.0, 0.0), Rotator::new(0, 16384, 0), Vector::new(1.0, 1.0, 1.0), Vector::ZERO, Vector::new(2.0, 2.0, 2.0), Vector::ZERO, Rotator::ZERO);
    let turn = [2000, -8192, 0];
    let identity = [0.0, 0.0, 0.0, 1.0];
    let local = [(identity, [0.0; 3]), (turn_local(identity, [0, 5000, 0]), [10.0, 0.0, 0.0]), (identity, [5.0, 0.0, 0.0])];
    let plain = bone_frames(&[0, 0, 1], &local, |_| 1.0, &[]);
    let frames = bone_frames(&[0, 0, 1], &local, |_| 1.0, &[(1, mesh_direction(&world, turn, [0.0, 0.0, 3.0], 1.0))]);
    let placed = world.then(&frames[1]);
    for (axis, expected) in placed.axes.iter().zip(Frame::from_rotator(turn).axes) {
        assert!(close(axis.map(|c| c / 2.0), expected), "{placed:?}");
    }
    let unmoved = world.then(&plain[1]).origin;
    assert!(close(placed.origin, [unmoved[0], unmoved[1], unmoved[2] + 3.0]), "{placed:?}");
    assert!(close(frames[2].origin, frames[1].transform_point([5.0, 0.0, 0.0])), "{:?}", frames[2]);
    for (axis, parent) in frames[2].axes.iter().zip(frames[1].axes) {
        assert!(close(*axis, parent), "{:?}", frames[2]);
    }
    let rooted = bone_frames(&[0, 0, 1], &local, |_| 1.0, &[(0, mesh_direction(&world, turn, [0.0; 3], 1.0))]);
    assert_eq!(rooted, plain);
}

#[test]
fn mesh_to_world_turns_and_moves() {
    let frame = mesh_to_world(Vector::new(100.0, 0.0, 0.0), Rotator::new(0, 16384, 0), Vector::new(1.0, 1.0, 1.0), Vector::new(0.0, 0.0, 5.0), Vector::new(2.0, 2.0, 2.0), Vector::ZERO, Rotator::ZERO);
    assert!(close(frame.transform_point([1.0, 0.0, 0.0]), [100.0, 2.0, 5.0]), "{:?}", frame.transform_point([1.0, 0.0, 0.0]));
}

#[test]
fn inverse_undoes_the_frame() {
    let frame = mesh_to_world(Vector::new(100.0, -20.0, 7.0), Rotator::new(3000, 16384, -2000), Vector::new(1.5, 1.5, 1.5), Vector::new(0.0, 0.0, 5.0), Vector::new(2.0, 2.0, 2.0), Vector::new(1.0, 2.0, 3.0), Rotator::new(0, 100, 0));
    let back = frame.inverse().unwrap().then(&frame);
    for (axis, unit) in back.axes.iter().zip(Frame::IDENTITY.axes) {
        assert!(close(*axis, unit), "{back:?}");
    }
    assert!(close(back.origin, [0.0; 3]), "{back:?}");
}

#[test]
fn a_tween_goes_from_the_kept_pose_to_the_target() {
    let from = [([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])];
    let target = ([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0]);
    for (weight, x) in [(0.0, 0.0), (0.25, 2.5), (1.0, 10.0)] {
        let mut pose = [target];
        tween_pose(&from, &mut pose, weight);
        assert!((pose[0].1[0] - x).abs() < 1e-4, "weight {weight}: {}", pose[0].1[0]);
    }
}

#[test]
fn a_tween_from_another_mesh_changes_nothing() {
    let target = ([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0]);
    let mut pose = [target];
    tween_pose(&[target, target], &mut pose, 0.0);
    assert_eq!(pose[0], target);
}

#[test]
fn a_later_channel_keeps_untracked_bones_and_blends_from_its_blend_bone() {
    let identity = [0.0, 0.0, 0.0, 1.0];
    let half = std::f32::consts::FRAC_PI_4;
    let turned = [0.0, 0.0, half.sin(), half.cos()];
    let bind = vec![(identity, [0.0; 3]); 4];
    let parents = [0, 0, 1, 1];
    let base_sample = vec![(identity, [1.0, 0.0, 0.0]), (turned, [2.0, 0.0, 0.0]), (identity, [3.0, 0.0, 0.0]), (identity, [4.0, 0.0, 0.0])];
    let over_sample = vec![(turned, [9.0, 0.0, 0.0]), (turned, [9.0, 0.0, 0.0]), (turned, [10.0, 0.0, 0.0]), bind[3]];
    let tracks = [Some(0), Some(1), Some(2), None];
    let kept = vec![(identity, [0.0, 6.0, 0.0]); 4];
    let bones = subtree(&parents, Some(1));

    let mut old = base_sample.clone();
    let mut over = over_sample.clone();
    tween_pose(&kept, &mut over, 0.25);
    for ((over, under), track) in over.iter_mut().zip(&old).zip(&tracks) {
        if track.is_none() {
            *over = *under;
        }
    }
    blend_local(&mut old, &over, 0.5, &bones);

    let (mut local, mut posed) = (bind, base_sample.clone());
    lay_channel(&mut local, &mut posed, ChannelLayer { tracks: &tracks, tween: None, blend: None });
    posed.clone_from(&over_sample);
    lay_channel(&mut local, &mut posed, ChannelLayer { tracks: &tracks, tween: Some((&kept[..], 0.25)), blend: Some((0.5, &bones[..])) });
    assert_eq!(local, old);
    assert_eq!(local[0], base_sample[0], "outside the blend bone's subtree");
    assert_eq!(local[3], base_sample[3], "a bone the later channel has no track for");
    assert!((local[2].1[0] - 2.75).abs() < 1e-4 && (local[2].1[1] - 2.25).abs() < 1e-4, "{:?}", local[2]);
}

#[test]
fn a_later_channel_without_a_base_blends_over_the_bind_pose() {
    let identity = [0.0, 0.0, 0.0, 1.0];
    let bind = vec![(identity, [0.0; 3]); 2];
    let (mut local, mut posed) = (bind.clone(), vec![(identity, [8.0, 0.0, 0.0]); 2]);
    lay_channel(&mut local, &mut posed, ChannelLayer { tracks: &[Some(0), Some(1)], tween: None, blend: Some((0.25, &[false, true][..])) });
    assert_eq!(local[0], bind[0]);
    assert_eq!(local[1].1, [2.0, 0.0, 0.0]);
}

#[test]
fn blending_half_way() {
    assert_eq!(channel_weight(0.8, -0.1, 0.5), 0.0);
    assert_eq!(channel_weight(0.8, 0.25, 0.5), 0.4);
    assert_eq!(channel_weight(0.8, 0.5, 0.5), 0.8);
    assert_eq!(channel_weight(0.8, -0.1, 0.0), 0.8);

    let mut base = vec![([0.0, 0.0, 0.0, 1.0], [0.0; 3])];
    let half = std::f32::consts::FRAC_PI_4;
    blend_local(&mut base, &[([0.0, 0.0, half.sin(), half.cos()], [10.0, 0.0, 0.0])], 0.5, &[true]);
    let quarter = std::f32::consts::FRAC_PI_8;
    assert!((base[0].0[2] - quarter.sin()).abs() < 1e-4 && (base[0].1[0] - 5.0).abs() < 1e-4);
}
