use std::sync::Arc;

use p2_package::Loader;
use p2_test_package::{PackageBuilder, PropertyType};

use super::super::{Playback, Sequence};
use p2_assets::{SKELETAL_MESH_CLASS, VERT_MESH_CLASS};
use crate::native_id::group;
use crate::{NameId, ObjectId, Value, Vm, classes};

fn meshed_actor(dir: &str, mesh_class: &str) -> (Vm<Arc<Loader>>, ObjectId, NameId) {
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    package.property(actor, "Mesh", PropertyType::Object, 0);
    let dir = package.write_to_temp(dir).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let actor = vm.new_object(class, None);
    let mesh = vm.stub("Meshes.Doll", mesh_class);
    let idle = vm.intern("Idle");
    let sequence = Sequence { name: idle, groups: Vec::new(), frames: 10.0, rate: 10.0, has_notifies: false, notifies: Vec::new() };
    vm.media.anims.default_anims.insert(mesh, Some(mesh));
    vm.media.anims.sequences.insert(mesh, Some(Arc::from([sequence])));
    vm.store.set(actor, classes::Actor::Mesh, Value::Object(Some(mesh)));
    (vm, actor, idle)
}

#[test]
fn freeze_anim_at_holds_a_skeletal_channel_at_its_share_of_the_sequence_and_skips_a_vertex_mesh() {
    let (mut vm, actor, idle) = meshed_actor("anim-freeze-skeletal", SKELETAL_MESH_CLASS);
    vm.play(actor, 0, idle, 1.0, 0.0, Playback::Looping);
    vm.anim_native(group::Anim::FreezeAnimAt, actor, &mut [Value::Float(7.0)]).unwrap();
    let state = vm.channel(actor, 0).cloned().unwrap();
    assert_eq!((state.frame, state.rate, state.tween_rate), (0.7, 0.0, 0.0));
    vm.anim_native(group::Anim::FreezeAnimAt, actor, &mut [Value::Float(30.0)]).unwrap();
    assert_eq!(vm.channel(actor, 0).map(|state| state.frame), Some(1.0));

    let (mut vm, actor, idle) = meshed_actor("anim-freeze-vertex", VERT_MESH_CLASS);
    vm.play(actor, 0, idle, 1.0, 0.0, Playback::Looping);
    let playing = vm.channel(actor, 0).cloned();
    vm.anim_native(group::Anim::FreezeAnimAt, actor, &mut [Value::Float(7.0)]).unwrap();
    assert_eq!(vm.channel(actor, 0).cloned(), playing);
}

#[test]
fn a_vertex_mesh_stops_without_its_sequence_and_ignores_the_skeletal_channel_natives() {
    let (mut vm, actor, idle) = meshed_actor("anim-vertex-stop", VERT_MESH_CLASS);
    vm.play(actor, 0, idle, 1.0, 0.0, Playback::Once);
    vm.play(actor, 0, idle, 1.0, 0.5, Playback::Once);
    assert_eq!(vm.anim_native(group::Anim::IsTweening, actor, &mut []).unwrap(), Some(Value::Bool(false)));
    vm.anim_native(group::Anim::EnableChannelNotify, actor, &mut [Value::Int(0), Value::Int(0)]).unwrap();
    vm.anim_native(group::Anim::AnimBlendToAlpha, actor, &mut [Value::Int(0), Value::Float(1.0), Value::Float(0.5)]).unwrap();
    let state = vm.channel(actor, 0).cloned().unwrap();
    assert!(!state.notify_disabled && state.blending.is_none());
    vm.anim_native(group::Anim::StopAnimating, actor, &mut []).unwrap();
    let state = vm.channel(actor, 0).cloned().unwrap();
    assert_eq!((state.sequence, state.frame, state.rate, state.tween_rate), (NameId::NONE, 0.0, 0.0, 0.2));
}

#[test]
fn play_anim_at_sets_a_vertex_mesh_frame_whatever_the_channel() {
    let (mut vm, actor, idle) = meshed_actor("anim-vertex-play-at", VERT_MESH_CLASS);
    let mut args = [Value::Name(idle), Value::Float(1.0), Value::Float(0.0), Value::Int(2), Value::Float(0.4)];
    vm.anim_native(group::Anim::PlayAnimAt, actor, &mut args).unwrap();
    assert_eq!(vm.channel(actor, 0).map(|state| state.frame), Some(0.4));
}
