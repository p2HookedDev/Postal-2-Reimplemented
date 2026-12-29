use super::*;

#[test]
fn a_tween_runs_while_the_frame_is_negative() {
    let from: Arc<[LocalBone]> = Arc::new([([0.0, 0.0, 0.0, 1.0], [0.0; 3])]);
    let mut channel = AnimChannel { frame: -0.2, ..AnimChannel::default() };
    channel.begin_tween(Some(from));
    assert_eq!(channel.tween().map(|(_, weight)| weight), Some(0.0));
    channel.frame = -0.05;
    assert_eq!(channel.tween().map(|(_, weight)| weight), Some(0.75));
    channel.frame = 0.0;
    assert!(channel.tween().is_none());
}

#[test]
fn a_start_without_a_tween_keeps_no_pose() {
    let from: Arc<[LocalBone]> = Arc::new([([0.0, 0.0, 0.0, 1.0], [0.0; 3])]);
    let mut channel = AnimChannel { frame: 0.001, ..AnimChannel::default() };
    channel.begin_tween(Some(from));
    assert!(channel.tween_from.is_none());
}

#[test]
fn a_vertex_mesh_has_only_channel_zero() {
    let vertex = Instance::new(ObjectId(1), MeshKind::Vertex);
    assert_eq!([0, 1, -1].map(|channel| vertex.slot(channel)), [Some(0), None, None]);
    assert_eq!(Instance::new(ObjectId(1), MeshKind::Skeletal).slot(3), Some(3));
}

#[test]
fn resetting_the_pose_on_a_reused_instance_keeps_channels_and_drops_bone_overrides() {
    let mut instance = Instance::new(ObjectId(1), MeshKind::Skeletal);
    instance.linked.push(ObjectId(7));
    let channel = AnimChannel { sequence: NameId(5), rate: 1.5, frame: 0.4, looping: true, blend_alpha: 0.5, ..AnimChannel::default() };
    instance.channels.push(AnimChannel { tween_from: Some(Arc::new([([0.0, 0.0, 0.0, 1.0], [0.0; 3])])), ..channel });
    instance.bone_scales.push((NameId(3), 2.0));
    instance.bone_controls.push((NameId(3), BoneControl::new(NameId(3))));
    instance.clear_mesh_pose();
    assert_eq!(instance.mesh, ObjectId(1));
    assert_eq!(instance.linked, [ObjectId(7)]);
    assert_eq!(instance.channels, [channel]);
    assert!(instance.bone_scales.is_empty() && instance.bone_controls.is_empty());
}

#[test]
fn a_kept_relink_selects_the_new_instance_only_for_skeletal_meshes() {
    use crate::Value;
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "Mesh", PropertyType::Object, 0);
    let dir = package.write_to_temp("keep-anim-kind").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    for kind in [MeshKind::Skeletal, MeshKind::Vertex] {
        let [pawn, old, new] = [(); 3].map(|()| vm.new_object(class, None));
        for mesh in [old, new] {
            vm.media.anims.mesh_kinds.insert(mesh, Some(kind));
        }
        vm.store.set(pawn, classes::Actor::Mesh, Value::Object(Some(old)));
        vm.valid_channel(pawn, 0).unwrap().rate = 1.0;
        vm.store.set(pawn, classes::Actor::Mesh, Value::Object(Some(new)));
        vm.apply_kept_mesh(pawn);
        let instance = vm.media.anims.instances.get(pawn).unwrap();
        match kind {
            MeshKind::Skeletal => assert!(instance.mesh == new && instance.channels.is_empty()),
            MeshKind::Vertex => assert!(instance.mesh == old && instance.channels[0].rate == 1.0),
        }
    }
}

#[test]
fn a_pass_steps_each_channel_of_the_mesh_and_leaves_a_mesh_without_an_instance_unread() {
    use crate::Value;
    use crate::enums::EDrawType;
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "Mesh", PropertyType::Object, 0);
    package.property(actor, "DrawType", PropertyType::Byte, 0);
    let dir = package.write_to_temp("animation-pass").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [pawn, mesh, other] = [(); 3].map(|()| vm.new_object(class, None));
    vm.media.anims.mesh_kinds.insert(mesh, Some(MeshKind::Skeletal));
    vm.store.set(pawn, classes::Actor::Mesh, Value::Object(Some(mesh)));
    vm.store.set(pawn, classes::Actor::DrawType, Value::Byte(EDrawType::Mesh as u8));
    let channels = [
        AnimChannel { sequence: NameId(5), rate: 0.5, frame: 0.25, last: 0.75, looping: true, blending: Some((1.0, 0.25)), ..AnimChannel::default() },
        AnimChannel { sequence: NameId(6), rate: 2.0, frame: 0.625, last: 0.75, ..AnimChannel::default() },
    ];
    for (index, channel) in (0..).zip(channels) {
        *vm.valid_channel(pawn, index).unwrap() = channel;
    }
    vm.update_animation(pawn, 0.125).unwrap();
    let state = |vm: &Vm<Arc<p2_package::Loader>>, index| vm.channel(pawn, index).map(|c| (c.frame, c.rate, c.blend_alpha, c.blending));
    assert_eq!(state(&vm, 0), Some((0.3125, 0.5, 0.5, Some((1.0, 0.125)))));
    assert_eq!(state(&vm, 1), Some((0.75, 0.0, 0.0, None)));

    vm.store.set(pawn, classes::Actor::Mesh, Value::Object(Some(other)));
    vm.update_animation(pawn, 0.125).unwrap();
    assert!(!vm.media.anims.mesh_kinds.contains_key(&other));
}

#[test]
fn a_pass_caches_the_mesh_kind_again_after_a_loader_change_cleared_it() {
    use crate::Value;
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "Mesh", PropertyType::Object, 0);
    let dir = package.write_to_temp("animation-pass-kind").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let pawn = vm.new_object(class, None);
    let body = vm.stub("Fixture.Body", SKELETAL_MESH_CLASS);
    vm.store.set(pawn, classes::Actor::Mesh, Value::Object(Some(body)));
    assert!(vm.valid_channel(pawn, 0).is_some());
    vm.media.anims.forget_skeletal_meshes();
    vm.update_animation(pawn, 0.125).unwrap();
    assert_eq!(vm.media.anims.mesh_kinds.get(&body), Some(&Some(MeshKind::Skeletal)));
}
