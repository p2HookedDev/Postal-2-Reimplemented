use super::*;
use p2_assets::pose::turn_local;

fn key(frame: f32, location: f32, bone_scale: f32, animation: u32) -> PoseKey {
    turned_key(frame, location, bone_scale, animation, &[])
}

fn turned_key(frame: f32, location: f32, bone_scale: f32, animation: u32, controls: &[BoneControl]) -> PoseKey {
    let mut channel = AnimChannel::default();
    channel.sequence = NameId(1);
    channel.frame = frame;
    let placement = Placement { location: [location, 0.0, 0.0].into(), rotation: Rotator::default(), scale: [1.0; 3].into(), pre_pivot: Vector::default() };
    PoseKey::new(ObjectId(7), &[(&channel, Some(ObjectId(animation)))], [(NameId(2), bone_scale)], controls, [], placement)
}

#[test]
fn pose_key_matches_as_it_compares() {
    let mut channel = AnimChannel::default();
    channel.sequence = NameId(1);
    let placement = Placement { location: [10.0, 0.0, 0.0].into(), rotation: Rotator::default(), scale: [1.0; 3].into(), pre_pivot: Vector::default() };
    let kept = key(0.0, 10.0, 1.0, 8);
    assert!(kept.matches(ObjectId(7), &[(&channel, Some(ObjectId(8)))], [(NameId(2), 1.0)], [], [], placement));
    assert!(!kept.matches(ObjectId(7), &[(&channel, Some(ObjectId(8)))], [(NameId(2), 2.0)], [], [], placement));
    assert!(!kept.matches(ObjectId(7), &[(&channel, Some(ObjectId(9)))], [(NameId(2), 1.0)], [], [], placement));
    assert!(!kept.matches(ObjectId(7), &[], [(NameId(2), 1.0)], [], [], placement));
}

#[test]
fn pose_key_follows_bone_controls() {
    let turn = |yaw: i32| [BoneControl { bone: NameId(3), rotation: Rotator::from([0, yaw, 0]), space: 0, rotation_alpha: 1.0, location: Vector::ZERO, location_alpha: 0.0 }];
    assert_ne!(key(0.5, 10.0, 1.0, 8), turned_key(0.5, 10.0, 1.0, 8, &turn(-1200)));
    assert_ne!(turned_key(0.5, 10.0, 1.0, 8, &turn(-1200)), turned_key(0.5, 10.0, 1.0, 8, &turn(-1300)));
    assert_eq!(turned_key(0.5, 10.0, 1.0, 8, &turn(-1200)), turned_key(0.5, 10.0, 1.0, 8, &turn(-1200)));
}

#[test]
fn a_turn_changes_the_pose() {
    let identity = [0.0, 0.0, 0.0, 1.0];
    let local = [(identity, [0.0; 3]), (identity, [10.0, 0.0, 0.0]), (identity, [5.0, 0.0, 0.0])];
    let plain = bone_frames(&[0, 0, 1], &local, |_| 1.0, &[]);
    let mut turned_local = local;
    turned_local[1].0 = turn_local(identity, [0, -1200, 0]);
    let turned = bone_frames(&[0, 0, 1], &turned_local, |_| 1.0, &[]);
    assert_eq!(plain[0], turned[0]);
    assert_eq!(plain[1].origin, turned[1].origin);
    assert_ne!(plain[2].origin, turned[2].origin);
}

#[test]
fn pose_key_matches_only_the_same_inputs() {
    assert_eq!(key(0.5, 10.0, 1.0, 8), key(0.5, 10.0, 1.0, 8));
    assert_ne!(key(0.5, 10.0, 1.0, 8), key(0.25, 10.0, 1.0, 8));
    assert_ne!(key(0.5, 10.0, 1.0, 8), key(0.5, 11.0, 1.0, 8));
    assert_ne!(key(0.5, 10.0, 1.0, 8), key(0.5, 10.0, 2.0, 8));
    assert_ne!(key(0.5, 10.0, 1.0, 8), key(0.5, 10.0, 1.0, 9));
    assert_ne!(key(0.0, 10.0, 1.0, 8), key(-0.0, 10.0, 1.0, 8));
    assert_eq!(key(f32::NAN, 10.0, 1.0, 8), key(f32::NAN, 10.0, 1.0, 8));
}
