use std::sync::mpsc::TryRecvError;

use p2_math::{Rotator, Vector};
use super::*;
use super::reveal::RevealHold;
use p2_vm::classes;
mod channel_glide;
mod hand_off;
mod sounds;
mod places;
mod shown;
mod tick_clock;
pub(super) use channel_glide::{ChannelFrom, ChannelTime, glided_time};
pub(super) use sounds::{LoadedSound, loaded_sound, opens};
pub(crate) use places::{BoneFrame, Places, axes_matrix};
pub(crate) use shown::Shown;
pub(crate) use tick_clock::TickClock;
pub(super) use tick_clock::Glide;

/// Retail's owner rule hides the viewer's own pawn from the main view only; mirrors and warp portals still draw it.
/// Ordered from drawn the most to the least.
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
    pub emitters_disabled: Vec<bool>,
    pub look: u64,
    pub glow: u8,
    pub brush: bool,
    /// A vertex mesh actor with neither a `Texture` nor an environment map in its zone or level: retail skips its draw.
    pub vertex_mesh_gated: bool,
}

pub struct ActorPose {
    pub base: Option<ChannelPose>,
    pub blends: Vec<(ChannelPose, f32, Arc<str>)>,
    pub scales: Vec<(Arc<str>, f32)>,
    pub controls: Vec<(Arc<str>, p2_vm::BoneControl)>,
    pub directions: Vec<(Arc<str>, p2_assets::pose::MeshDirection)>,
    pub root_pin: Option<[f32; 3]>,
    pub vertex: Option<VertexChannel>,
}

/// A vertex mesh's first channel: its lower-case sequence name and its frame as a fraction of that sequence.
pub struct VertexChannel {
    pub sequence: Arc<str>,
    pub fraction: f32,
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

#[cfg(test)]
impl ActorSnapshot {
    pub(crate) fn kept_at(location: [f32; 3], on: Option<ObjectId>) -> Self {
        let attachment = on.map(|base| BoneAttachment {
            base,
            bone: Arc::from("cylinder01"),
            bone_id: p2_vm::NameId::NONE,
            relative_location: [0.0, 0.0, 98.0].into(),
            relative_rotation: [0; 3].into(),
        });
        Self {
            location: location.into(),
            rotation: [0; 3].into(),
            time_scale: 1.0,
            gone: false,
            seen: Seen::Everywhere,
            attachment,
            emitters_disabled: Vec::new(),
            look: 0,
            glow: 0,
            brush: false,
            vertex_mesh_gated: false,
        }
    }
}

#[cfg(test)]
impl PlayWorld {
    pub(crate) fn with_actors(actors: impl IntoIterator<Item = (ObjectId, ActorSnapshot)>) -> Self {
        let loader = Arc::new(Loader::new(&std::env::temp_dir(), &[]).expect("an empty folder loads"));
        let mut world = Self::new(Vm::new(Arc::clone(&loader)), loader, Vec3::ZERO, None, Vec::new(), PathBuf::new());
        world.actors.extend(actors);
        world
    }

    pub(crate) fn present_step(&mut self, step: f32) {
        (self.frame.step, self.frame_time) = (step, step);
    }

    pub(crate) fn read_pose(&mut self, actor: ObjectId, pose: Option<ActorPose>) {
        self.frame.poses.insert(actor, pose);
    }
}

pub struct PlayWorld {
    pub(super) sim: Slot,
    pub(super) worker: Option<Worker>,
    pub(super) loader: Arc<Loader>,
    pub(super) frame: VmFrame,
    pub(super) ready: Option<VmFrame>,
    pub(super) presented: bool,
    pub(super) reveal: Option<RevealHold>,
    pub(super) spare: Option<VmFrame>,
    pub(super) actors: FxHashMap<ObjectId, ActorSnapshot>,
    pub(crate) natives: p2_vm::native::Mirror,
    pub(super) changed: FxHashSet<ObjectId>,
    pub(crate) shown: Shown,
    pub(super) attached: FxHashSet<ObjectId>,
    pub(super) canvas_models: FxHashMap<ObjectId, CanvasModel>,
    pub(super) origin: Vec3,
    pub(super) followed: FxHashSet<ObjectId>,
    pub(super) visible: FxHashSet<ObjectId>,
    pub(super) watched: FxHashSet<ObjectId>,
    pub(crate) wants_forces: bool,
    pub(crate) beam_tags: Vec<((ObjectId, usize), Vec<String>)>,
    pub(crate) finished: Vec<ObjectId>,
    pub(crate) movie_status: Vec<MovieStatus>,
    pub(super) seconds: f32,
    pub(super) fresh: bool,
    /// This frame's own step, so what the host moves itself (particles) moves every frame, not every presented tick.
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

pub(super) fn glided_bones(from: &[p2_assets::pose::Frame], to: &[p2_assets::pose::Frame], t: f32) -> Vec<p2_assets::pose::Frame> {
    if from.len() != to.len() {
        return to.to_vec();
    }
    let mix = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    let length = |v: [f32; 3]| v.iter().map(|c| c * c).sum::<f32>().sqrt();
    let turned = |a: [f32; 3], b: [f32; 3]| {
        let between = mix(a, b);
        let (wanted, has) = (length(a) + (length(b) - length(a)) * t, length(between));
        if has > 0.0 { between.map(|c| c * wanted / has) } else { b }
    };
    from.iter().zip(to).map(|(a, b)| p2_assets::pose::Frame { axes: [0, 1, 2].map(|i| turned(a.axes[i], b.axes[i])), origin: mix(a.origin, b.origin) }).collect()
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
        vm: Vm<Arc<Loader>>,
        loader: Arc<Loader>,
        center: Vec3,
        player: Option<(ObjectId, Option<ObjectId>)>,
        zone_actors: Vec<Option<ObjectId>>,
        music_dir: PathBuf,
    ) -> Self {
        let (player, player_pawn) = (player.map(|(controller, _)| controller), player.and_then(|(_, pawn)| pawn));
        let seen = vm.object_ids().count();
        let lights = vm.object_ids().filter(|&actor| vm.store.read_or(actor, classes::Actor::bDynamicLight, false)).collect();
        let fluid_surfaces = vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::FluidSurfaceInfo) && !vm.store.is_deleted(actor)).collect();
        let glows = vm.object_ids().filter(|&actor| glows(&vm, actor)).collect();
        let corona_lights: Vec<ObjectId> = vm.object_ids().filter(|&actor| crate::actors::corona_skin(&vm, actor).is_some()).collect();
        let corona_quads = corona_lights.iter().copied().filter(|&actor| crate::actors::is_corona(&vm, actor)).collect();
        let volumes = vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::Volume) && !vm.store.is_deleted(actor)).collect();
        let switches = vm
            .object_ids()
            .filter(|&object| vm.store.is_a(object, Kind::MaterialSwitch))
            .map(|object| (object, vm.store.object(object).class.map(|_| vm.store.read_or(object, classes::Modifier::Material, None))))
            .collect();
        let warps = vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::WarpZoneInfo) && !vm.store.is_deleted(actor)).collect();
        let sky_fallback = vm.actors().find(|&actor| vm.store.is_a(actor, Kind::SkyZoneInfo) && !vm.store.is_deleted(actor));
        let mut sim = Simulation {
            vm,
            player,
            player_pawn,
            view: None,
            seen,
            recent: Default::default(),
            recent_read: Vec::new(),
            logged: FxHashSet::default(),
            lights,
            glows,
            light_clock: Default::default(),
            volumes,
            switches,
            fluid_surfaces,
            corona_lights,
            corona_quads,
            actor_zones: Default::default(),
            render_marks: Default::default(),
            posed: FxHashSet::default(),
            animations: FxHashMap::default(),
            sequences: FxHashMap::default(),
            emitter_values: Default::default(),
            beam_actors: Default::default(),
            sent: FxHashMap::default(),
            quiet: Default::default(),
            mirrored: FxHashMap::default(),
            mark: 0,
            time_dilation: 0,
            cull_volume: None,
            reads: [0; 3],
            reads_by_class: FxHashMap::default(),
            lower_names: FxHashMap::default(),
            settings_sent: false,
            zone_actors,
            zone_fogs_sent: Vec::new(),
            warps,
            warp_links_sent: Vec::new(),
            sky_fallback,
            sky_sent: None,
            music_dir,
            songs: FxHashMap::default(),
            zone_keys: Vec::new(),
            reverb_choice: Default::default(),
            ambient_paths: FxHashMap::default(),
            sound_paths: FxHashSet::default(),
            work_since: None,
            work_second: Default::default(),
            census_at: None,
            hud_drawn: Vec::new(),
            view_key: Default::default(),
            hud_kept: Arc::default(),
            hud_view: None,
            hud_looks: FxHashMap::default(),
            unmeshed: Default::default(),
            emitterless: Default::default(),
            quit: false,
        };
        sim.vm.store.log_writes();
        Self {
            sim: Slot::Here(Box::new(sim)),
            worker: None,
            loader,
            frame: VmFrame::default(),
            ready: None,
            presented: false,
            reveal: None,
            spare: None,
            actors: FxHashMap::default(),
            natives: p2_vm::native::Mirror::default(),
            changed: FxHashSet::default(),
            shown: Shown::default(),
            attached: FxHashSet::default(),
            canvas_models: FxHashMap::default(),
            origin: -center,
            followed: FxHashSet::default(),
            wants_forces: false,
            beam_tags: Vec::new(),
            finished: Vec::new(),
            movie_status: Vec::new(),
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

    pub(super) fn present(&mut self) -> bool {
        self.changed.clear();
        let Some(mut frame) = self.ready.take() else { return false };
        self.shown.tick(&self.frame, &frame, &self.actors, &mut self.changed);
        let mut old = std::mem::take(&mut self.frame);
        frame.kept.carry_from(&mut old.kept);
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
        for (actor, words) in frame.native_changes.drain(..) {
            self.changed.insert(actor);
            self.natives.insert(actor, words);
        }
        self.canvas_models.extend(frame.canvas_models.drain(..));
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

    /// `DrawScale3D` times `DrawScale` as the last frame left them.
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

    pub fn canvas_mesh(&self, actor: ObjectId) -> Option<&CanvasMesh> {
        match self.canvas_models.get(&actor) {
            Some(CanvasModel::Skeletal(mesh)) => Some(mesh),
            _ => None,
        }
    }

    pub fn canvas_static(&self, actor: ObjectId) -> Option<&MeshActor> {
        match self.canvas_models.get(&actor) {
            Some(CanvasModel::Static(model)) => Some(model),
            _ => None,
        }
    }

    pub fn fov(&self) -> Option<f32> {
        self.frame.fov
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

    pub fn view_target_velocity(&self) -> Vector {
        self.frame.view.as_ref().and_then(|view| view.actor).map_or(Vector::default(), |actor| self.natives.read(actor, classes::Actor::Velocity))
    }

    pub fn view_target_location(&self) -> Option<Vector> {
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
        let (package, _) = loader.loaded_export_by_path_of_class(path, "MeshAnimation")?;
        let pkg = &loader.package(package).package;
        let bone_names = animation.bones.iter().map(|b| pkg.name(b.name).to_ascii_lowercase()).collect();
        // Of two sequences with one name the first plays, as the scripts' own lookup finds it.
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
