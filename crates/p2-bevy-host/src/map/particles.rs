use bevy::camera::primitives::MeshAabb;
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
use p2_collision::{LineOverlay, LineSource, StaticWorld};
mod mesh_particles;
mod sprites;
mod bounds;
mod report;
use mesh_particles::{mesh_box, mesh_reach};
use sprites::fill_draw_buffers;
use bounds::{apply_zone, particles_box, set_overlay};
use report::emitter_report;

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
    bounds: Option<(Vec3, Vec3)>,
    zone_box: Option<[Vec3; 3]>,
    overlay: Option<usize>,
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
                            if !t.spawned.spawn_builds.iter().any(|build| build.key == key) {
                                let build = ModelBuild::start(game, t.assets, &self.vm_animations, &self.animations, key.clone());
                                t.spawned.spawn_builds.push(build);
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
            t.particles.actors.push(ParticleActor { actor, simulation: Emitter::new(emitter.settings, props, seed), parent, draws, objects, bounds: None, zone_box: None, overlay: None, name, zone_seen: true, drawn: true, born: std::time::Instant::now(), peak: 0, frames: ParticleFrames::default(), turn: Turn::default(), puddle_seed: (emitter.liquid == Some(LiquidRole::Puddle)).then(|| liquid_flow::puddle_seed(seed)), liquid: emitter.liquid, fluid: None, burning: false, tag: emitter.tag, removal: if emitter.undeletable { Removal::Undeletable } else { Removal::Running } });
            t.times.add("spawned: emitters: simulation", started);
            let started = std::time::Instant::now();
            if let Some(world) = t.play.world_mut() {
                world.watch(actor);
            }
            t.times.add("spawned: emitters: watch", started);
        }
        t.particles.index_particle_emitters();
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
    fn index_particle_emitters(&mut self) {
        self.particle_emitters.clear();
        for (at, p) in self.actors.iter().enumerate() {
            for (index, &object) in p.objects.iter().enumerate() {
                self.particle_emitters.entry(object).or_insert((at, index));
            }
        }
    }

    pub(crate) fn emitter_of(&self, parent: Entity) -> Option<(ObjectId, &str)> {
        self.actors.iter().find(|p| p.parent == parent).map(|p| (p.actor, p.name.as_str()))
    }

    pub(super) fn publish_sight(&self, sight: &mut ParticleSight) {
        sight.simulated.clear();
        sight.simulated.extend(self.actors.iter().map(|p| p.actor));
        sight.drawn.clear();
        sight.drawn.extend(self.actors.iter().filter(|p| p.drawn).map(|p| p.actor));
    }

    pub fn particle_counts(&self) -> (usize, usize) {
        (self.actors.len(), self.actors.iter().flat_map(|p| p.simulation.emitters()).map(|e| e.live_particles()).sum())
    }

    pub fn particles_in_view(&self, world: &PlayWorld, camera: &Transform, range: f32, count: usize) -> Vec<ParticleReport> {
        let eye = Vec3::from_array(camera_view(camera, world.origin()).location.into());
        let forward = Vec3::from(to_bevy((camera.rotation * Vec3::NEG_Z).to_array()));
        let mut near: Vec<(f32, ParticleReport)> = (self.actors.iter())
            .filter_map(|p| {
                let actor = world.actor(p.actor)?;
                let offset = Vec3::from_array(world.place(p.actor)?.0.into()) - eye;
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
                let hidden = actor.hidden();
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
            particles.simulation.set_properties(index, properties);
            if retextured {
                self.retextured.push(emitter);
            }
        }
        for (actor, settings) in world.take_emitter_settings() {
            if let Some(p) = self.actors.iter_mut().find(|p| p.actor == actor) {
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
                ParticleCommand::Kill(actor) => self.actors.iter_mut().find(|p| p.actor == actor).map(|p| (p, 0)),
            };
            if let Some((particles, index)) = target {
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
                    draw.mesh_reach = Some(mesh_reach(sections, meshes));
                    self.born_meshes.push(MeshEmitterLook { parent: p.parent, order: index as u32, sections: sections.clone(), props: emitter.props().clone() });
                }
            }
        }
    }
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
    }
}

#[derive(SystemParam)]
pub(super) struct ParticleParams<'w, 's> {
    particles: ResMut<'w, Particles>,
    drawn: ResMut<'w, DrawnParticles>,
    play: ResMut<'w, Play>,
    hud: Res<'w, Hud>,
    view: ParticleView<'w, 's>,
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
    let eye = Vec3::from_array(view.location.into());
    let collision = t.view.statics.as_deref().map(|statics| Arc::clone(statics.world()));
    let lines = world.level_lines();
    let leaves = collision.as_deref().and_then(|world| world.model.as_ref()).filter(|model| !model.leaves.is_empty());
    let mut removed = Vec::new();
    let beam_ends = world.beam_ends();
    let in_frustum = frustum_test(&t.view.cameras, &t.view.projections, world.origin());
    let canvas = &t.hud.canvas_actors;
    let particles = &mut *t.particles;
    let shown = 1.0 - world.shown.clock.behind();
    let flags = world.show_flags();
    let emitters_shown = p2_unreal::show_bit_on(flags, p2_unreal::SHOW_PARTICLES) && p2_unreal::show_bit_on(flags, p2_unreal::SHOW_ACTORS);
    t.drawn.eye = eye;
    particles.actors.retain_mut(|p| {
        let Some(actor) = world.actor(p.actor) else { return true };
        if actor.gone {
            log_removed(p, if p.removal == Removal::Asked { "emitters finished" } else { "destroyed by script" });
            t.commands.entity(p.parent).despawn();
            removed.push(p.actor);
            return false;
        }
        let live: usize = p.simulation.emitters().iter().map(|e| e.live_particles()).sum();
        p.peak = p.peak.max(live);
        sync_disabled(p, &actor.emitters_disabled);
        (p.fluid, p.burning) = (FluidType::from_byte(world.natives.read(p.actor, Fluid::MyType)), world.natives.read(p.actor, Fluid::bOnFire));
        if p.removal == Removal::Asked && !p.simulation.settings().auto_destroy {
            p.removal = Removal::Running;
        }
        set_overlay(&mut t.zones, p, actor.attachment.as_ref().and_then(|attachment| overlay_slot(world, canvas, attachment.base)));
        let turn = emitter_turn(world.place(p.actor), actor, world.natives.read(p.actor, p2_unreal::classes::Actor::Velocity), step, shown);
        let turn = if p.removal == Removal::Asked { Turn { step: None, hidden: true, ..turn } } else { turn };
        let (hidden, here) = (turn.hidden, turn.here);
        let zone_seen = (emitters_shown || p.overlay.is_some()) && t.view.zone_culled.get(p.parent).ok().is_none_or(|shown| *shown != Visibility::Hidden);
        let with_here = |bounds: Option<(Vec3, Vec3)>| bounds.map(|(min, max)| (min.min(here), max.max(here)));
        let in_frustum_now = in_frustum(with_here(p.bounds));
        let drawn = !hidden && zone_seen && in_frustum_now;
        (p.zone_seen, p.drawn) = (zone_seen, drawn);
        if live > 0 {
            let frames = &mut p.frames;
            *(if drawn { &mut frames.drawn } else if hidden { &mut frames.hidden } else if !in_frustum_now { &mut frames.out_of_view } else { &mut frames.zone_unseen }) += 1;
        }
        for emitter in p.simulation.emitters_mut() {
            if drawn || emitter.live_particles() == 0 {
                emitter.mark_rendered();
            }
        }
        if p.simulation.emitters().iter().any(|e| e.props().use_actor_forces) {
            p.simulation.set_actor_forces(world.actor_forces(p.actor));
        }
        for ((_, index), locations) in beam_ends.iter().filter(|((actor, _), _)| *actor == p.actor) {
            p.simulation.set_beam_hit_actors(*index, locations);
        }
        p.turn = turn;
        true
    });
    let simulate = |(p, slot): (&mut ParticleActor, &mut DrawnActor)| {
        let source = lines.source(p.actor.0);
        let mut collide = |start: Vector, end: Vector| collision.as_deref().and_then(|world| particle_collision(world, &lines, source, start, end));
        if let Some(step) = p.turn.step {
            p.simulation.tick_colliding(step, p.turn.owner, &mut collide);
        }
        p.turn.seen_box = if p.turn.hidden { None } else { particles_box(p) };
        p.turn.seen = !p.turn.hidden && p.zone_seen && in_frustum(p.turn.seen_box);
        fill_draw_buffers(p, slot, p.turn.seen, view);
    };
    let slots = &mut t.drawn.actors;
    slots.resize_with(particles.actors.len(), Default::default);
    let pool = bevy::tasks::ComputeTaskPool::get();
    if particles.actors.len() < PARALLEL_EMITTERS {
        particles.actors.iter_mut().zip(slots.iter_mut()).for_each(simulate);
    } else {
        let share = particles.actors.len().div_ceil(pool.thread_num().max(1)).max(PARALLEL_EMITTERS / 2);
        let simulate = &simulate;
        pool.scope(|scope| {
            for (emitters, slots) in particles.actors.chunks_mut(share).zip(slots.chunks_mut(share)) {
                scope.spawn(async move { emitters.iter_mut().zip(slots).for_each(simulate) });
            }
        });
    }
    world.emitter_reports.clear();
    for p in &mut particles.actors {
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
        world.emitter_reports.push(emitter_report(p));
    }
    if !removed.is_empty() {
        particles.index_particle_emitters();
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
            draw.disabled = now;
            if let Some(emitter) = p.simulation.emitters_mut().get_mut(index) {
                emitter.set_disabled(now);
            }
        }
    }
}

fn overlay_slot(world: &PlayWorld, canvas: &[CanvasActor], base: ObjectId) -> Option<usize> {
    let mut at = base;
    for _ in 0..8 {
        if let Some(shown) = canvas.iter().find(|shown| shown.actor == at) {
            return shown.slot;
        }
        at = world.actor(at)?.attachment.as_ref()?.base;
    }
    None
}

#[cfg(test)]
mod tests;
