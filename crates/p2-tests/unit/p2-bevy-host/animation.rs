use super::*;

#[path = "animation/mesh_swap.rs"]
mod mesh_swap;

#[test]
fn a_liquid_mover_sits_where_the_pose_puts_its_bone_even_while_the_joint_is_not_written() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = bevy::ecs::world::World::new();
    let actor = ObjectId::from_index(1);
    let section = world.spawn((Visibility::Inherited, GlobalTransform::from_translation(Vec3::new(10.0, 0.0, 0.0)))).id();
    let joint = world.spawn((Transform::default(), SkinJoint { actor, bone: 0 }, ChildOf(section))).id();
    let bone = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
    let mut poses = Poses::default();
    poses.bones.insert(actor, vec![bone]);
    poses.joints.insert(actor, vec![(0, joint)]);
    poses.note(actor, &AnimatedMesh { liquid_parts: Arc::from([Some((9.0, MoverPart::Pelvis))]), ..AnimatedMesh::two_bones() });
    world.insert_resource(poses);
    world.init_resource::<FrameFacts>();
    world.init_resource::<Play>();
    world.init_resource::<LiquidMovers>();
    world.run_system_once(publish_liquid_movers).expect("the movers are published");
    let movers = &world.resource::<LiquidMovers>().0;
    let at = Vector::from(to_bevy(Vec3::new(10.0, 0.0, 0.0) + joint_transform(bone).translation));
    assert_eq!(movers.iter().map(|mover| (mover.at, mover.part)).collect::<Vec<_>>(), vec![(at, MoverPart::Pelvis)]);
}

#[test]
fn the_first_person_body_seen_only_in_mirrors_is_published_unseen_by_its_pelvis_alone() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = bevy::ecs::world::World::new();
    let actor = ObjectId::from_index(1);
    let section = world.spawn((Visibility::Inherited, Mirrored, GlobalTransform::IDENTITY)).id();
    let joints = [0, 1].map(|bone| world.spawn((Transform::default(), SkinJoint { actor, bone }, ChildOf(section))).id());
    let mut poses = Poses::default();
    poses.bones.insert(actor, vec![Mat4::IDENTITY; 2]);
    poses.joints.insert(actor, vec![(0, joints[0]), (1, joints[1])]);
    poses.note(actor, &AnimatedMesh { liquid_parts: Arc::from([Some((9.0, MoverPart::Pelvis)), Some((4.0, MoverPart::Limb))]), ..AnimatedMesh::two_bones() });
    world.insert_resource(poses);
    world.init_resource::<FrameFacts>();
    world.init_resource::<Play>();
    world.init_resource::<LiquidMovers>();
    world.run_system_once(publish_liquid_movers).expect("the movers are published");
    let movers = &world.resource::<LiquidMovers>().0;
    assert_eq!(movers.iter().map(|mover| (mover.part, mover.seen)).collect::<Vec<_>>(), vec![(MoverPart::Pelvis, false)]);
}

#[test]
fn a_skeleton_hidden_by_zone_culling_keeps_its_joints_until_shown_then_takes_the_whole_pose() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<Poses>();
    world.init_resource::<FrameTimes>();
    let actor = ObjectId::from_index(1);
    let model = world.spawn((ActorModel(actor), culled(), Visibility::Hidden)).id();
    let joint = world.spawn((Transform::default(), SkinJoint { actor, bone: 0 })).id();
    let system = world.register_system(pose_joints);

    set_pose(&mut world, actor, 1.0);
    world.run_system(system).expect("the joints are posed");
    assert_eq!(joint_at(&world, joint), Some(joint_transform(posed(1.0)).translation));

    set_pose(&mut world, actor, 2.0);
    world.run_system(system).expect("the joints are posed");
    assert_eq!(joint_at(&world, joint), Some(joint_transform(posed(1.0)).translation));

    world.resource_mut::<Poses>().changed.clear();
    world.entity_mut(model).insert(Visibility::Inherited);
    world.run_system(system).expect("the joints are posed");
    assert_eq!(joint_at(&world, joint), Some(joint_transform(posed(2.0)).translation));
}

#[test]
fn an_actor_the_hud_draws_is_posed_while_its_world_model_is_culled() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<Poses>();
    world.init_resource::<FrameTimes>();
    let actor = ObjectId::from_index(1);
    world.spawn((ActorModel(actor), culled(), Visibility::Hidden));
    let follow = FollowActor { actor, scale: Vector::default(), pre_pivot: Vector::default(), skeletal: None };
    let canvas = world.spawn((follow, CanvasDrawn(0))).id();
    let drawn = world.spawn((Transform::from_xyz(8.0, 0.0, 0.0), SkinJoint { actor, bone: 0 }, ChildOf(canvas))).id();
    let joint = world.spawn((Transform::default(), SkinJoint { actor, bone: 0 })).id();
    let system = world.register_system(pose_joints);

    set_pose(&mut world, actor, 1.0);
    world.run_system(system).expect("the joints are posed");
    set_pose(&mut world, actor, 2.0);
    world.run_system(system).expect("the joints are posed");
    assert_eq!(joint_at(&world, joint), Some(joint_transform(posed(2.0)).translation));
    assert_eq!(joint_at(&world, drawn), Some(Vec3::X * 8.0));
    assert_eq!(world.resource::<Poses>().joints[&actor], [(0, joint)]);
}

fn culled() -> ZoneCulled {
    ZoneCulled { zones: Vec::new(), min: [0.0; 3], max: [0.0; 3], only_from: None }
}

fn posed(x: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, 0.0, 0.0))
}

fn set_pose(world: &mut bevy::ecs::world::World, actor: ObjectId, x: f32) {
    let mut poses = world.resource_mut::<Poses>();
    poses.bones.insert(actor, vec![posed(x)]);
    poses.changed.insert(actor);
}

fn joint_at(world: &bevy::ecs::world::World, joint: Entity) -> Option<Vec3> {
    world.get::<Transform>(joint).map(|placed| placed.translation)
}

#[test]
fn body_bones_push_liquid_by_their_size_and_part() {
    let parts = ["Bip01 Pelvis", "Bip01 Spine2", "Bip01 Head", "Bip01 L Forearm", "bip01 r foot", "Bip01 L Foot", "R Foot", "Bip01 L Finger0", "Bip01 Neck"].map(liquid_mover_part);
    let expected = [
        Some((9.0, MoverPart::Pelvis)),
        Some((8.0, MoverPart::Torso)),
        Some((6.0, MoverPart::Head)),
        Some((3.0, MoverPart::Limb)),
        Some((4.0, MoverPart::Foot(Side::Right))),
        Some((4.0, MoverPart::Foot(Side::Left))),
        Some((4.0, MoverPart::Foot(Side::Right))),
        None,
        None,
    ];
    assert_eq!(parts, expected);
}

#[test]
fn the_drawn_pose_is_the_game_pose_bit_for_bit() {
    let local = [([0.1, 0.2, 0.3, 0.927], [1.0, 2.0, 3.0]), ([0.0, 0.0, 0.383, 0.924], [10.0, 0.0, 0.0]), ([0.5, 0.0, 0.0, 0.866], [0.0, 5.0, 0.0])];
    let parents = [0, 0, 1];
    let scale = |bone: usize| [1.0_f32, 1.5, 0.5][bone];
    let directions = [(1, MeshDirection { axes: [[0.0, 0.6, 0.8], [0.0, -0.8, 0.6], [1.0, 0.0, 0.0]], offset: [1.0, -2.0, 3.0] })];
    let bits = |matrices: &[Mat4]| matrices.iter().map(|m| m.to_cols_array().map(f32::to_bits)).collect::<Vec<_>>();
    let (mut frames, mut drawn) = (Vec::new(), Vec::new());
    scaled_bone_matrices_into(&parents, &local, scale, &directions, &mut frames, &mut drawn);
    let game: Vec<Mat4> = p2_assets::pose::bone_frames(&parents, &local, scale, &directions).iter().map(frame_matrix).collect();
    assert_eq!(bits(&drawn), bits(&game));
    let reference: Vec<Mat4> = p2_assets::pose::bone_frames(&parents, &local, |_| 1.0, &[]).iter().map(frame_matrix).collect();
    assert_eq!(bits(&bone_matrices(&parents, &local)), bits(&reference));
}

#[test]
fn a_bone_scaled_to_nothing_gives_a_finite_joint() {
    let matrix = Mat4::from_scale_rotation_translation(Vec3::ZERO, Quat::from_rotation_z(0.7), Vec3::new(1.0, 2.0, 3.0));
    assert!(!unreal_to_bevy(matrix).rotation.is_finite(), "glam no longer makes NaN here");
    let joint = joint_transform(matrix);
    assert!(joint.rotation.is_finite() && joint.scale == Vec3::ZERO && joint.translation.is_finite(), "{joint:?}");
    let attached = attachment_frame(Mat4::IDENTITY, matrix, [0.0; 3].into(), [0; 3].into());
    assert!(attached.is_finite(), "{attached}");
}

const ATTACHED_AT: [f32; 3] = [2.0, -5.0, -3.0];
const QUARTER: i32 = 16384;

fn stretched_body(scale: [f32; 3]) -> Mat4 {
    unreal_mesh_matrix([10.0, 0.0, 0.0].into(), Mat4::IDENTITY, scale.into(), Vector::ZERO, [1.0; 3].into(), Vector::ZERO, [0, QUARTER, 0].into())
}

fn check_attached(frame: Mat4, location: [f32; 3], forward: [f32; 3], right: [f32; 3]) {
    let [forward, right] = [forward, right].map(Vec3::from_array);
    let expected = Mat4::from_cols(forward.extend(0.0), right.extend(0.0), forward.cross(right).extend(0.0), Vec3::from_array(location).extend(1.0));
    assert!(frame.abs_diff_eq(expected, 0.01), "{frame} expected {expected}");
}

#[test]
fn an_attachment_offset_is_stretched_mirrored_and_turned_with_the_bone_but_the_attachment_is_only_turned() {
    let still = Quat::IDENTITY;
    let turned = Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2);
    for (scale, bone, yaw, location, forward, right) in [
        ([2.0, 2.0, 2.0], still, QUARTER, [20.0, 10.0, -6.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        ([2.0, 1.0, 3.0], still, QUARTER / 2, [15.0, 10.0, -9.0], [-0.4472, 0.8944, 0.0], [-0.8944, -0.4472, 0.0]),
        ([-2.0, 2.0, 2.0], still, 0, [20.0, -10.0, -6.0], [0.0, -1.0, 0.0], [-1.0, 0.0, 0.0]),
        ([2.0, -2.0, 2.0], still, 0, [0.0, 10.0, -6.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ([2.0, 1.0, 3.0], turned, 0, [12.0, -4.0, -9.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ] {
        let bone = Mat4::from_rotation_translation(bone, Vec3::new(3.0, 0.0, 0.0));
        check_attached(attachment_frame(stretched_body(scale), bone, ATTACHED_AT.into(), [0, yaw, 0].into()), location, forward, right);
    }
    let collapsed = Mat4::from_scale_rotation_translation(Vec3::ZERO, still, Vec3::new(3.0, 0.0, 0.0));
    let frame = attachment_frame(stretched_body([2.0, 1.0, 3.0]), collapsed, ATTACHED_AT.into(), [0; 3].into());
    assert!(frame.is_finite() && frame.w_axis.truncate().abs_diff_eq(Vec3::new(10.0, 6.0, 0.0), 0.01), "{frame}");
}

#[test]
fn a_socket_places_its_attachment_by_its_own_frame_on_the_stretched_bone() {
    let coords = [[1.0, 2.0, 3.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let mut item = AnimatedMesh::two_bones();
    Arc::make_mut(&mut item.mesh).attach_aliases = vec![p2_assets::AttachAlias { alias: 0, bone: 1, coords }];
    let mut pose = CanvasPose::new(&item.with_aliases(|name| ["Socket", "B1"][name].to_owned()));
    pose.bones = vec![Mat4::IDENTITY, Mat4::from_translation(Vec3::new(3.0, 0.0, 0.0))];
    for (bone, location, forward, right) in [
        ("socket", [6.0, 18.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        ("b1", [15.0, 10.0, -9.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
    ] {
        let attachment = crate::actors::BoneAttachment {
            base: ObjectId::from_index(1),
            bone: bone.into(),
            bone_id: p2_unreal::NameId::NONE,
            relative_location: ATTACHED_AT.into(),
            relative_rotation: [0, QUARTER, 0].into(),
        };
        check_attached(pose.child_frame(stretched_body([2.0, 1.0, 3.0]), &attachment).unwrap(), location, forward, right);
    }
}

#[test]
fn blending_reaches_only_the_marked_bones() {
    let base = vec![([0.0, 0.0, 0.0, 1.0], [0.0; 3]); 2];
    let over = vec![([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0]); 2];
    let mut blended = base.clone();
    p2_assets::pose::blend_local(&mut blended, &over, 0.5, &[false, true]);
    assert_eq!(blended[0], base[0]);
    assert_eq!(blended[1].1, [5.0, 0.0, 0.0]);
}

impl AnimatedMesh {
    pub(crate) fn two_bones() -> Self {
        use p2_assets::Bone;
        let bone = |parent, position| Bone { name: 0, parent, num_children: 0, orientation: [0.0, 0.0, 0.0, 1.0], position };
        let mesh = SkeletalMesh {
            materials: Vec::new(),
            scale: Vector::new(1.0, 1.0, 1.0),
            origin: Vector::ZERO,
            rot_origin: Rotator::ZERO,
            positions: Vec::new(),
            influences: Vec::new(),
            influence_starts: Vec::new(),
            wedges: Vec::new(),
            indices: Vec::new(),
            sections: Vec::new(),
            bones: vec![bone(0, [0.0; 3]), bone(0, [10.0, 0.0, 0.0])],
            default_animation: 0,
            attach_aliases: Vec::new(),
        };
        let walk = MeshAnimation { version: 0, bones: Vec::new(), sequences: Vec::new() };
        Self::new(Vec::new(), Arc::new(mesh), Arc::new(walk), 0, |i| format!("b{i}"), |i| format!("b{i}"))
    }
}

#[test]
fn an_actor_without_animation_stands_in_its_reference_pose() {
    let mut item = AnimatedMesh::two_bones();
    let actor = ObjectId::from_index(1);
    item.actor = Some(actor);
    let mut world = PlayWorld::with_actors([]);
    world.read_pose(actor, None);
    let mut times = Vec::new();
    let work = pose_work(&item, &world, &mut times);
    let bones = pose_mesh(&mut item, &work, &times, 1.0).expect("the first frame poses");
    assert!(bones[1].abs_diff_eq(item.inverse_bind[1].inverse(), 1e-5), "{}", bones[1]);
    assert!(pose_mesh(&mut item, &work, &times, 2.0).is_none(), "an unchanged pose is not posed again");
}
