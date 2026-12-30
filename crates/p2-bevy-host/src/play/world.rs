use std::sync::mpsc::TryRecvError;

use p2_math::{Rotator, Vector};
use super::*;
use super::reveal::RevealHold;
use p2_unreal::classes;
mod channel_glide;
mod hand_off;
mod sounds;
mod places;
mod shown;
mod tick_clock;
pub(super) use channel_glide::{ChannelFrom, ChannelTime, glided_time};
pub(super) use sounds::{LoadedSound, channel_count, loaded_sound};
pub(crate) use places::{BoneFrame, Places, axes_matrix};
pub(crate) use shown::Shown;
pub(crate) use tick_clock::TickClock;
pub(super) use tick_clock::Glide;

/// Retail's owner rule hides the viewer's own pawn from the main view only; mirrors and warp portals draw it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Seen {
    Everywhere,
    InChildScenes,
    Nowhere,
}

#[derive(Clone, PartialEq)]
pub struct ActorSnapshot {
    pub(in crate::play) location: Vector,
    pub(in crate::play) rotation: Rotator,
    pub time_scale: f32,
    pub gone: bool,
    pub seen: Seen,
    pub attachment: Option<BoneAttachment>,
    pub emitters_disabled: Vec<crate::actors::EmitterDisabled>,
    pub look: u64,
    pub glow: u8,
    pub brush: bool,
    pub vertex_mesh_gated: bool,
}

pub struct ActorPose {
    pub base: Option<ChannelPose>,
    pub blends: Vec<(ChannelPose, f32, Arc<str>)>,
    pub scales: Vec<(Arc<str>, f32)>,
    pub controls: Vec<(Arc<str>, p2_unreal::BoneControl)>,
    pub directions: Vec<(Arc<str>, p2_assets::pose::MeshDirection)>,
    pub root_pin: Option<[f32; 3]>,
    pub vertex: Option<VertexChannel>,
}

pub struct VertexChannel {
    pub sequence: Arc<str>,
    pub fraction: f32,
}

pub struct BeamTargets {
    pub actor: ObjectId,
    pub child: ObjectId,
    pub locations: Vec<Option<Vector>>,
}

pub struct Spawned {
    pub actor: ObjectId,
    pub mesh: Option<MeshActor>,
    pub skeletal: Option<SkeletalActor>,
    pub emitter: Option<EmitterActor>,
    pub sprite: Option<crate::actors::SpriteActor>,
    pub corona: Option<crate::actors::CoronaActor>,
    pub restyled: bool,
}

impl ActorSnapshot {
    pub fn hidden(&self) -> bool {
        self.seen != Seen::Everywhere
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum MusicFrom {
    #[default]
    Fresh,
    Returned { generation: u64 },
    Travel { generation: u64, origin: Vec3 },
}

pub struct PlayWorld {
    pub(crate) music_from: MusicFrom,
    pub(super) sim: Slot,
    pub(super) worker: Option<Worker>,
    pub(super) loader: Arc<Loader>,
    pub(super) frame: VmFrame,
    pub(super) listener_velocity: Vector,
    pub(super) ready: Option<VmFrame>,
    pub(super) presented: bool,
    pub(super) reveal: Option<RevealHold>,
    pub(super) spare: Option<VmFrame>,
    pub(super) actors: FxHashMap<ObjectId, ActorSnapshot>,
    pub(crate) natives: p2_unreal::native::Mirror,
    pub(super) changed: FxHashSet<ObjectId>,
    pub(crate) shown: Shown,
    pub(super) attached: FxHashSet<ObjectId>,
    pub(super) origin: Vec3,
    pub(super) followed: FxHashSet<ObjectId>,
    pub(super) visible: FxHashSet<ObjectId>,
    pub(super) watched: FxHashSet<ObjectId>,
    pub(crate) emitter_reports: Vec<p2_unreal::emitter::EmitterReport>,
    pub(crate) movie_status: Vec<MovieStatus>,
    pub(super) level_lines: Arc<p2_collision::LineOverlay>,
    pub(super) seconds: f32,
    pub(super) fresh: bool,
    pub(super) frame_time: f32,
}

const GLIDE_REACH: f32 = 600.0;

pub(super) fn glided(from: (Vector, Rotator), to: (Vector, Rotator), t: f32) -> (Vector, Rotator) {
    let turn = |from: i32, to: i32| from.wrapping_add((shortest_turn(from, to) as f32 * t) as i32);
    let rotation = Rotator { pitch: turn(from.1.pitch, to.1.pitch), yaw: turn(from.1.yaw, to.1.yaw), roll: turn(from.1.roll, to.1.roll) };
    (from.0.lerp(to.0, t), rotation)
}

fn channels(pose: &ActorPose) -> impl Iterator<Item = &ChannelPose> {
    pose.base.iter().chain(pose.blends.iter().map(|(channel, ..)| channel))
}

pub(super) fn glide_bones(from: &[p2_assets::pose::Frame], to: &[p2_assets::pose::Frame], t: f32, out: &mut Vec<p2_assets::pose::Frame>) {
    out.clear();
    if from.len() != to.len() {
        out.extend_from_slice(to);
        return;
    }
    let mix = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    let length = |v: [f32; 3]| v.iter().map(|c| c * c).sum::<f32>().sqrt();
    let turned = |a: [f32; 3], b: [f32; 3]| {
        let between = mix(a, b);
        let (wanted, has) = (length(a) + (length(b) - length(a)) * t, length(between));
        if has > 0.0 { between.map(|c| c * wanted / has) } else { b }
    };
    out.extend(from.iter().zip(to).map(|(a, b)| p2_assets::pose::Frame { axes: [0, 1, 2].map(|i| turned(a.axes[i], b.axes[i])), origin: mix(a.origin, b.origin) }));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VmWait {
    Look,
    UntilBack,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobThread {
    Main,
    Worker,
}

impl PlayWorld {
    pub fn new(
        mut vm: Vm<Arc<Loader>>,
        loader: Arc<Loader>,
        center: Vec3,
        player: Option<(ObjectId, Option<ObjectId>)>,
    ) -> Self {
        let audio = AudioFrame { sound_volume: vm.audio().sound_volume, scene_running: vm.running_scene().is_some(), ..Default::default() };
        Self {
            music_from: MusicFrom::Fresh,
            sim: Slot::Here(Box::new(Simulation::new(vm, player))),
            worker: None,
            loader,
            frame: VmFrame { audio, ..Default::default() },
            listener_velocity: Vector::default(),
            ready: None,
            presented: false,
            reveal: None,
            spare: None,
            actors: FxHashMap::default(),
            natives: p2_unreal::native::Mirror::default(),
            changed: FxHashSet::default(),
            shown: Shown::default(),
            attached: FxHashSet::default(),
            origin: -center,
            followed: FxHashSet::default(),
            emitter_reports: Vec::new(),
            movie_status: Vec::new(),
            level_lines: Arc::default(),
            visible: FxHashSet::default(),
            watched: FxHashSet::default(),
            seconds: 0.0,
            fresh: false,
            frame_time: 0.0,
        }
    }

    pub(super) fn wait(&mut self, wait: VmWait) -> bool {
        if !matches!(self.sim, Slot::Away) {
            return true;
        }
        let received = match self.worker.as_ref().and_then(|worker| worker.done.lock().ok()) {
            None => Err(TryRecvError::Disconnected),
            Some(done) => match wait {
                VmWait::UntilBack => done.recv().map_err(|_| TryRecvError::Disconnected),
                VmWait::Look => done.try_recv(),
            },
        };
        match received {
            Ok((sim, frame)) => {
                self.sim = Slot::Here(sim);
                self.ready = Some(frame);
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                bevy::log::error!("the VM's thread died; the world stops");
                self.sim = Slot::Lost;
                self.worker = None;
                true
            }
        }
    }

    pub(super) fn start(&mut self, job: Job, thread: JobThread) {
        let threaded = thread == JobThread::Worker;
        let sim = match std::mem::replace(&mut self.sim, Slot::Away) {
            Slot::Here(sim) => sim,
            other => {
                self.sim = other;
                return;
            }
        };
        if threaded && self.worker.is_none() {
            self.worker = Worker::spawn();
        }
        let (mut sim, job) = match self.worker.as_ref().filter(|_| threaded) {
            Some(worker) => match worker.jobs.send((sim, job)) {
                Ok(()) => return,
                Err(std::sync::mpsc::SendError(back)) => back,
            },
            None => (sim, job),
        };
        self.ready = Some(sim.run(job));
        self.sim = Slot::Here(sim);
    }

    pub(super) fn present(&mut self, gore: u8) -> bool {
        self.changed.clear();
        let Some(mut frame) = self.ready.take() else { return false };
        // Use the time covered by the new view before hand_off changes the presentation step.
        self.listener_velocity = match (self.frame.view, frame.view) {
            (Some(old), Some(new)) if frame.step > 0.0 => (new.location - old.location) / frame.step.clamp(0.0001, 1.0),
            _ => Vector::default(),
        };
        self.shown.tick(&self.frame, &frame, &self.actors, &mut self.changed);
        let mut old = std::mem::take(&mut self.frame);
        frame.carry_from(&mut old);
        if let Some(lines) = frame.particles.level_lines.take() {
            self.level_lines = lines;
        }
        for (actor, now) in frame.actor_changes.drain(..) {
            self.changed.insert(actor);
            self.shown.places.changed(actor, self.actors.get(&actor), &now);
            if now.attachment.is_some() {
                self.attached.insert(actor);
            } else {
                self.attached.remove(&actor);
            }
            self.actors.insert(actor, now);
        }
        if gore > 0 {
            for limb in &frame.render.severed_limbs {
                if let Some(now) = self.actors.get(&limb.actor)
                    && self.shown.places.limb_transition(limb, now)
                {
                    self.changed.insert(limb.actor);
                }
            }
        }
        for (actor, words) in frame.native_changes.drain(..) {
            self.changed.insert(actor);
            self.natives.insert(actor, words);
        }
        self.spare = Some(old);
        self.frame = frame;
        self.presented = true;
        true
    }

    pub fn vm_lost(&self) -> bool {
        matches!(self.sim, Slot::Lost)
    }

    pub(super) fn sim_mut(&mut self) -> Option<&mut Simulation> {
        self.wait(VmWait::UntilBack);
        match &mut self.sim {
            Slot::Here(sim) => Some(sim),
            Slot::Away | Slot::Lost => None,
        }
    }

    pub fn with_vm<R>(&mut self, f: impl FnOnce(&mut Vm<Arc<Loader>>) -> R) -> Option<R> {
        self.sim_mut().map(|sim| f(&mut sim.vm))
    }

    pub fn loader(&self) -> &Arc<Loader> {
        &self.loader
    }

    pub fn actor(&self, actor: ObjectId) -> Option<&ActorSnapshot> {
        self.actors.get(&actor)
    }

    pub fn scale(&self, actor: ObjectId) -> Vector {
        let draw_scale = self.natives.read(actor, classes::Actor::DrawScale);
        self.natives.read(actor, classes::Actor::DrawScale3D).map(|s| s * draw_scale)
    }

    pub fn changed(&self, actor: ObjectId) -> bool {
        self.changed.contains(&actor)
    }

    pub fn place(&self, actor: ObjectId) -> Option<(Vector, Rotator)> {
        self.shown.actor_place(actor, self.actors.get(&actor)?)
    }

    pub fn tick_place(&self, actor: ObjectId) -> Option<(Vector, Rotator)> {
        self.shown.places.newest(actor, self.actors.get(&actor)?)
    }

    pub fn attached(&self, actor: ObjectId) -> bool {
        self.attached.contains(&actor)
    }

    pub fn followed(&self, actor: ObjectId) -> bool {
        self.followed.contains(&actor)
    }

    pub fn pose(&self, actor: ObjectId) -> Option<Option<&ActorPose>> {
        self.frame.poses.get(&actor).map(Option::as_ref)
    }

    pub fn shown_ragdoll(&self, actor: ObjectId) -> Option<std::borrow::Cow<'_, [p2_assets::pose::Frame]>> {
        Some(self.shown.ragdoll(actor, self.frame.ragdolls.get(&actor)?))
    }

    pub(crate) fn canvas_draw(&self, key: DrawKey) -> Option<&CanvasDraw> {
        self.frame.hud.draws.get(&key)
    }

    pub fn fov(&self) -> Option<f32> {
        self.frame.render.fov
    }

    pub fn cutscene(&self) -> bool {
        self.frame.view.as_ref().is_some_and(|view| view.cutscene)
    }

    pub fn drawn(&self, actor: ObjectId) -> bool {
        self.visible.contains(&actor)
    }

    pub fn ragdolled(&self, actor: ObjectId) -> bool {
        self.frame.ragdolls.contains_key(&actor)
    }

    pub fn view_location(&self) -> Option<Vector> {
        self.frame.view.as_ref().map(|view| view.location)
    }

    pub fn view_target_location(&self) -> Option<Vector> {
        if let Some(target) = self.frame.audio.target_location {
            return Some(target);
        }
        let view = self.frame.view.as_ref()?;
        Some(view.actor.and_then(|actor| self.actor(actor)).map_or(view.location, |actor| actor.location))
    }

    pub fn view_bob(&self) -> Option<(ObjectId, f32)> {
        let view = self.frame.view.as_ref()?;
        Some((view.actor?, view.bob_time))
    }

    pub fn eye_to_view_target(&self) -> Option<f32> {
        let view = self.frame.view.as_ref()?;
        Some((self.actor(view.actor?)?.location - view.location).size())
    }

    pub fn origin(&self) -> Vec3 {
        self.origin
    }
}

pub struct PlayedAnimation {
    pub path: Arc<str>,
    pub animation: Arc<MeshAnimation>,
    pub bone_names: Vec<String>,
    pub(super) sequences: HashMap<String, usize>,
}

impl PlayedAnimation {
    pub(super) fn load(vm: &mut Vm<Arc<Loader>>, object: ObjectId, path: &str) -> Option<Arc<Self>> {
        let animation = vm.mesh_animation(object)?;
        let loader = vm.loader();
        let (package, _) = loader.loaded_export_by_path_of_class(path, MeshAnimation::CLASS)?;
        let pkg = &loader.package(package).package;
        let bone_names = animation.bones.iter().map(|b| pkg.name(b.name).to_ascii_lowercase()).collect();
        let sequences = animation.sequences.iter().enumerate().rev().map(|(i, s)| (pkg.name(s.name).to_ascii_lowercase(), i)).collect();
        Some(Arc::new(Self { path: Arc::from(path), animation, bone_names, sequences }))
    }
}

pub struct ChannelPose {
    pub animation: Arc<PlayedAnimation>,
    pub sequence: usize,
    pub time: f32,
    pub looping: bool,
    pub tween: Option<(Arc<[p2_assets::pose::LocalBone]>, f32)>,
}

#[cfg(test)]
include!("../../../p2-tests/unit/p2-bevy-host/play/world/support.rs");
