use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use p2_assets::pose::LocalBone;
use p2_assets::{SKELETAL_MESH_CLASS, VERT_MESH_CLASS};
use p2_package::PackageId;
use p2_script::{ScriptObject, read_export};

use p2_math::{Rotator, Vector};

use crate::object_table::ObjectTable;
use crate::{ClassId, Error, LoaderRef, NameId, ObjectId, Vm};
use crate::classes;

mod natives;
mod playback;
mod notify;
mod sequences;
mod root;

const MAX_CHANNEL: i32 = 256;
const START_LOOP: f32 = 1e-4;
const START_ONCE: f32 = 1e-3;
const MAX_PASSES: usize = 4;
const MIN_SPEED_RATE: f32 = 0.3;
const DEFAULT_SEQUENCE_RATE: f32 = 30.0;
const MAX_BONE_CONTROLS: usize = 256;

#[derive(Debug, Clone)]
struct Sequence {
    name: NameId,
    groups: Vec<NameId>,
    frames: f32,
    rate: f32,
    has_notifies: bool,
    notifies: Vec<(f32, Option<(PackageId, usize)>)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "mirrors `MeshAnimChannel`")]
pub struct AnimChannel {
    pub sequence: NameId,
    pub animation: usize,
    pub rate: f32,
    pub frame: f32,
    pub last: f32,
    pub tween_rate: f32,
    pub old_rate: f32,
    pub orig_rate: f32,
    pub looping: bool,
    pub has_notifies: bool,
    pub notify_disabled: bool,
    pub blend_alpha: f32,
    pub blend_in_time: f32,
    pub blend_out_time: f32,
    pub blend_bone: NameId,
    pub global_pose: bool,
    blending: Option<(f32, f32)>,
    tween_from: Option<Arc<[LocalBone]>>,
    tween_start: f32,
}

impl AnimChannel {
    pub fn tween(&self) -> Option<(&Arc<[LocalBone]>, f32)> {
        self.tween_from.as_ref().filter(|_| self.frame < 0.0).map(|from| (from, 1.0 - self.frame / self.tween_start))
    }

    fn begin_tween(&mut self, from: Option<Arc<[LocalBone]>>) {
        (self.tween_from, self.tween_start) = if self.frame < 0.0 { (from, self.frame) } else { (None, 0.0) };
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoneControl {
    pub bone: NameId,
    pub rotation: Rotator,
    pub space: i32,
    pub rotation_alpha: f32,
    pub location: Vector,
    pub location_alpha: f32,
}

impl BoneControl {
    fn new(bone: NameId) -> Self {
        Self { bone, rotation: Rotator::ZERO, space: 0, rotation_alpha: 0.0, location: Vector::ZERO, location_alpha: 0.0 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoneDirection {
    pub bone: NameId,
    pub turn: Rotator,
    pub translation: Vector,
    pub alpha: f32,
}

fn control_slot<T>(list: &mut Vec<T>, matches: impl Fn(&T) -> bool, new: impl FnOnce() -> T) -> Option<&mut T> {
    if list.len() >= MAX_BONE_CONTROLS {
        return None;
    }
    let at = match list.iter().position(matches) {
        Some(at) => at,
        None => {
            list.push(new());
            list.len() - 1
        }
    };
    list.get_mut(at)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeshKind {
    Skeletal,
    Vertex,
}

impl MeshKind {
    pub(crate) fn class(self) -> &'static str {
        match self {
            Self::Skeletal => SKELETAL_MESH_CLASS,
            Self::Vertex => VERT_MESH_CLASS,
        }
    }
}

#[derive(Debug, Clone)]
struct Instance {
    mesh: ObjectId,
    kind: MeshKind,
    linked: Vec<ObjectId>,
    channels: Vec<AnimChannel>,
    bone_scales: Vec<(NameId, f32)>,
    bone_controls: Vec<BoneControl>,
    bone_directions: Vec<BoneDirection>,
    rates: Vec<(NameId, f32)>,
    notify_channel: i32,
    root_lock: Option<root::RootLock>,
}

impl Instance {
    fn new(mesh: ObjectId, kind: MeshKind) -> Self {
        Self { mesh, kind, linked: Vec::new(), channels: Vec::new(), bone_scales: Vec::new(), bone_controls: Vec::new(), bone_directions: Vec::new(), rates: Vec::new(), notify_channel: 0, root_lock: None }
    }

    fn slot(&self, channel: i32) -> Option<usize> {
        let slot = usize::try_from(channel).ok()?;
        (self.kind == MeshKind::Skeletal || slot == 0).then_some(slot)
    }

    fn retarget(&mut self, mesh: ObjectId) {
        self.mesh = mesh;
        self.bone_scales.clear();
        self.bone_controls.clear();
        self.bone_directions.clear();
        for channel in &mut self.channels {
            channel.tween_from = None;
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Anims {
    instances: ObjectTable<Box<Instance>>,
    sequences: FxHashMap<ObjectId, Option<Arc<[Sequence]>>>,
    default_anims: FxHashMap<ObjectId, Option<ObjectId>>,
    class_probes: Vec<Option<(u64, u64)>>,
    state_probes: Vec<Option<(u64, u64)>>,
    notify_objects: FxHashMap<(PackageId, usize), Option<ObjectId>>,
    mesh_kinds: FxHashMap<ObjectId, Option<MeshKind>>,
}

impl Anims {
    pub(crate) fn forget(&mut self, actors: &FxHashSet<ObjectId>) {
        for &actor in actors {
            self.instances.remove(actor);
        }
    }

    pub(crate) fn forget_skeletal_meshes(&mut self) {
        self.mesh_kinds.clear();
    }

    fn probe_slot(&mut self, slot: ProbeSlot) -> &mut Option<(u64, u64)> {
        let (list, at) = match slot {
            ProbeSlot::Class(class) => (&mut self.class_probes, class.0 as usize),
            ProbeSlot::State(key) => (&mut self.state_probes, key as usize),
        };
        if list.len() <= at {
            list.resize(at + 1, None);
        }
        &mut list[at]
    }
}

#[derive(Clone, Copy)]
enum ProbeSlot {
    Class(ClassId),
    State(u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Playback {
    Once,
    Looping,
}

impl<L: LoaderRef> Vm<L> {
    pub fn anim_channel(&self, actor: ObjectId, channel: usize) -> Option<(&AnimChannel, Option<ObjectId>)> {
        let instance = self.instance(actor)?;
        let state = instance.channels.get(channel)?;
        Some((state, instance.linked.get(state.animation).copied()))
    }

    pub fn bone_scales(&self, actor: ObjectId) -> impl Iterator<Item = (NameId, f32)> + '_ {
        self.instance(actor).into_iter().flat_map(|instance| instance.bone_scales.iter().copied()).filter(|&(bone, _)| bone != NameId::NONE)
    }

    pub fn bone_controls(&self, actor: ObjectId) -> impl Iterator<Item = &BoneControl> + '_ {
        self.instance(actor).into_iter().flat_map(|instance| &instance.bone_controls).filter(|control| control.rotation_alpha > 0.0 || control.location_alpha > 0.0)
    }

    pub(crate) fn bone_directions(&self, actor: ObjectId) -> impl Iterator<Item = &BoneDirection> + '_ {
        self.instance(actor).into_iter().flat_map(|instance| &instance.bone_directions).filter(|direction| direction.alpha > 0.0)
    }

    pub(crate) fn bone_control(&mut self, actor: ObjectId, bone: NameId) -> Option<&mut BoneControl> {
        if !self.mesh_has_bone(actor, bone) {
            return None;
        }
        control_slot(&mut self.instance_mut(actor)?.bone_controls, |control| control.bone == bone, || BoneControl::new(bone))
    }

    pub(crate) fn set_bone_rotation(&mut self, actor: ObjectId, bone: NameId, turn: Rotator, space: i32, alpha: f32) {
        if let Some(entry) = self.bone_control(actor, bone) {
            (entry.rotation, entry.space, entry.rotation_alpha) = (turn, space, alpha);
        }
    }

    pub(crate) fn set_bone_direction(&mut self, actor: ObjectId, direction: BoneDirection) {
        let bone = direction.bone;
        if !self.mesh_has_bone(actor, bone) {
            return;
        }
        let Some(instance) = self.instance_mut(actor) else { return };
        if let Some(slot) = control_slot(&mut instance.bone_directions, |entry| entry.bone == bone, || direction.clone()) {
            *slot = direction;
        }
    }

    pub(crate) fn set_twist_look(&mut self, pawn: ObjectId, look: i32) {
        if !self.store.read_or(pawn, classes::Pawn::bDoTorsoTwist, false) {
            return;
        }
        let bones = [classes::Pawn::HeadBone, classes::Pawn::SpineBone1, classes::Pawn::SpineBone2].map(|p| self.store.read_or(pawn, p, NameId::NONE));
        for (bone, share) in bones.into_iter().zip([-0.45, -0.35, -0.2]) {
            self.set_bone_rotation(pawn, bone, [0, (f64::from(look) * share) as i32, 0].into(), 0, 1.0);
        }
    }

    pub(crate) fn is_probing(&mut self, object: ObjectId, bit: u32) -> Result<bool, Error> {
        if self.store.object(object).class.is_none() {
            return Ok(false);
        }
        if !self.has_state_frame(object) {
            return Ok(true);
        }
        let probes = if self.script.states.fresh.contains(&object) { u64::MAX } else { self.state_probes(object)? };
        Ok(probes & !self.script.states.probes_disabled(object) & (1 << bit) != 0)
    }

    pub(crate) fn state_probes(&mut self, object: ObjectId) -> Result<u64, Error> {
        let Some(class) = self.store.object(object).class else { return Ok(0) };
        let class_masks = self.probe_masks(ProbeSlot::Class(class), (self.store.class(class).package, self.store.class(class).export))?;
        let (probe, ignore) = match self.script.states.of(object).map(|s| (s.key, s.state)) {
            Some((key, state)) => self.probe_masks(ProbeSlot::State(key), state)?,
            None => class_masks,
        };
        Ok((class_masks.0 | probe) & ignore)
    }

    fn probe_masks(&mut self, slot: ProbeSlot, node: (PackageId, usize)) -> Result<(u64, u64), Error> {
        if let Some(masks) = *self.media.anims.probe_slot(slot) {
            return Ok(masks);
        }
        let loaded = self.loader.package(node.0);
        let masks = match read_export(&loaded.package, &loaded.data, node.1)? {
            Some(ScriptObject::State(state)) => (state.probe_mask, state.ignore_mask),
            Some(ScriptObject::Class(class)) => (class.base.probe_mask, class.base.ignore_mask),
            _ => (0, u64::MAX),
        };
        *self.media.anims.probe_slot(slot) = Some(masks);
        Ok(masks)
    }

    pub(crate) fn ensure_instance(&mut self, actor: ObjectId) -> bool {
        self.instance_mut(actor).is_some()
    }

    fn instance(&self, actor: ObjectId) -> Option<&Instance> {
        let instance: &Instance = self.media.anims.instances.get(actor)?;
        (Some((instance.mesh, instance.kind)) == self.animated_mesh(actor)).then_some(instance)
    }

    /// `instance` with `animated_mesh` already read: valid until script runs again.
    fn instance_with(&self, actor: ObjectId, animated: Option<(ObjectId, MeshKind)>) -> Option<&Instance> {
        let instance: &Instance = self.media.anims.instances.get(actor)?;
        (Some((instance.mesh, instance.kind)) == animated).then_some(instance)
    }

    fn instance_mut(&mut self, actor: ObjectId) -> Option<&mut Instance> {
        let (mesh, kind) = self.animated_mesh_kept(actor)?;
        self.script.states.stir(actor);
        let instance: &mut Instance = self.media.anims.instances.get_or_insert_with(actor, || Box::new(Instance::new(mesh, kind)));
        if instance.mesh != mesh {
            *instance = Instance::new(mesh, kind);
        }
        Some(instance)
    }

    pub(crate) fn keep_anim_on_new_mesh(&mut self, actor: ObjectId) {
        let Some((mesh, MeshKind::Skeletal)) = self.animated_mesh_kept(actor) else { return };
        if let Some(instance) = self.media.anims.instances.get_mut(actor).filter(|instance| instance.kind == MeshKind::Skeletal) {
            instance.retarget(mesh);
        }
    }

    pub(crate) fn channel(&self, actor: ObjectId, channel: i32) -> Option<&AnimChannel> {
        let instance = self.instance(actor)?;
        instance.channels.get(instance.slot(channel)?)
    }

    fn channel_with(&self, actor: ObjectId, animated: Option<(ObjectId, MeshKind)>, channel: i32) -> Option<&AnimChannel> {
        let instance = self.instance_with(actor, animated)?;
        instance.channels.get(instance.slot(channel)?)
    }

    pub(crate) fn channel_mut(&mut self, actor: ObjectId, channel: i32) -> Option<&mut AnimChannel> {
        let animated = self.animated_mesh_kept(actor);
        self.channel_mut_with(actor, animated, channel)
    }

    /// Call only after a `channel_mut` has cached the instance's mesh since the cache was last cleared.
    fn channel_mut_with(&mut self, actor: ObjectId, animated: Option<(ObjectId, MeshKind)>, channel: i32) -> Option<&mut AnimChannel> {
        let (mesh, _) = animated?;
        let instance = self.media.anims.instances.get_mut(actor).filter(|i| i.mesh == mesh)?;
        let slot = instance.slot(channel)?;
        instance.channels.get_mut(slot)
    }

    pub(crate) fn valid_channel(&mut self, actor: ObjectId, channel: i32) -> Option<&mut AnimChannel> {
        if !(0..=MAX_CHANNEL).contains(&channel) {
            return None;
        }
        let instance = self.instance_mut(actor)?;
        let index = instance.slot(channel)?;
        if instance.channels.len() <= index {
            instance.channels.resize(index + 1, AnimChannel::default());
        }
        instance.channels.get_mut(index)
    }
}

fn channel_animating(state: &AnimChannel) -> bool {
    let rate = if state.frame < 0.0 { state.tween_rate } else { state.rate };
    state.sequence != NameId::NONE && rate != 0.0
}

#[cfg(test)]
mod tests {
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
    fn a_kept_mesh_swap_keeps_channels_and_drops_bone_overrides() {
        let mut instance = Instance::new(ObjectId(1), MeshKind::Skeletal);
        instance.linked.push(ObjectId(7));
        let channel = AnimChannel { sequence: NameId(5), rate: 1.5, frame: 0.4, looping: true, blend_alpha: 0.5, ..AnimChannel::default() };
        instance.channels.push(AnimChannel { tween_from: Some(Arc::new([([0.0, 0.0, 0.0, 1.0], [0.0; 3])])), ..channel });
        instance.bone_scales.push((NameId(3), 2.0));
        instance.bone_controls.push(BoneControl::new(NameId(3)));
        instance.retarget(ObjectId(2));
        assert_eq!(instance.mesh, ObjectId(2));
        assert_eq!(instance.linked, [ObjectId(7)]);
        assert_eq!(instance.channels, [channel]);
        assert!(instance.bone_scales.is_empty() && instance.bone_controls.is_empty());
    }

    #[test]
    fn a_kept_relink_keeps_only_a_skeletal_animation() {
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
            assert!(vm.ensure_instance(pawn));
            vm.store.set(pawn, classes::Actor::Mesh, Value::Object(Some(new)));
            vm.keep_anim_on_new_mesh(pawn);
            let kept = vm.media.anims.instances.get(pawn).map(|instance| instance.mesh);
            assert_eq!(kept, Some(if kind == MeshKind::Skeletal { new } else { old }));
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
}

#[cfg(test)]
mod control_tests {
    use super::*;

    #[test]
    fn twist_and_script_rotation_on_one_bone_share_one_entry() {
        let bone = NameId(3);
        let mut controls = Vec::new();
        for (yaw, alpha) in [(-1200, 1.0), (3000, 0.5)] {
            if let Some(entry) = control_slot(&mut controls, |control: &BoneControl| control.bone == bone, || BoneControl::new(bone)) {
                (entry.rotation, entry.rotation_alpha) = (Rotator::from([0, yaw, 0]), alpha);
            }
        }
        assert_eq!(controls.len(), 1);
        assert_eq!((controls[0].rotation, controls[0].rotation_alpha), (Rotator::from([0, 3000, 0]), 0.5));
    }
}
