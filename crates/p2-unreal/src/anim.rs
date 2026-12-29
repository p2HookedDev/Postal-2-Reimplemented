use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use p2_assets::pose::LocalBone;
use p2_assets::{SKELETAL_MESH_CLASS, VERT_MESH_CLASS};
use p2_package::PackageId;

use p2_math::{Rotator, Vector};

use crate::object_table::ObjectTable;
use crate::{LoaderRef, NameId, ObjectId, Vm};
use crate::classes;
use crate::states::{Event, Latent};

mod natives;
mod playback;
mod notify;
mod sequences;
mod root;
mod pose;
pub use pose::{PoseChannel, PoseSample};
#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/anim/completion.rs"]
mod completion;
#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/anim/channels.rs"]
mod channels;
#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/anim/weapon_switch.rs"]
mod weapon_switch;

const SCRIPTING: &str = "Scripting";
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
    saved_replay: SavedReplay,
}

/// Any other write to the channel's playback must reset it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SavedReplay {
    #[default]
    Untracked,
    Playing,
    Ended,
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

// An alias and its target can each own a control on the same bone.
fn control_slot<T>(list: &mut Vec<(NameId, T)>, requested: NameId, new: impl FnOnce() -> T) -> Option<&mut T> {
    if list.len() >= MAX_BONE_CONTROLS {
        return None;
    }
    let at = match list.iter().position(|(name, _)| *name == requested) {
        Some(at) => at,
        None => {
            list.push((requested, new()));
            list.len() - 1
        }
    };
    Some(&mut list[at].1)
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
    bone_controls: Vec<(NameId, BoneControl)>,
    bone_directions: Vec<(NameId, BoneDirection)>,
    rates: Vec<(NameId, f32)>,
    notify_channel: i32,
    root_lock: Option<Box<root::RootLock>>,
}

impl Instance {
    fn new(mesh: ObjectId, kind: MeshKind) -> Self {
        Self { mesh, kind, linked: Vec::new(), channels: Vec::new(), bone_scales: Vec::new(), bone_controls: Vec::new(), bone_directions: Vec::new(), rates: Vec::new(), notify_channel: 0, root_lock: None }
    }

    fn select(&mut self, mesh: ObjectId, kind: MeshKind) -> &mut Self {
        if self.mesh != mesh {
            *self = Self::new(mesh, kind);
        }
        self
    }

    fn slot(&self, channel: i32) -> Option<usize> {
        let slot = usize::try_from(channel).ok()?;
        (self.kind == MeshKind::Skeletal || slot == 0).then_some(slot)
    }

    fn clear_mesh_pose(&mut self) {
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Playback {
    Once,
    Looping,
}

impl<L: LoaderRef> Vm<L> {
    fn restored_movement_event(&self, pawn: ObjectId) -> Option<Event> {
        if self.store.is_deleted(pawn)
            || !self.store.read_or(pawn, classes::FPSPawn::bPostLoadCalled, false)
            || self.store.read_or(pawn, classes::Pawn::Health, 0) <= 0
            || self.store.read_or(pawn, classes::Pawn::bPhysicsAnimUpdate, false)
            || self.draw_type_of(pawn) != Some(crate::enums::EDrawType::Mesh)
            || self.skeletal_mesh(pawn).is_none()
            || self.instance(pawn).is_some_and(|i| i.channels.iter().skip(1).any(|c| c.sequence != NameId::NONE))
        {
            return None;
        }
        if let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) {
            if self.store.read_or(controller, classes::Controller::bControlAnimations, false) {
                return None;
            }
            if self.store.is_a(controller, crate::Kind::ScriptedController)
                && let Some(state) = self.script.states.of(controller)
                && self.store.name(state.name).eq_ignore_ascii_case(SCRIPTING)
            {
                if self.store.read_or(controller, classes::ScriptedController::CurrentAnimation, None).is_some() {
                    return None;
                }
                // A sequence parked on an action has already called PlayWaiting. ChangeAnimation would also start locomotion.
                if state.code.is_none() && matches!(state.latent, Latent::Idle)
                    && self.store.read_or(controller, classes::ScriptedController::CurrentAction, None).is_some()
                {
                    return Some(Event::PlayWaiting);
                }
            }
        }
        Some(Event::ChangeAnimation)
    }

    /// A save loses the loop flag and any movement layer covering the base clip.
    pub(crate) fn prepare_movement_after_load(&mut self, pawn: ObjectId) -> Option<Event> {
        let event = self.restored_movement_event(pawn)?;
        let saved = self.store.read_or(pawn, classes::Actor::SaveAnim, NameId::NONE);
        let frame = self.store.read_or(pawn, classes::Actor::SaveFrame, 0.0);
        let rate = self.store.read_or(pawn, classes::Actor::SaveRate, 1.0);
        let Some(base) = self.channel_mut(pawn, 0).filter(|c| c.sequence != NameId::NONE) else { return (saved == NameId::NONE).then_some(event) };
        if base.sequence != saved || base.looping || base.tween_rate != 0.0 || base.frame != frame {
            return None;
        }
        if base.rate > 0.0 && base.rate == base.orig_rate * rate {
            base.saved_replay = SavedReplay::Playing;
            return None;
        }
        // PlayAnimAt with zero rate resets the channel's last frame, so check against the clip itself.
        let finished = base.rate == 0.0 && rate == 0.0 && frame > 0.0
            && self.find_sequence_with(pawn, saved, |s| s.frames > 1.0 && frame == 1.0 - 1.0 / s.frames).is_some_and(|(_, at_end)| at_end);
        finished.then_some(event)
    }

    fn end_saved_replay(&mut self, pawn: ObjectId) {
        if self.channel(pawn, 0).is_none_or(|base| base.saved_replay != SavedReplay::Playing) {
            return;
        }
        let controller = self.store.read_or(pawn, classes::Pawn::Controller, None);
        let awaited = [Some(pawn), controller].into_iter().flatten()
            .any(|waiter| matches!(self.script.states.latent(waiter), Latent::Animation(..)));
        if let Some(base) = self.channel_mut(pawn, 0) {
            base.saved_replay = if awaited { SavedReplay::Untracked } else { SavedReplay::Ended };
        }
    }

    pub fn anim_channel(&self, actor: ObjectId, channel: usize) -> Option<(&AnimChannel, Option<ObjectId>)> {
        let instance = self.instance(actor)?;
        let state = instance.channels.get(channel)?;
        Some((state, instance.linked.get(state.animation).copied()))
    }

    pub fn bone_scales(&self, actor: ObjectId) -> impl Iterator<Item = (NameId, f32)> + '_ {
        self.instance(actor).into_iter().flat_map(|instance| instance.bone_scales.iter().copied()).filter(|&(bone, _)| bone != NameId::NONE)
    }

    pub fn bone_controls(&self, actor: ObjectId) -> impl Iterator<Item = &BoneControl> + '_ {
        self.instance(actor).into_iter().flat_map(|instance| &instance.bone_controls).map(|(_, control)| control)
            .filter(|control| control.rotation_alpha > 0.0 || control.location_alpha > 0.0)
    }

    pub(crate) fn bone_directions(&self, actor: ObjectId) -> impl Iterator<Item = &BoneDirection> + '_ {
        self.instance(actor).into_iter().flat_map(|instance| &instance.bone_directions).map(|(_, direction)| direction).filter(|direction| direction.alpha > 0.0)
    }

    pub(crate) fn bone_control(&mut self, actor: ObjectId, bone: NameId) -> Option<&mut BoneControl> {
        let mesh = self.requested_skeleton(actor)?;
        let target = self.control_target(mesh, bone)?;
        control_slot(&mut self.media.anims.instances.get_mut(actor)?.bone_controls, bone, || BoneControl::new(target))
    }

    pub(crate) fn set_bone_rotation(&mut self, actor: ObjectId, bone: NameId, turn: Rotator, space: i32, alpha: f32) {
        if let Some(entry) = self.bone_control(actor, bone) {
            (entry.rotation, entry.space, entry.rotation_alpha) = (turn, space, alpha);
        }
    }

    pub(crate) fn set_bone_direction(&mut self, actor: ObjectId, mut direction: BoneDirection) {
        let bone = direction.bone;
        let Some(mesh) = self.requested_skeleton(actor) else { return };
        let Some(target) = self.control_target(mesh, bone) else { return };
        direction.bone = target;
        let Some(instance) = self.media.anims.instances.get_mut(actor) else { return };
        if let Some(slot) = control_slot(&mut instance.bone_directions, bone, || direction.clone()) {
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

    pub(crate) fn ensure_instance(&mut self, actor: ObjectId) -> bool {
        self.instance_mut(actor).is_some()
    }

    pub(crate) fn requested_skeleton(&mut self, actor: ObjectId) -> Option<ObjectId> {
        let mesh = self.skeletal_mesh(actor)?;
        self.instance_mut(actor)?;
        Some(mesh)
    }

    fn instance(&self, actor: ObjectId) -> Option<&Instance> {
        let instance: &Instance = self.media.anims.instances.get(actor)?;
        (Some((instance.mesh, instance.kind)) == self.animated_mesh(actor)).then_some(instance)
    }

    fn instance_with(&self, actor: ObjectId, animated: Option<(ObjectId, MeshKind)>) -> Option<&Instance> {
        let instance: &Instance = self.media.anims.instances.get(actor)?;
        (Some((instance.mesh, instance.kind)) == animated).then_some(instance)
    }

    fn instance_mut(&mut self, actor: ObjectId) -> Option<&mut Instance> {
        let (mesh, kind) = self.animated_mesh_kept(actor)?;
        self.script.states.stir(actor);
        let instance = self.media.anims.instances.get_or_insert_with(actor, || Box::new(Instance::new(mesh, kind)));
        Some(instance.select(mesh, kind))
    }

    fn cached_instance(&mut self, actor: ObjectId) -> Option<&mut Instance> {
        if !self.has_animation(actor) {
            return None;
        }
        let (mesh, kind) = self.animated_mesh(actor)?;
        Some(self.media.anims.instances.get_mut(actor)?.select(mesh, kind))
    }

    pub(crate) fn apply_kept_mesh(&mut self, actor: ObjectId) {
        if self.skeletal_mesh(actor).is_some() && let Some(instance) = self.instance_mut(actor) {
            instance.clear_mesh_pose();
        }
    }

    fn requested_channel(&mut self, actor: ObjectId, channel: i32) -> Option<&mut AnimChannel> {
        let instance = self.instance_mut(actor)?;
        let slot = instance.slot(channel)?;
        instance.channels.get_mut(slot)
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
#[path = "../../p2-tests/unit/p2-unreal/anim.rs"]
mod tests;

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/anim/control_tests.rs"]
mod control_tests;
