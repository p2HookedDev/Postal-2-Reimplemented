use std::any::TypeId;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use bevy::app::{App, AppExit, First, Last, Plugin, PostUpdate, Startup, Update};
use bevy::asset::{AssetEventSystems, Assets};
use bevy::audio::{
    AudioPlayer, AudioSink, AudioSinkPlayback, PlaybackSettings, Volume,
};
use bevy::camera::Camera;
use bevy::camera::visibility::{ViewVisibility, Visibility, VisibleEntities};
use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
use bevy::ecs::prelude::{
    ChildOf, Commands, Component, Entity, Has, Local, MessageReader, MessageWriter, Query, Res, ResMut, Resource, SystemSet, With,
    Without,
};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::SystemParam;
use bevy::ecs::world::EntityWorldMut;
use bevy::math::Vec3;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::time::Time;
use bevy::transform::TransformSystems;
use bevy::transform::components::Transform;
use p2_assets::MeshAnimation;
use p2_bevy_assets::to_bevy;
use p2_package::Loader;
use p2_particles::{ActorForce, EmitterProperties};
use p2_unreal::{
    CanvasItem, HostCommand, KeyChange, Kind, MusicCommand, ObjectId, ParticleCommand, PlayedSound, ProjectorEvent, Vm,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::actors::{
    BoneAttachment, EmitterActor, MeshActor, ProjectorActor, SkeletalActor, actor_look, bone_attachment, emitter_actor,
    emitter_properties, emitters_disabled, location_rotation, mesh_actor, projector_actor, skeletal_actor,
};
use p2_render::lighting::actor_light::{ActorLightCache, ActorLit};
use p2_render::world::components::FollowBone;
use p2_render::world::components::{ActorModel, CanvasDrawn, FollowActor, Mirrored, OverlayLook, SceneView, StaticActor, StaticMeshLod};
use p2_render::world::view::{MoversSeen, ShadowOnly};
use p2_host::frame_times::{FrameTimes, VmProfile, end_frame};

pub(crate) mod photo;
mod reveal;
mod simulation_clock;
use simulation_clock::{SimulationClock, TickBatch};
mod vm_thread;
mod world;
mod sound;
mod statics;

use p2_unreal::Pointer;
pub use reveal::SpawnsPending;
pub(crate) use reveal::{RevealHold, PREPARED_PROGRESS};
pub use vm_thread::*;
pub use world::*;
use sound::{AUDIO_MAX_RADIUS_MULTIPLIER, ambient_gain, pitch_factor};
pub(crate) use sound::MovieSound;
pub(crate) use statics::LevelStatics;
pub(crate) use vm_thread::{keep_changed_configs, song_reader};

const MAX_STEP: f32 = 0.1;


const STEP_FRAMES: usize = 12;

/// Call before the app is built, as `TaskPoolPlugin` keeps the pool made here.
pub fn init_script_stacks() {
    let threads = (bevy::tasks::available_parallelism() / 2).max(1);
    bevy::tasks::ComputeTaskPool::get_or_init(|| {
        bevy::tasks::TaskPoolBuilder::new().num_threads(threads).stack_size(p2_unreal::SCRIPT_STACK).thread_name("Compute Task Pool".into()).build()
    });
}

pub struct PlayPlugin;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum PlaySystems {
    Input,
    Tick,
    Placed,
    Present,
}

#[derive(Resource, Default)]
pub struct PlayerInput {
    pub playing: bool,
    pub held: Vec<&'static str>,
    pub key_events: Vec<(&'static str, bool)>,
    pub mouse: [f32; 2],
    pub typed: String,
    pub cursor: Option<[f32; 2]>,
    pub toggle_fullscreen: bool,
}

impl Plugin for PlayPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(sound::SoundPlugin);
        app.init_resource::<Play>()
            .init_resource::<SpawnsPending>()
            .init_resource::<FrameTimes>()
            .init_resource::<PlayerInput>()
            .configure_sets(Update, (PlaySystems::Input, PlaySystems::Tick).chain())
            .configure_sets(Update, PlaySystems::Placed.in_set(PlaySystems::Tick).after(follow_actors).before(sound::SoundSystems::Mix))
            .add_systems(First, end_frame)
            .add_systems(Last, finish_saves_on_exit)
            .add_systems(
                Update,
                (gather_input, hand_off, publish_frame_facts, publish_zone_fogs, publish_scene_links, look_ahead, publish_frame_lights, publish_actor_frames, follow_actors)
                    .chain()
                    .in_set(PlaySystems::Tick)
                    .after(sound::SoundSystems::Stop)
                    .before(sound::SoundSystems::Mix),
            )
            .add_systems(Update, photo::request_screenshot.after(hand_off).in_set(PlaySystems::Tick))
            .add_systems(Update, reveal::release_reveal.before(PlaySystems::Tick))
            .configure_sets(PostUpdate, PlaySystems::Present.before(AssetEventSystems).before(TransformSystems::Propagate));
    }
}

fn finish_saves_on_exit(mut exits: MessageReader<AppExit>) {
    if exits.read().next().is_some() {
        crate::saves::finish_writes();
    }
}

#[derive(Resource)]
pub struct Play {
    world: Option<PlayWorld>,
    retaining_scene: bool,
    generation: u64,
    pub threaded: bool,
    canvas: HudCanvas,
    clock: StepClock,
    frame_clock: StepClock,
    unstepped: f32,
    pub smooth_step: bool,
    waited: f32,
    fixed: Option<SimulationClock>,
    backlog: InputBacklog,
    look: LookAhead,
}

/// The hidden actor copies that build pipelines during loading; play's own queries skip them.
#[derive(Component, Clone)]
pub(crate) struct PipelineProxy;

struct QueuedKey {
    key: &'static str,
    change: KeyChange,
    motion_before: [f32; 2],
}

#[derive(Default)]
struct InputBacklog {
    first_input: Option<Instant>,
    typed: String,
    key_events: Vec<QueuedKey>,
    mouse: [f32; 2],
    toggle_fullscreen: bool,
}

impl InputBacklog {
    fn total_motion(&self) -> [f32; 2] {
        self.key_events.iter().fold(self.mouse, |sum, event| [0, 1].map(|i| sum[i] + event.motion_before[i]))
    }

    fn drop_held_input(&mut self) {
        self.first_input = None;
        self.mouse = [0.0; 2];
        self.typed.clear();
        self.key_events.retain_mut(|event| {
            event.motion_before = [0.0; 2];
            event.change == KeyChange::Release
        });
    }
}

impl Default for Play {
    fn default() -> Self {
        Self {
            world: None,
            retaining_scene: false,
            generation: 0,
            threaded: true,
            canvas: HudCanvas { size: [1024.0, 768.0], hud_inset: 0.0, window_pixels: [0, 0], frame_seconds: 0.0 },
            clock: StepClock::default(),
            frame_clock: StepClock::default(),
            unstepped: 0.0,
            smooth_step: true,
            waited: 0.0,
            fixed: std::env::args_os().any(|arg| arg == "-fixedvm").then(SimulationClock::default),
            backlog: InputBacklog::default(),
            look: LookAhead::default(),
        }
    }
}

#[derive(Default)]
struct StepClock {
    recent: std::collections::VecDeque<f32>,
}

impl StepClock {
    fn step(&mut self, delta: f32) -> f32 {
        if self.recent.len() == STEP_FRAMES {
            self.recent.pop_front();
        }
        self.recent.push_back(delta.min(MAX_STEP));
        self.recent.iter().sum::<f32>() / self.recent.len() as f32
    }
}

#[derive(Clone, Copy)]
enum TurnSample {
    Controller(p2_math::Rotator),
    View(p2_math::Rotator),
}

#[derive(Default)]
struct LookAhead {
    in_flight: [f32; 2],
    samples: [std::collections::VecDeque<f32>; 2],
    seen: Option<TurnSample>,
    viewer: Option<ObjectId>,
}

const LOOK_SAMPLES: usize = 5;
const LOOK_OUTLIERS: usize = 1;
const LOOK_MIN_COUNTS: f32 = 1.0;
const LOOK_AGREEMENT: f32 = 0.1;
/// The pitch the look ahead stops at, down and up: `PlayerController` keeps the view's within it (unverified).
const LOOK_PITCH_LIMITS: [i32; 2] = [-16384, 18000];

fn shortest_turn(from: i32, to: i32) -> i32 {
    i32::from(to.wrapping_sub(from) as i16)
}

impl LookAhead {
    fn track_in_flight(&mut self, sent: [f32; 2], shown: Option<&VmFrame>, inline: bool) {
        if let Some(frame) = shown && let Some(view) = &frame.view {
            let counts = if inline { sent } else { self.in_flight };
            self.learn(view, frame.unshaken, frame.takes_mouse_look().then_some(counts));
        }
        self.in_flight = if inline { [0.0; 2] } else { sent };
    }

    fn learn(&mut self, view: &p2_unreal::PlayerView, unshaken: Option<p2_math::Rotator>, counts: Option<[f32; 2]>) {
        let viewer = view.actor;
        // A view from behind orbits its target, so turning it ahead of its place would swing the target off centre.
        let keeps_game_turn = view.behind || view.interpolating;
        if self.viewer != viewer || keeps_game_turn {
            *self = Self { in_flight: self.in_flight, viewer, ..Self::default() };
        }
        let Some(counts) = counts.filter(|_| !keeps_game_turn) else {
            self.seen = None;
            return;
        };
        let turn = unshaken.map_or(TurnSample::View(view.rotation), TurnSample::Controller);
        let Some(before) = self.seen.replace(turn) else { return };
        let ((TurnSample::Controller(before), TurnSample::Controller(now))
            | (TurnSample::View(before), TurnSample::View(now))) = (before, turn)
        else { return };
        let turns = [shortest_turn(before.yaw, now.yaw), shortest_turn(before.pitch, now.pitch)];
        for ((samples, counts), turn) in self.samples.iter_mut().zip(counts).zip(turns) {
            if counts.abs() >= LOOK_MIN_COUNTS {
                if samples.len() == LOOK_SAMPLES {
                    samples.pop_front();
                }
                samples.push_back(turn as f32 / counts);
            }
        }
    }

    fn scale(samples: &std::collections::VecDeque<f32>) -> f32 {
        if samples.len() < LOOK_SAMPLES {
            return 0.0;
        }
        let mut sorted: [f32; LOOK_SAMPLES] = std::array::from_fn(|i| samples[i]);
        sorted.sort_by(f32::total_cmp);
        let median = sorted[LOOK_SAMPLES / 2];
        let agree = sorted.iter().filter(|&&sample| (sample - median).abs() <= median.abs() * LOOK_AGREEMENT).count();
        if agree + LOOK_OUTLIERS >= LOOK_SAMPLES { median } else { 0.0 }
    }

    fn ahead(&self, rotation: p2_math::Rotator, glided: p2_math::Rotator, waiting: [f32; 2]) -> p2_math::Rotator {
        let scales = [0, 1].map(|i| Self::scale(&self.samples[i]));
        if scales == [0.0; 2] {
            return glided;
        }
        let [yaw, pitch] = [0, 1].map(|i| (scales[i] * (self.in_flight[i] + waiting[i])) as i32);
        let axes = |rotation: p2_math::Rotator| [rotation.yaw, rotation.pitch];
        let [base_yaw, base_pitch] = [0, 1].map(|i| if scales[i] == 0.0 { axes(glided)[i] } else { axes(rotation)[i] });
        let level = shortest_turn(0, base_pitch);
        let [down, up] = LOOK_PITCH_LIMITS;
        p2_math::Rotator { yaw: base_yaw.wrapping_add(yaw), pitch: (level + pitch).clamp(down.min(level), up.max(level)), ..rotation }
    }
}

impl Play {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub fn set(&mut self, world: Option<PlayWorld>) {
        self.world = world;
        self.retaining_scene = false;
        self.generation += 1;
        self.clock = StepClock::default();
        self.frame_clock = StepClock::default();
        self.unstepped = 0.0;
        self.waited = 0.0;
        if let Some(clock) = &mut self.fixed {
            *clock = SimulationClock::default();
        }
        self.backlog = InputBacklog::default();
        self.look = LookAhead::default();
    }

    pub fn world(&self) -> Option<&PlayWorld> {
        self.world.as_ref()
    }

    pub fn world_mut(&mut self) -> Option<&mut PlayWorld> {
        self.world.as_mut()
    }

    pub fn take_vm(&mut self) -> Option<Vm<Arc<Loader>>> {
        let mut world = self.world.take()?;
        self.retaining_scene = true;
        self.generation += 1;
        world.wait(VmWait::UntilBack);
        match world.sim {
            Slot::Here(sim) => Some(sim.vm),
            Slot::Away | Slot::Lost => None,
        }
    }

    pub fn wait_for_tick(&mut self) {
        if let Some(world) = self.world.as_mut() {
            world.wait(VmWait::UntilBack);
        }
    }

    pub fn canvas(&self) -> HudCanvas {
        self.canvas
    }

    pub fn set_canvas_size(&mut self, size: [f32; 2]) {
        self.canvas.size = size;
    }

    pub fn set_hud_inset(&mut self, inset: f32) {
        self.canvas.hud_inset = inset;
    }

    pub fn set_window_pixels(&mut self, pixels: [u32; 2]) {
        self.canvas.window_pixels = pixels;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HudCanvas {
    pub size: [f32; 2],
    pub hud_inset: f32,
    pub window_pixels: [u32; 2],
    pub frame_seconds: f32,
}

#[derive(SystemParam)]
struct PlayCameras<'w, 's> {
    views: Query<'w, 's, &'static mut SceneView>,
    overlay_look: ResMut<'w, OverlayLook>,
}

impl PlayCameras<'_, '_> {
    fn look(&mut self, world: &PlayWorld, look: &LookAhead, waiting: [f32; 2], playing: bool) {
        let view = world.frame.view.filter(|_| playing);
        let held = world.frame.hud.view.or(world.frame.view).filter(|_| playing).map(|view| SceneView::look_from(view.location, view.rotation, world.origin)).map(|game| Transform::from_translation(game.position).with_rotation(game.rotation));
        if self.overlay_look.0 != held {
            self.overlay_look.0 = held;
        }
        let Some(view) = view else { return };
        let (location, rotation) = world.shown.view((view.location, view.rotation));
        let rotation = if world.frame.takes_mouse_look() { look.ahead(view.rotation, rotation, waiting) } else { rotation };
        let shown = SceneView::look_from(location, rotation, world.origin);
        for mut scene_view in &mut self.views {
            if scene_view.position != shown.position || scene_view.rotation != shown.rotation {
                *scene_view = shown;
            }
        }
    }
}

#[derive(SystemParam)]
struct DrawnActors<'w, 's> {
    models: Query<'w, 's, (Entity, &'static FollowActor, Option<&'static ChildOf>, &'static ViewVisibility), Without<PipelineProxy>>,
    attached: Query<'w, 's, (Entity, &'static FollowBone, Option<&'static ChildOf>)>,
    cameras: Query<'w, 's, (&'static Camera, &'static VisibleEntities)>,
    shadow_only: Res<'w, ShadowOnly>,
    movers: Res<'w, MoversSeen>,
    mark_sight: MarkSight<'w, 's>,
    drawn_entities: Local<'s, DrawnEntities>,
}

#[derive(Default)]
struct DrawnEntities {
    at: Vec<Option<Entity>>,
    filled: Vec<usize>,
    clashed: bool,
}

impl DrawnEntities {
    fn fill(&mut self, seen: &[&[Entity]]) {
        for index in self.filled.drain(..) {
            self.at[index] = None;
        }
        self.clashed = false;
        for &entity in seen.iter().copied().flatten() {
            let index = entity.index_u32() as usize;
            if index >= self.at.len() {
                self.at.resize(index + 1, None);
            }
            match self.at[index] {
                Some(held) if held != entity => self.clashed = true,
                Some(_) => {}
                None => {
                    self.at[index] = Some(entity);
                    self.filled.push(index);
                }
            }
        }
    }

    fn holds(&self, seen: &[&[Entity]], entity: Entity) -> bool {
        if self.clashed {
            return seen.iter().any(|meshes| meshes.binary_search(&entity).is_ok());
        }
        self.at.get(entity.index_u32() as usize).is_some_and(|held| *held == Some(entity))
    }
}

/// Not `ViewVisibility`, which shadow cascades set too: modern shadows must not change `LastRenderTime`.
fn camera_drew(drawn: &DrawnEntities, seen: &[&[Entity]], shadow_only: &bevy::ecs::entity::EntityHashSet, entity: Entity, root: Option<Entity>) -> bool {
    !shadow_only.contains(&root.unwrap_or(entity)) && drawn.holds(seen, entity)
}

fn gather_input(time: Res<Time>, mut play: ResMut<Play>, mut input: ResMut<PlayerInput>) {
    let play = &mut *play;
    play.canvas.frame_seconds = time.delta_secs();
    let Some(world) = play.world.as_mut() else { return };
    if let Some(clock) = &mut play.fixed {
        clock.advance(time.delta());
    } else {
        play.waited += time.delta_secs();
    }
    if input.playing && (input.mouse != [0.0; 2] || !input.key_events.is_empty() || !input.typed.is_empty()) {
        play.backlog.first_input.get_or_insert_with(Instant::now);
    }
    play.backlog.typed.push_str(&std::mem::take(&mut input.typed));
    // A key can open or close a menu. Earlier motion belongs to the previous input mode.
    for (key, pressed) in input.key_events.drain(..) {
        let change = if pressed { KeyChange::Press } else { KeyChange::Release };
        play.backlog.key_events.push(QueuedKey { key, change, motion_before: std::mem::take(&mut play.backlog.mouse) });
    }
    play.backlog.toggle_fullscreen |= std::mem::take(&mut input.toggle_fullscreen);
    let motion = std::mem::take(&mut input.mouse);
    play.backlog.mouse = [0, 1].map(|i| play.backlog.mouse[i] + motion[i]);
    let frame_step = if play.smooth_step { play.frame_clock.step(time.delta_secs()) } else { time.delta_secs().min(MAX_STEP) };
    if play.fixed.is_none() {
        play.unstepped += frame_step;
    }
    world.shown.frame(frame_step);
    world.frame_time = frame_step;
}

fn hand_off(mut times: ResMut<FrameTimes>, mut play: ResMut<Play>, input: Res<PlayerInput>, drawn: DrawnActors, sources: Res<sound::SoundSources>, settings: Option<Res<p2_host::settings::Settings>>) {
    let (threaded, canvas) = (play.threaded, play.canvas);
    let play = &mut *play;
    let Some(world) = play.world.as_mut() else { return };
    let held = world.holding();
    if held || !world.wait(VmWait::Look) {
        if held {
            play.waited = 0.0;
            if let Some(clock) = &mut play.fixed {
                *clock = SimulationClock::default();
            }
            play.backlog.drop_held_input();
            world.frame.diagnostics.timing = None;
            world.frame_time = 0.0;
        }
        world.changed.clear();
        world.frame.step = 0.0;
        world.fresh = false;
        return;
    }
    let inline = !threaded || !world.presented;
    let batch = if let Some(clock) = &mut play.fixed {
        times.vm_dropped += clock.drain_dropped();
        clock.take()
    } else {
        let waited = std::mem::take(&mut play.waited);
        let step = if play.smooth_step { play.clock.step(waited) } else { waited.min(MAX_STEP) };
        Some(TickBatch { step, count: 1 })
    };
    let sent = batch.map_or([0.0; 2], |_| play.backlog.total_motion());
    let mut job = batch.map(|batch| {
        let mut job = next_job(world, drawn, &input, &mut play.backlog, &times, batch, canvas);
        if sources.generation == play.generation {
            job.sounding.extend_from_slice(&sources.actors);
            job.watched.extend_from_slice(&sources.zone_owners);
        }
        job
    });
    if inline
        && world.frame.kept.travel.is_none()
        && let Some(job) = job.take()
    {
        world.start(job, JobThread::Main);
    }
    let gore = settings.as_deref().map_or(0, |settings| settings.modern_level(p2_host::settings::ModernLevel::Gore));
    let new = world.present(gore);
    world.fresh = new;
    if world.weapon_shot().is_some() && p2_host::trace_sink::is_collecting() {
        use p2_host::trace_sink::counter;
        use p2_render::world::frame_facts::Glow;
        let flashes = world.frame.lights.glows.iter().filter(|glow| matches!(glow.kind, Glow::Flash { .. } | Glow::ShotFlash(_)));
        counter("shot frame flashes", flashes.count() as f64);
        let effects = world.frame.audio.commands.iter().filter(|command| matches!(command, AudioCommand::Sound(..)));
        counter("shot frame sounds", effects.count() as f64);
        counter("shot frame hits", world.person_hits().len() as f64);
    }
    if world.frame.kept.travel.is_none()
        && let Some(job) = job
    {
        world.start(job, JobThread::Worker);
    }
    play.look.track_in_flight(sent, new.then_some(&world.frame), inline);
    if !new {
        world.frame.step = 0.0;
        return;
    }
    times.vm_steps += world.frame.steps;
    times.add_vm(&mut world.frame.diagnostics.times, &mut world.frame.diagnostics.profile);
    world.seconds += world.frame.step;
    if play.fixed.is_none() {
        world.frame.step = std::mem::take(&mut play.unstepped).min(MAX_STEP);
    }
}

fn look_ahead(play: Res<Play>, input: Res<PlayerInput>, mut play_cameras: PlayCameras) {
    if let Some(world) = play.world.as_ref() {
        play_cameras.look(world, &play.look, play.backlog.total_motion(), input.playing);
    }
}

fn next_job(world: &mut PlayWorld, drawn: DrawnActors, input: &PlayerInput, backlog: &mut InputBacklog, times: &FrameTimes, batch: TickBatch, canvas: HudCanvas) -> Job {
    let submitted = Instant::now();
    let DrawnActors { models, attached, cameras: drawing_cameras, shadow_only, movers, mut mark_sight, mut drawn_entities } = drawn;
    world.followed.clear();
    world.visible.clear();
    let mut meshes: Vec<&[Entity]> = drawing_cameras.iter().filter(|(camera, _)| camera.is_active).map(|(_, seen)| seen.get(TypeId::of::<Mesh3d>())).collect();
    meshes.push(&movers.drawn);
    drawn_entities.fill(&meshes);
    let drew = |entity, parent: Option<&ChildOf>| camera_drew(&drawn_entities, &meshes, &shadow_only.0, entity, parent.map(ChildOf::parent));
    let mut frame = world.spare.take().unwrap_or_default();
    let JobBuffers { mut held, mut followed, visible: mut seen, mut casting, mut placed, mut watched, mut sounding } = std::mem::take(&mut frame.job_buffers);
    casting.clear();
    for (entity, follow, parent, in_a_view) in &models {
        world.followed.insert(follow.actor);
        if drew(entity, parent) {
            world.visible.insert(follow.actor);
        } else if in_a_view.get() {
            casting.insert(follow.actor);
        }
    }
    followed.clear();
    followed.extend(&world.followed);
    followed.extend(attached.iter().flat_map(|(_, follow, _)| [follow.base, follow.actor]));
    seen.clear();
    seen.extend(&world.visible);
    seen.extend(attached.iter().filter(|&(entity, _, parent)| drew(entity, parent)).map(|(_, follow, _)| follow.actor));
    let sight = mark_sight.frame_sight(world.show_flags());
    mark_sight.drawn_elsewhere(world, sight.as_ref(), &mut seen);
    placed.clear();
    world.shown.places.tell(&world.visible, &mut placed);
    held.clear();
    held.extend_from_slice(&input.held);
    watched.clear();
    watched.extend(world.watched.iter().copied());
    sounding.clear();
    Job {
        submitted,
        first_input: backlog.first_input.take(),
        frame,
        batch,
        playing: input.playing,
        held,
        mouse: std::mem::take(&mut backlog.mouse),
        typed: std::mem::take(&mut backlog.typed),
        key_events: std::mem::take(&mut backlog.key_events),
        toggle_fullscreen: std::mem::take(&mut backlog.toggle_fullscreen),
        cursor: input.cursor,
        canvas,
        followed,
        visible: seen,
        casting,
        placed,
        watched,
        sounding,
        emitter_reports: std::mem::take(&mut world.emitter_reports),
        vm_profile: times.vm_profile,
        movie_status: std::mem::take(&mut world.movie_status),
        sight,
    }
}

#[derive(SystemParam)]
pub(crate) struct StaticSections<'w, 's> {
    meshes: ResMut<'w, Assets<Mesh>>,
    sections: Query<'w, 's, (&'static mut Mesh3d, Option<(&'static mut ActorLit, &'static mut ActorLightCache)>)>,
}

impl StaticSections<'_, '_> {
    pub(crate) fn resize(&mut self, entity: Entity, previous: p2_math::Vector, follow: &FollowActor) {
        use crate::actors::mirrored_scale;
        let Ok((mut section, lighting)) = self.sections.get_mut(entity) else { return };
        if mirrored_scale(previous) != mirrored_scale(follow.scale)
            && let Some(copy) = self.meshes.get(&section.0).cloned().and_then(|mesh| mesh.with_inverted_winding().ok())
        {
            section.0 = self.meshes.add(copy);
        }
        if let Some((mut lit, mut cache)) = lighting {
            lit.resize_static_mesh(&mut cache, follow.scale, follow.pre_pivot);
        }
    }
}

fn follow_actors(
    mut commands: Commands,
    play: Res<Play>,
    mut times: ResMut<FrameTimes>,
    mut models: Query<(Entity, &mut FollowActor, &mut Transform, &mut Visibility, Option<&StaticMeshLod>, Has<Mirrored>, Has<StaticActor>), (Without<SceneView>, Without<CanvasDrawn>)>,
    mut sections: StaticSections,
    roots: Query<(Entity, &ActorModel)>,
    mut last_view: Local<Option<(bool, Option<p2_math::Vector>)>>,
) {
    let started = Instant::now();
    let Some(world) = &play.world else {
        *last_view = None;
        return;
    };
    let actors_shown = p2_unreal::show_bit_on(world.show_flags(), p2_unreal::SHOW_ACTORS);
    let viewer = world.frame.view.as_ref().and_then(|view| world.actor(view.actor?)).map(|viewer| viewer.location);
    let previous = last_view.replace((actors_shown, viewer));
    let flipped = previous.is_none_or(|(shown, _)| shown != actors_shown);
    let viewer_still = previous.is_some_and(|(_, location)| location == viewer);
    for (entity, model) in &roots {
        if world.is_gone(model.0) {
            commands.entity(entity).despawn();
        }
    }
    for (entity, mut follow, mut transform, mut shown, lod, was_mirrored, fixed) in &mut models {
        let resync = flipped || follow.is_added() || world.changed(follow.actor) || world.shown.places.glides(follow.actor);
        if (lod.is_none() || (viewer_still && !world.attached(follow.actor))) && !resync {
            continue;
        }
        let Some(actor) = world.actor(follow.actor) else { continue };
        let distance = || viewer.map(|viewer| (actor.location - viewer).size());
        let mirrored = actor.seen == Seen::InChildScenes;
        let hidden = actor.gone || actor.vertex_mesh_gated || actor.seen == Seen::Nowhere || !(actors_shown || actor.brush) || lod.is_some_and(|lod| !lod.drawn_at(distance()));
        shown.set_if_neq(if hidden { Visibility::Hidden } else { Visibility::Inherited });
        if mirrored != was_mirrored {
            if mirrored {
                commands.entity(entity).try_insert(Mirrored);
            } else {
                commands.entity(entity).try_remove::<Mirrored>();
            }
        }
        if !resync && fixed && !world.attached(follow.actor) {
            continue;
        }
        let scale = world.scale(follow.actor);
        let pre_pivot = world.natives.read(follow.actor, p2_unreal::classes::Actor::PrePivot);
        if follow.scale != scale || follow.pre_pivot != pre_pivot {
            let previous = follow.scale;
            follow.scale = scale;
            follow.pre_pivot = pre_pivot;
            if follow.skeletal.is_none() {
                sections.resize(entity, previous, &follow);
            }
        }
        if let Some((location, rotation)) = world.place(follow.actor) {
            transform.set_if_neq(follow.transform(location, rotation));
        }
    }
    times.add("follow actors", started);
}

fn publish_actor_frames(
    play: Res<Play>,
    mut generation: Local<Option<u64>>,
    mut lit: Query<(bevy::ecs::change_detection::Ref<ActorLit>, &mut p2_render::lighting::actor_light::ActorFrame, Option<&CanvasDrawn>), Without<PipelineProxy>>,
) {
    use p2_render::lighting::actor_light::{ActorFrame, ActorPlace, LightBase};
    let world = play.world();
    let reset = generation.replace(play.generation()) != Some(play.generation());
    for (lit, mut frame, canvas) in &mut lit {
        if let Some(draw) = canvas {
            let call = world.and_then(|world| world.canvas_draw((lit.actor, draw.0)));
            frame.set_if_neq(call.map(CanvasDraw::light_frame).unwrap_or_default());
            continue;
        }
        if !reset && !lit.is_changed() && !frame.is_added() && frame.base.is_none() && !world.is_some_and(|world| world.changed(lit.actor)) {
            continue;
        }
        let actor = world.and_then(|world| world.actor(lit.actor));
        let place = world.and_then(|world| world.tick_place(lit.actor));
        frame.set_if_neq(ActorFrame {
            place: actor.zip(place).map(|(actor, (location, rotation))| ActorPlace { location, rotation, glow: actor.glow }),
            base: actor.and_then(|actor| actor.attachment.as_ref().map(|_| LightBase::World)),
        });
    }
}

fn publish_frame_lights(play: Res<Play>, frame: ResMut<p2_render::lighting::bsp_light::FrameLights>, mut lights: Local<Vec<p2_render_cpu::MeshLight>>) {
    lights.clear();
    lights.extend(play.world().into_iter().flat_map(PlayWorld::dynamic_lights));
    p2_render::lighting::bsp_light::FrameLights::publish(frame, &lights);
}

fn update_cull_distances(world: &PlayWorld, facts: &mut p2_render::world::frame_facts::FrameFacts, new_world: bool) {
    let reach = |actor: ObjectId| {
        let distance = world.natives.read(actor, p2_unreal::classes::Actor::CullDistance);
        (distance > 0.0 && world.actor(actor).is_some_and(|a| !a.gone)).then_some(distance)
    };
    let mut dirty = new_world;
    if new_world {
        facts.cull_distances.clear();
        facts.cull_distances.extend(world.actors.keys().filter_map(|&actor| Some((actor, reach(actor)?))));
    } else {
        for &actor in &world.changed {
            if let Some(distance) = reach(actor) {
                dirty |= facts.cull_distances.insert(actor, distance) != Some(distance);
            } else if !facts.cull_distances.is_empty() {
                dirty |= facts.cull_distances.remove(&actor).is_some();
            }
        }
    }
    if dirty {
        facts.cull_version = facts.cull_version.wrapping_add(1);
    }
}

fn publish_frame_facts(play: Res<Play>, facts: ResMut<p2_render::world::frame_facts::FrameFacts>) {
    let Some(world) = play.world() else {
        if facts.in_play && !play.retaining_scene {
            let version = facts.cull_version.wrapping_add(1);
            *facts.into_inner() = p2_render::world::frame_facts::FrameFacts { paused: true, cull_version: version, ..Default::default() };
        } else if !facts.paused || facts.game_step != 0.0 || facts.motion_blur.is_some() || !facts.person_hits.is_empty() || !facts.heads_lost.is_empty() || !facts.fluid_hits.is_empty() {
            let facts = facts.into_inner();
            facts.paused = true;
            facts.game_step = 0.0;
            facts.show_flags = None;
            facts.render_mode = None;
            facts.person_hits.clear();
            facts.heads_lost.clear();
            facts.fluid_hits.clear();
            facts.motion_blur = None;
        }
        return;
    };
    let facts = facts.into_inner();
    let new_world = !facts.in_play || facts.world_generation != play.generation();
    facts.in_play = true;
    facts.world_generation = play.generation();
    facts.paused = world.game_paused();
    facts.game_step = world.game_step();
    facts.origin = world.origin();
    facts.cutscene = world.cutscene();
    facts.eye_to_view_target = world.eye_to_view_target();
    update_cull_distances(world, facts, new_world);
    let filtered = world.filtered_antiportals();
    facts.filtered_antiportals.main.clone_from(&filtered.main);
    facts.filtered_antiportals.child.clone_from(&filtered.child);
    facts.person_hits.clear();
    facts.person_hits.extend_from_slice(world.person_hits());
    facts.heads_lost.clear();
    facts.heads_lost.extend_from_slice(world.heads_lost());
    facts.fluid_hits.clear();
    facts.fluid_hits.extend_from_slice(world.fluid_hits());
    facts.level_time = world.level_time();
    facts.glows.clear();
    facts.glows.extend_from_slice(world.glows());
    facts.fov = world.fov().unwrap_or(0.0);
    facts.show_flags = world.show_flags();
    facts.render_mode = world.render_mode();
    facts.volume_fog = world.volume_fog();
    facts.motion_blur = world.screen_effects().and_then(|screen| {
        screen.effects.iter().find_map(|effect| match effect {
            p2_unreal::CameraEffect::MotionBlur(blur) => Some(*blur),
            p2_unreal::CameraEffect::Overlay(_) | p2_unreal::CameraEffect::Title(_) => None,
        })
    });
}

fn publish_zone_fogs(mut play: ResMut<Play>, mut fogs: MessageWriter<p2_render::world::scene::ZoneFogs>) {
    if let Some(changed) = play.world_mut().and_then(PlayWorld::take_zone_fogs) {
        fogs.write(p2_render::world::scene::ZoneFogs(changed));
    }
}

fn publish_scene_links(mut play: ResMut<Play>, mut skies: MessageWriter<p2_render::world::scene::SkyPlace>, mut warps: MessageWriter<p2_render::world::scene::WarpLinks>) {
    let Some((sky, links)) = play.world_mut().map(PlayWorld::take_scene_links) else { return };
    if let Some(sky) = sky {
        skies.write(sky);
    }
    if let Some(links) = links {
        warps.write(p2_render::world::scene::WarpLinks(links));
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/play.rs"]
mod tests;
