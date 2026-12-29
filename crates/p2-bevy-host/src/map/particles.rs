use bevy::camera::primitives::MeshAabb;
use p2_assets::EDrawType;
use p2_math::Vector;
use p2_particles::{BeamEnd, CollisionHit, CoordinateSystem, DirectionUsage, EmitterKind, Endings, MeshParticle, Owner, RangeVector};
use p2_unreal::classes::Fluid;
use p2_unreal::{ESoundOcclusion, FluidType, PlayedSound};

use super::*;
use super::fluids::camera_view;
use super::spawned::{ModelBuild, ModelKey, SpawnModel, actor_image, static_model_key};
use crate::emitter_changes::apply_command;
use crate::play::ParticleSight;
use p2_render::effects::particle_frame::{Blast, DrawnActor, DrawnEmitter, DrawnParticles, EmitterLook, EmitterShape, Liquid, LiquidRole, MeshEmitterLook, OCCLUSION_MARGIN, Pour};
use p2_render::world::components::OverlayLook;
use p2_collision::{LineOverlay, LineSource, StaticWorld};
mod mesh_particles;
mod sprites;
mod bounds;
mod report;
mod repeats;
use mesh_particles::{mesh_box, mesh_reach};
use sprites::fill_draw_buffers;
use bounds::{apply_zone, canvas_facing, move_bounds, particles_box};
use report::emitter_report;
use repeats::{Repeat, fill_repeats, place_on_canvas};

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TrailActivity {
    pub total: usize,
    pub undrawn: usize,
    pub cached: usize,
    pub stationary: usize,
    pub unsupported: usize,
    pub invalidated: usize,
    pub scaling: usize,
    pub expiring: usize,
    pub moving: usize,
    pub retiring: usize,
    pub inactive: usize,
    pub no_timeout: usize,
    pub counting_down: usize,
    pub draining: usize,
    pub empty: usize,
}

pub struct ParticleReport {
    pub name: String,
    pub distance: f32,
    pub hidden: bool,
    pub unseen: bool,
    pub zone_culled: bool,
    pub overlay: Option<usize>,
    pub emitters: Vec<String>,
}

pub(super) struct ParticleActor {
    actor: ObjectId,
    simulation: Emitter,
    pub(super) parent: Entity,
    draws: Vec<EmitterDraw>,
    objects: Vec<ObjectId>,
    cached_live: Option<usize>,
    bounds: Option<(Vec3, Vec3)>,
    zone_box: Option<[Vec3; 3]>,
    overlay: Option<usize>,
    canvas_view: Option<Mat4>,
    repeats: Vec<Repeat>,
    name: String,
    zone_seen: bool,
    drawn: bool,
    born: std::time::Instant,
    peak: usize,
    frames: ParticleFrames,
    turn: Turn,
    puddle_seed: Option<u32>,
    liquid: Option<LiquidRole>,
    fluid: Option<FluidType>,
    burning: bool,
    tag: p2_unreal::NameId,
    removal: Removal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Removal {
    Running,
    Undeletable,
    Asked,
}

#[derive(Default)]
struct Turn {
    owner: Owner,
    place: Option<Vector>,
    step: Option<f32>,
    shown: f32,
    hidden: bool,
    here: Vec3,
    seen: bool,
    seen_box: Option<(Vec3, Vec3)>,
    live_before_tick: usize,
}

const PARALLEL_EMITTERS: usize = 32;


#[derive(Default)]
struct ParticleFrames {
    drawn: u32,
    zone_unseen: u32,
    hidden: u32,
    out_of_view: u32,
}

struct EmitterDraw {
    disabled: bool,
    mesh_reach: Option<f32>,
    pending_model: Option<ModelKey>,
    name: String,
    texture: Option<String>,
}

pub(super) fn particle_collision(world: &StaticWorld, lines: &LineOverlay, source: Option<&LineSource>, start: Vector, end: Vector) -> Option<CollisionHit> {
    let hit = world.line_now(start, end, lines, source)?;
    Some(CollisionHit { location: hit.location, normal: hit.normal })
}

#[derive(Resource, Default)]
pub struct Particles {
    pub(super) actors: Vec<ParticleActor>,
    actor_slots: FxHashMap<ObjectId, usize>,
    pub(super) particle_emitters: FxHashMap<ObjectId, (usize, usize)>,
    pub(super) waiting_sprites: Vec<SpriteActor>,
    pub(super) waiting_coronas: Vec<CoronaActor>,
    pub(super) born: Vec<EmitterLook>,
    pub(super) born_meshes: Vec<MeshEmitterLook>,
    pub(super) blasts: Vec<Blast>,
    pub(super) explosions: Vec<Blast>,
    retextured: Vec<ObjectId>,
}

const SHOT: (f32, f32) = p2_render::effects::particle_frame::SHOT_PUSH;
const SWING: (f32, f32) = (80.0, 600.0);
const IMPACTS: [(&str, (f32, f32)); 10] = [
    ("SmokeHitPuffMelee", SWING),
    ("SmokeHitPuffSledge", SWING),
    ("SmokeHitPuff", SHOT),
    ("SparkHit", SHOT),
    ("DirtClods", SHOT),
    ("DustHitPuff", SHOT),
    ("PistolPuff", SHOT),
    ("EDPistolPuff", SHOT),
    ("PickupHitPuff", SHOT),
    ("BloodImpact", SHOT),
];
const PUSHED_MASS: f32 = 100.0;
const PUSH_MOST: f32 = 1500.0;

fn blast_of(name: &str, explosion: Option<(f32, f32)>, at: Vector) -> Option<Blast> {
    if let Some((radius, force)) = explosion {
        return Some(Blast { at, radius, push: (force / PUSHED_MASS).min(PUSH_MOST), way: Vector::ZERO });
    }
    let class = name.rsplit('.').next().unwrap_or(name);
    let &(_, (radius, push)) = IMPACTS.iter().find(|(impact, _)| class.starts_with(impact))?;
    Some(Blast { at, radius, push, way: Vector::ZERO })
}

impl Session {
    pub(super) fn add_particles(&mut self, emitters: Vec<(ObjectId, EmitterActor)>, origin: Vec3, t: &mut SpawnTargets) {
        if emitters.is_empty() {
            return;
        }
        let Some(game) = open_game(&mut self.library, self.map_system.as_deref()) else { return };
        let start = t.particles.actors.len();
        for (actor, emitter) in emitters {
            let (objects, emitter_meshes, name, explosion) = (emitter.objects, emitter.meshes, emitter.name, emitter.blast);
            let fogless = emitter.settings.disable_fogging;
            let parent = t.commands.spawn((MapScoped, Transform::from_translation(origin), Visibility::default())).id();
            let mut draws = Vec::new();
            let mut props = Vec::new();
            for (index, ((p, texture), mesh)) in emitter.emitters.into_iter().zip(emitter_meshes).enumerate() {
                let emitter_name = if p.kind == EmitterKind::Mesh { mesh.clone() } else { texture.clone() }.unwrap_or_else(|| "-".into());
                let (mut reach, mut pending_model) = (None, None);
                if p.kind == EmitterKind::Mesh && let Some(path) = mesh {
                    let key = static_model_key(&path, &[]);
                    match t.spawned.spawn_models.get(&key) {
                        Some(Some(SpawnModel::Static { sections, .. })) => {
                            reach = Some(mesh_reach(sections, &t.assets.meshes));
                            t.particles.born_meshes.push(MeshEmitterLook { parent, order: index as u32, sections: sections.clone(), props: p.clone() });
                        }
                        Some(_) => {}
                        None => {
                            if !t.spawned.spawn_builds.contains_key(&key) {
                                let build = ModelBuild::start(game, t.assets, &self.vm_animations, &self.animations, &key);
                                t.spawned.spawn_builds.insert(key.clone(), build);
                            }
                            pending_model = Some(key);
                        }
                    }
                }
                let started = std::time::Instant::now();
                let spawned = &mut *t.spawned;
                let image = texture.as_deref().filter(|_| p.kind != EmitterKind::Mesh).and_then(|path| actor_image(&spawned.actor_textures, &mut spawned.texture_builds, game, t.assets, path));
                t.times.add("spawned: emitters: textures", started);
                if let Some(image) = image {
                    t.particles.born.push(EmitterLook { parent, order: index as u32, image, props: p.clone(), name: emitter_name.clone(), fogless });
                }
                draws.push(EmitterDraw { disabled: p.disabled, mesh_reach: reach, pending_model, name: emitter_name, texture });
                props.push(p);
            }
            let started = std::time::Instant::now();
            let at = t.play.world().and_then(|world| world.tick_place(actor)).map(|(location, _)| location.map(|c| c.round()));
            if let Some(at) = at
                && let Some(blast) = blast_of(&name, explosion, at)
                && !t.particles.blasts.iter().any(|held| held.at == blast.at)
            {
                if explosion.is_some() {
                    t.particles.explosions.push(blast);
                }
                t.particles.blasts.push(blast);
            }
            bevy::log::info!(target: "p2_bevy_host::particles", "added {name} at {at:?}: {}", draws.iter().map(|draw| draw.name.as_str()).collect::<Vec<_>>().join("; "));
            t.times.add("spawned: emitters: log", started);
            let started = std::time::Instant::now();
            let seed = t.particles.actors.len() as u32 + 1;
            t.particles.actors.push(ParticleActor { actor, simulation: Emitter::new(emitter.settings, props, seed), parent, draws, objects, cached_live: None, bounds: None, zone_box: None, overlay: None, canvas_view: None, repeats: Vec::new(), name, zone_seen: true, drawn: true, born: std::time::Instant::now(), peak: 0, frames: ParticleFrames::default(), turn: Turn::default(), puddle_seed: (emitter.liquid == Some(LiquidRole::Puddle)).then(|| liquid_flow::puddle_seed(seed)), liquid: emitter.liquid, fluid: None, burning: false, tag: emitter.tag, removal: if emitter.undeletable { Removal::Undeletable } else { Removal::Running } });
            t.times.add("spawned: emitters: simulation", started);
            let started = std::time::Instant::now();
            if let Some(world) = t.play.world_mut() {
                world.watch(actor);
            }
            t.times.add("spawned: emitters: watch", started);
        }
        t.particles.index_particle_emitters(start);
    }

    pub(super) fn retexture_particles(&mut self, t: &mut SpawnTargets) {
        if t.particles.retextured.is_empty() {
            return;
        }
        let Some(game) = open_game(&mut self.library, self.map_system.as_deref()) else { return };
        let particles = &mut *t.particles;
        let mut looks = Vec::new();
        for emitter in std::mem::take(&mut particles.retextured) {
            let Some((p, index)) = particles.particle_emitter(emitter) else { continue };
            let (Some(draw), Some(simulated)) = (p.draws.get_mut(index), p.simulation.emitters().get(index)) else { continue };
            let Some(path) = draw.texture.clone() else { continue };
            let spawned = &mut *t.spawned;
            let Some(image) = actor_image(&spawned.actor_textures, &mut spawned.texture_builds, game, t.assets, &path) else { continue };
            draw.name.clone_from(&path);
            looks.push(EmitterLook { parent: p.parent, order: index as u32, image, props: simulated.props().clone(), name: path, fogless: p.simulation.settings().disable_fogging });
        }
        particles.born.append(&mut looks);
    }
}

impl Particles {
    // Compaction rebuilds both maps, so a reused object ID never aliases a survivor.
    fn index_particle_emitters(&mut self, start: usize) {
        if start == 0 {
            self.particle_emitters.clear();
            self.actor_slots.clear();
        }
        for (at, p) in self.actors.iter().enumerate().skip(start) {
            self.actor_slots.entry(p.actor).or_insert(at);
            for (index, &object) in p.objects.iter().enumerate() {
                self.particle_emitters.entry(object).or_insert((at, index));
            }
        }
    }

    pub(crate) fn emitter_of(&self, parent: Entity) -> Option<(ObjectId, &str)> {
        self.actors.iter().find(|p| p.parent == parent || p.repeats.iter().any(|repeat| repeat.parent == parent)).map(|p| (p.actor, p.name.as_str()))
    }

    pub(super) fn publish_sight(&self, sight: &mut ParticleSight) {
        sight.simulated.clear();
        sight.simulated.extend(self.actors.iter().map(|p| p.actor));
        sight.drawn.clear();
        sight.drawn.extend(self.actors.iter().filter(|p| p.drawn).map(|p| p.actor));
    }

    pub(crate) fn trail_activity(&self) -> TrailActivity {
        let mut counts = TrailActivity::default();
        for p in &self.actors {
            if !matches!(p.liquid, Some(LiquidRole::Trail | LiquidRole::Flow)) {
                continue;
            }
            counts.total += 1;
            counts.cached += usize::from(p.cached_live.is_some());
            counts.retiring += usize::from(p.removal == Removal::Asked);
            let emitters = p.simulation.emitters();
            for emitter in emitters {
                use p2_particles::BoundsReuse;
                match emitter.bounds_reuse() {
                    BoundsReuse::Reused => counts.stationary += 1,
                    BoundsReuse::Unsupported => counts.unsupported += 1,
                    BoundsReuse::Invalidated => counts.invalidated += 1,
                    BoundsReuse::Scaling => counts.scaling += 1,
                    BoundsReuse::Expiring => counts.expiring += 1,
                    BoundsReuse::Moving => counts.moving += 1,
                }
            }
            let paused = emitters.iter().all(|e| {
                let props = e.props();
                props.disabled || (!props.kill_pending && props.seconds_before_inactive != 0.0 && e.inactive_for() > props.seconds_before_inactive)
            });
            counts.inactive += usize::from(paused);
            if p.drawn {
                continue;
            }
            counts.undrawn += 1;
            if emitters.iter().all(|e| e.live_particles() == 0) {
                counts.empty += 1;
            } else if emitters.iter().any(|e| !e.props().disabled && e.props().kill_pending) {
                counts.draining += 1;
            } else if emitters.iter().any(|e| !e.props().disabled && e.props().seconds_before_inactive == 0.0) {
                counts.no_timeout += 1;
            } else if !paused {
                counts.counting_down += 1;
            }
        }
        counts
    }

    pub fn particle_counts(&self) -> (usize, usize) {
        (self.actors.len(), self.actors.iter().map(|p| p.cached_live.unwrap_or_else(|| p.simulation.emitters().iter().map(|e| e.live_particles()).sum())).sum())
    }

    pub fn particles_in_view(&self, world: &PlayWorld, camera: &Transform, range: f32, count: usize) -> Vec<ParticleReport> {
        let eye = Vec3::from_array(camera_view(camera, world.origin()).location.into());
        let forward = Vec3::from(to_bevy((camera.rotation * Vec3::NEG_Z).to_array()));
        let mut near: Vec<(f32, ParticleReport)> = (self.actors.iter())
            .filter_map(|p| {
                let (location, hidden) = if p.overlay.is_some() {
                    (p.turn.place?, p.turn.hidden)
                } else {
                    (world.place(p.actor)?.0, world.actor(p.actor)?.hidden())
                };
                let offset = Vec3::from_array(location.into()) - eye;
                let distance = offset.length();
                if distance > range {
                    return None;
                }
                let angle = if distance < 1.0 { 0.0 } else { forward.angle_between(offset) };
                let emitters = (p.simulation.emitters().iter().zip(&p.draws))
                    .map(|(e, EmitterDraw { name, .. })| {
                        let limit = e.props().seconds_before_inactive;
                        let paused = if limit > 0.0 && e.inactive_for() > limit { ", paused" } else { "" };
                        format!("{:?} {name}: {} live{paused}", e.props().kind, e.live_particles())
                    })
                    .collect();
                Some((angle, ParticleReport { name: p.name.clone(), distance, hidden, unseen: !p.drawn, zone_culled: !p.zone_seen, overlay: p.overlay, emitters }))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.into_iter().take(count).map(|(_, report)| report).collect()
    }

    fn particle_emitter(&mut self, emitter: ObjectId) -> Option<(&mut ParticleActor, usize)> {
        let &(actor, index) = self.particle_emitters.get(&emitter)?;
        Some((self.actors.get_mut(actor)?, index))
    }

    fn apply_vm_changes(&mut self, world: &mut PlayWorld) {
        let endings = if world.fresh_tick() { Endings::Decide } else { Endings::Hold };
        for p in &mut self.actors {
            p.simulation.set_endings(endings);
        }
        for (emitter, (properties, texture)) in world.take_emitter_changes() {
            let Some((particles, index)) = self.particle_emitter(emitter) else { continue };
            let retextured = match particles.draws.get_mut(index) {
                Some(draw) if properties.kind != EmitterKind::Mesh && draw.texture != texture => {
                    draw.texture = texture;
                    true
                }
                _ => false,
            };
            particles.cached_live = None;
            particles.simulation.set_properties(index, properties);
            if retextured {
                self.retextured.push(emitter);
            }
        }
        for (actor, settings) in world.take_emitter_settings() {
            if let Some(p) = self.actor_slots.get(&actor).and_then(|&slot| self.actors.get_mut(slot)) {
                p.simulation.set_settings(settings);
            }
        }
        for command in world.take_particle_commands() {
            let target = match command {
                ParticleCommand::Reset(e, _)
                | ParticleCommand::Spawn { emitter: e, .. }
                | ParticleCommand::CapTime { emitter: e, .. }
                | ParticleCommand::KeepAlive(e) => {
                    self.particle_emitter(e)
                }
                ParticleCommand::Kill(actor) => self.actor_slots.get(&actor).and_then(|&slot| self.actors.get_mut(slot)).map(|p| (p, 0)),
            };
            if let Some((particles, index)) = target {
                particles.cached_live = None;
                apply_command(&mut particles.simulation, index, command);
            }
        }
    }

    pub(super) fn attach_late_meshes(&mut self, model: Option<&SpawnModel>, key: &ModelKey, meshes: &Assets<Mesh>) {
        for p in &mut self.actors {
            for (index, draw) in p.draws.iter_mut().enumerate() {
                if draw.pending_model.as_ref() != Some(key) {
                    continue;
                }
                draw.pending_model = None;
                if let (Some(SpawnModel::Static { sections, .. }), Some(emitter)) = (model, p.simulation.emitters().get(index)) {
                    p.cached_live = None;
                    draw.mesh_reach = Some(mesh_reach(sections, meshes));
                    self.born_meshes.push(MeshEmitterLook { parent: p.parent, order: index as u32, sections: sections.clone(), props: emitter.props().clone() });
                }
            }
        }
    }
}

fn drawn_as_particles(natives: &p2_unreal::native::Mirror, actor: ObjectId) -> bool {
    let draw_type = natives.copied(actor, p2_unreal::classes::Actor::DrawType);
    draw_type.is_none_or(|byte| EDrawType::from_byte(byte) == Some(EDrawType::Particle))
}

fn emitter_turn(place: Option<(Vector, p2_math::Rotator)>, actor: &crate::play::ActorSnapshot, velocity: Vector, step: f32, shown: f32) -> Turn {
    let (location, rotation) = place.unwrap_or_default();
    Turn {
        owner: Owner { location, rotation, velocity },
        place: place.map(|(location, _)| location),
        step: (step > 0.0 && place.is_some()).then_some(step * actor.time_scale),
        shown,
        hidden: actor.hidden() || place.is_none(),
        here: Vec3::from(to_bevy(location)),
        seen: false,
        seen_box: None,
        live_before_tick: 0,
    }
}

#[derive(SystemParam)]
pub(super) struct ParticleParams<'w, 's> {
    particles: ResMut<'w, Particles>,
    drawn: ResMut<'w, DrawnParticles>,
    play: ResMut<'w, Play>,
    hud: Res<'w, Hud>,
    view: ParticleView<'w, 's>,
    overlay_look: Option<Res<'w, OverlayLook>>,
    commands: Commands<'w, 's>,
    times: ResMut<'w, FrameTimes>,
    zones: Query<'w, 's, &'static mut ZoneCulled>,
    sight: Option<ResMut<'w, ParticleSight>>,
}

pub(super) fn present_particles(mut t: ParticleParams) {
    let started = std::time::Instant::now();
    update_particles(&mut t);
    if let Some(sight) = t.sight.as_deref_mut() {
        t.particles.publish_sight(sight);
    }
    t.times.add("particles", started);
}

fn mark_particle_visibility(p: &mut ParticleActor, hidden: bool, in_frustum_now: bool) -> usize {
    let mut live = 0;
    let emitters = p.simulation.emitters_mut();
    let single = p.cached_live.filter(|_| emitters.len() == 1);
    for emitter in emitters {
        let count = single.unwrap_or_else(|| emitter.live_particles());
        live += count;
        if p.drawn || count == 0 {
            emitter.mark_rendered();
        }
    }
    p.peak = p.peak.max(live);
    if live > 0 {
        let frames = &mut p.frames;
        *(if p.drawn { &mut frames.drawn } else if hidden { &mut frames.hidden } else if !in_frustum_now { &mut frames.out_of_view } else { &mut frames.zone_unseen }) += 1;
    }
    live
}

fn simulate_particles(
    actors: &mut [ParticleActor],
    slots: &mut Vec<DrawnActor>,
    simulate: impl Fn((&mut ParticleActor, &mut DrawnActor)) + Sync,
) {
    slots.resize_with(actors.len(), Default::default);
    let pool = bevy::tasks::ComputeTaskPool::get();
    if actors.len() < PARALLEL_EMITTERS {
        actors.iter_mut().zip(slots.iter_mut()).for_each(simulate);
    } else {
        let share = actors.len().div_ceil(pool.thread_num().max(1)).max(PARALLEL_EMITTERS / 2);
        let simulate = &simulate;
        pool.scope(|scope| {
            for (emitters, slots) in actors.chunks_mut(share).zip(slots.chunks_mut(share)) {
                scope.spawn(async move { emitters.iter_mut().zip(slots).for_each(simulate) });
            }
        });
    }
}

fn update_particles(t: &mut ParticleParams) {
    t.drawn.born.append(&mut t.particles.born);
    t.drawn.blasts.clear();
    t.drawn.blasts.append(&mut t.particles.blasts);
    t.drawn.explosions.clear();
    t.drawn.explosions.append(&mut t.particles.explosions);
    t.drawn.born_meshes.append(&mut t.particles.born_meshes);
    let Some(world) = t.play.world_mut() else { return };
    let step = world.take_frame_time();
    t.particles.apply_vm_changes(world);
    let Some(camera) = t.view.cameras.iter().next() else { return };
    let view = camera_view(camera, world.origin());
    let collision = t.view.statics.as_deref().map(|statics| Arc::clone(statics.world()));
    let lines = world.level_lines();
    let leaves = collision.as_deref().and_then(|world| world.model.as_ref()).filter(|model| !model.leaves.is_empty());
    let mut removed = Vec::new();
    let beam_ends = world.beam_ends();
    let in_frustum = frustum_test(&t.view.cameras, &t.view.projections, world.origin());
    let origin = world.origin();
    let particles = &mut *t.particles;
    let shown = 1.0 - world.shown.clock.behind();
    let flags = world.show_flags();
    let particles_shown = p2_unreal::show_bit_on(flags, p2_unreal::SHOW_PARTICLES);
    let actors_shown = p2_unreal::show_bit_on(flags, p2_unreal::SHOW_ACTORS);
    t.drawn.eye = Vec3::from_array(view.location.into());
    particles.actors.retain_mut(|p| {
        let Some(actor) = world.actor(p.actor) else { return true };
        if actor.gone {
            log_removed(p, if p.removal == Removal::Asked { "emitters finished" } else { "destroyed by script" });
            for parent in std::iter::once(p.parent).chain(p.repeats.iter().map(|repeat| repeat.parent)) {
                t.commands.entity(parent).despawn();
            }
            removed.push(p.actor);
            return false;
        }
        sync_disabled(p, &actor.emitters_disabled);
        (p.fluid, p.burning) = (FluidType::from_byte(world.natives.read(p.actor, Fluid::MyType)), world.natives.read(p.actor, Fluid::bOnFire));
        if p.removal == Removal::Asked && !p.simulation.settings().auto_destroy {
            p.removal = Removal::Running;
        }
        let calls = t.hud.canvas_emitters(p.actor);
        let canvas = place_on_canvas(&mut t.commands, p, calls, particles_shown, origin);
        let place = canvas.map(|(call, _)| call.place).or_else(|| world.place(p.actor));
        let mut turn = emitter_turn(place, actor, world.natives.read(p.actor, p2_unreal::classes::Actor::Velocity), step, shown);
        turn.hidden = canvas.is_none() && (turn.hidden || !drawn_as_particles(&world.natives, p.actor));
        let turn = if p.removal == Removal::Asked { Turn { step: None, hidden: true, ..turn } } else { turn };
        move_bounds(p, &turn);
        let (hidden, here) = (turn.hidden, turn.here);
        let zone_seen = canvas.map_or_else(
            || particles_shown && actors_shown && t.view.zone_culled.get(p.parent).ok().is_none_or(|shown| *shown != Visibility::Hidden),
            |(_, drawn)| drawn,
        );
        let with_here = |bounds: Option<(Vec3, Vec3)>| bounds.map(|(min, max)| (min.min(here), max.max(here)));
        let in_frustum_now = canvas.is_some() || in_frustum(with_here(p.bounds));
        let drawn = !hidden && zone_seen && in_frustum_now;
        (p.zone_seen, p.drawn) = (zone_seen, drawn);
        let live_before_tick = mark_particle_visibility(p, hidden, in_frustum_now);
        if turn.step.is_some() && p.simulation.emitters().iter().any(|e| e.props().use_actor_forces) {
            p.simulation.set_actor_forces(world.actor_forces(p.actor));
        }
        for ((_, index), locations) in beam_ends.iter().filter(|((actor, _), _)| *actor == p.actor) {
            p.simulation.set_beam_hit_actors(*index, locations);
        }
        p.turn = Turn { live_before_tick, ..turn };
        true
    });
    let hud_camera = t.overlay_look.as_deref().and_then(|look| look.0).unwrap_or(*camera);
    let hud_facing = |call: Option<Mat4>| canvas_facing(&hud_camera, call, origin);
    let simulate = |(p, slot): (&mut ParticleActor, &mut DrawnActor)| {
        let changed = p.turn.step.is_some_and(|step| {
            let source = lines.source(p.actor.0);
            let mut collide = |start: Vector, end: Vector| collision.as_deref().and_then(|world| particle_collision(world, &lines, source, start, end));
            p.simulation.tick_colliding(step, p.turn.owner, &mut collide)
        });
        p.turn.seen_box = if p.turn.hidden {
            None
        } else if changed || p.cached_live.is_none() {
            particles_box(p, p.turn.owner)
        } else {
            p.bounds
        };
        p.cached_live = (!changed && !p.turn.hidden).then_some(p.turn.live_before_tick);
        p.turn.seen = !p.turn.hidden && p.zone_seen && (p.overlay.is_some() || in_frustum(p.turn.seen_box));
        fill_draw_buffers(p, slot, p.turn.seen, if p.overlay.is_some() { hud_facing(p.canvas_view) } else { view });
    };
    simulate_particles(&mut particles.actors, &mut t.drawn.actors, simulate);
    fill_repeats(&particles.actors, &mut t.drawn.repeats, hud_facing);
    // A render update can replace a report before the VM takes it, so every field is overwritten.
    world.recycle_emitter_reports();
    world.emitter_reports.truncate(particles.actors.len());
    for (index, p) in particles.actors.iter_mut().enumerate() {
        let Turn { here, seen_box, .. } = p.turn;
        p.bounds = seen_box;
        apply_zone(&mut t.commands, &mut t.zones, p, (leaves, here));
        if p.turn.step.is_some() {
            for hit in p.simulation.hit_sounds() {
                let Some(sound) = p.simulation.emitters()[hit.emitter].props().sounds[hit.sound].sound.clone() else { continue };
                let occlusion = ESoundOcclusion::from_byte(world.natives.read(p.actor, p2_unreal::classes::Actor::SoundOcclusion));
                world.play_sound(PlayedSound { actor: Some(p.actor), sound, slot: 0, volume: hit.volume, radius: hit.radius, pitch: hit.pitch, attenuate: true, no_override: false, allow_pause: true, occlusion, flashbang: None, location: Some(hit.location), max_priority: false, in_scene: false, place: p2_unreal::SoundPlace::Fixed });
            }
            if p.simulation.destroyed() && p.removal == Removal::Running {
                p.removal = Removal::Asked;
            }
        }
        if let Some(report) = world.emitter_reports.get_mut(index) {
            *report = emitter_report(p, std::mem::take(&mut report.emitters));
        } else {
            world.emitter_reports.push(emitter_report(p, Vec::new()));
        }
    }
    if !removed.is_empty() {
        particles.index_particle_emitters(0);
    }
    let beams = || particles.actors.iter().flat_map(|p| p.simulation.emitters().iter().enumerate().filter(|(_, e)| e.props().beam.end_by == BeamEnd::Actor).map(move |(index, e)| ((p.actor, index), &e.props().beam.end_points)));
    let mut held = world.beam_tags.iter();
    let same = beams().all(|(at, points)| held.next().is_some_and(|(key, tags)| *key == at && tags.iter().eq(points.iter().map(|point| &point.actor_tag)))) && held.next().is_none();
    if !same {
        world.beam_tags = beams().map(|(at, points)| (at, points.iter().map(|point| point.actor_tag.clone()).collect())).collect();
    }
    for actor in removed {
        world.unwatch(actor);
    }
}

fn log_removed(p: &ParticleActor, why: &str) {
    bevy::log::info!(
        target: "p2_bevy_host::particles",
        "removed {} ({why}) after {:.2} s, peak {} particles; frames with particles: drawn {}, in view but zone not seen {}, hidden {}, out of view {}",
        p.name,
        p.born.elapsed().as_secs_f32(),
        p.peak,
        p.frames.drawn,
        p.frames.zone_unseen,
        p.frames.hidden,
        p.frames.out_of_view
    );
}

fn sync_disabled(p: &mut ParticleActor, disabled: &[bool]) {
    for (index, &now) in disabled.iter().enumerate() {
        if let Some(draw) = p.draws.get_mut(index)
            && draw.disabled != now
        {
            p.cached_live = None;
            draw.disabled = now;
            if let Some(emitter) = p.simulation.emitters_mut().get_mut(index) {
                emitter.set_disabled(now);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/map/particles.rs"]
mod tests;
