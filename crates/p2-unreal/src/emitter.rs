use p2_math::Vector;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::native_id::group;
use crate::{Error, Kind, LoaderRef, ObjectId, ObjectStore, Value, Vm};
use crate::classes;

const NO_FORCE: u8 = 0;
const REPORT_LAG_TICKS: u64 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct EmitterReport {
    pub actor: ObjectId,
    pub finished: bool,
    pub cylinder: Option<[f32; 2]>,
    pub bounding_box: Option<(Vector, Vector)>,
    pub global_offset: Vector,
    pub time_till_reset: f32,
    pub emitters: Vec<ParticleReport>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "mirrors the emitter's independent flags")]
pub struct ParticleReport {
    pub emitter: ObjectId,
    pub inactive: bool,
    pub inactive_time: f32,
    pub initial_delay: f32,
    pub time_till_reset: f32,
    pub warmed_up: bool,
    pub all_particles_dead: bool,
    pub auto_disabled: bool,
    pub global_offset: Vector,
    pub active_particles: i32,
    pub particle_index: i32,
}

#[derive(Debug, Default)]
pub(crate) struct HostEmitters {
    reports: Vec<EmitterReport>,
    report_index: FxHashMap<ObjectId, usize>,
    disabled: FxHashSet<ObjectId>,
    settings: FxHashMap<ObjectId, (u64, Settings)>,
    settings_changed: Vec<ObjectId>,
    ticks: u64,
    active_holds: FxHashMap<ObjectId, ActiveHold>,
    spare: Vec<ObjectId>,
}

#[derive(Debug, Default)]
struct ActiveHold {
    reported_at: u64,
    looked_at: u64,
    until: u64,
}

#[derive(Debug, PartialEq)]
struct Settings {
    flags: [bool; 3],
    ranges: [Option<Value>; 2],
}

impl Settings {
    fn read(store: &ObjectStore, actor: ObjectId) -> Self {
        Self {
            flags: [classes::Emitter::AutoDestroy, classes::Emitter::AutoReset, classes::Emitter::DisableFogging].map(|flag| store.read_or(actor, flag, false)),
            ranges: [classes::Emitter::GlobalOffsetRange, classes::Emitter::TimeTillResetRange].map(|range| store.get(actor, range)),
        }
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn set_emitter_reports(&mut self, reports: Vec<EmitterReport>) {
        self.replace_emitter_reports(reports);
    }

    pub fn replace_emitter_reports(&mut self, reports: Vec<EmitterReport>) -> Vec<EmitterReport> {
        let (store, host) = (&self.store, &mut self.actor_fx.emitters);
        host.report_index.clear();
        host.report_index.extend(reports.iter().enumerate().map(|(i, report)| (report.actor, i)));
        host.ticks += 1;
        let mut disabled = FxHashSet::default();
        if !host.active_holds.is_empty() || !host.disabled.is_empty() {
            for p in reports.iter().flat_map(|report| &report.emitters) {
                if let Some(hold) = host.active_holds.get_mut(&p.emitter) {
                    hold.reported_at = host.ticks;
                }
                if p.auto_disabled && !host.disabled.is_empty() {
                    disabled.insert(p.emitter);
                }
            }
        }
        host.disabled.retain(|emitter| disabled.contains(emitter));
        host.settings.retain(|actor, _| !store.is_deleted(*actor));
        host.active_holds.retain(|_, hold| hold.reported_at == host.ticks);
        std::mem::replace(&mut host.reports, reports)
    }

    pub fn take_changed_emitter_settings(&mut self) -> Vec<ObjectId> {
        let mut ticked = std::mem::take(&mut self.actor_fx.emitters.spare);
        ticked.clear();
        ticked.extend(self.actor_fx.emitters.settings.iter().filter_map(|(&actor, &(read_at, _))| {
            (!self.store.is_deleted(actor) && self.store.object(actor).written() >= read_at).then_some(actor)
        }));
        for &actor in &ticked {
            self.note_emitter_settings(actor);
        }
        self.actor_fx.emitters.spare = ticked;
        std::mem::take(&mut self.actor_fx.emitters.settings_changed)
    }

    pub fn emitter_pushes(&self, emitter: ObjectId) -> impl Iterator<Item = (Vector, Vector, f32, f32)> + '_ {
        self.store
            .objects_of(emitter, classes::Actor::Touching)
            .flatten()
            .filter(|&actor| !self.store.is_deleted(actor) && self.store.read_or(actor, classes::Actor::ForceType, NO_FORCE) != NO_FORCE)
            .map(|actor| (self.store.location(actor), self.velocity(actor), self.store.read_or(actor, classes::Actor::ForceRadius, 0.0), self.store.read_or(actor, classes::Actor::ForceScale, 0.0)))
    }

    /// Tags are looked up only when the counts differ, so a cached entry outlives an edit of its tag.
    pub fn update_beam_hit_list(&mut self, emitter: ObjectId) {
        if !beam_hit_list_outdated(&self.store, emitter) {
            return;
        }
        let Some(Value::Array(ends)) = self.store.get(emitter, classes::BeamEmitter::BeamEndPoints) else { return };
        let tag_of = |end: &Value| {
            let Value::Struct(members) = end else { return None };
            members.iter().find_map(|member| if let Value::Name(tag) = member { Some(*tag) } else { None })
        };
        let hits = ends.iter().map(|end| Value::Object(tag_of(end).and_then(|tag| self.actor_tagged(self.store.name(tag))))).collect();
        self.store.set_unstamped(emitter, classes::BeamEmitter::HitActors, Value::Array(hits));
    }

    pub(crate) fn emitter_tick(&mut self, actor: ObjectId, delta: f32) -> Result<(), Error> {
        if !self.store.is_a(actor, Kind::Emitter) || self.store.is_deleted(actor) {
            return Ok(());
        }
        self.note_emitter_settings(actor);
        let mut emitters = std::mem::take(&mut self.actor_fx.emitters.spare);
        emitters.clear();
        emitters.extend(self.store.objects_of(actor, classes::Emitter::Emitters).flatten());
        own_emitters(&mut self.store, actor, &emitters);
        let applied = self.apply_report(actor, &emitters, delta);
        self.actor_fx.emitters.spare = emitters;
        applied
    }

    fn apply_report(&mut self, actor: ObjectId, emitters: &[ObjectId], delta: f32) -> Result<(), Error> {
        let host = &mut self.actor_fx.emitters;
        let Some(&at) = host.report_index.get(&actor) else { return Ok(()) };
        let report = &host.reports[at];
        if !report.emitters.iter().map(|p| p.emitter).eq(emitters.iter().copied()) {
            return Ok(());
        }
        write_back(&mut self.store, &mut host.disabled, report);
        write_active_particles(&mut self.store, &mut host.active_holds, host.ticks, report);
        let (finished, cylinder) = (report.finished, report.cylinder);
        // Looking tags up before the start delay ends would miss actors spawned during it.
        let store = &self.store;
        let updates = |p: &ParticleReport| !p.all_particles_dead && p.initial_delay <= delta && !store.read_or(p.emitter, classes::ParticleEmitter::Disabled, false);
        let beams: Vec<_> = report.emitters.iter().filter(|p| store.is_a(p.emitter, Kind::BeamEmitter) && updates(p) && beam_hit_list_outdated(store, p.emitter)).map(|p| p.emitter).collect();
        for beam in beams {
            self.update_beam_hit_list(beam);
        }
        let collide = cylinder.is_some();
        if collide != self.store.read_or(actor, classes::Emitter::ActorForcesEnabled, false) {
            let native = group::Placement::SetCollision;
            crate::natives::call(self, crate::natives::Source::Known(native.into()), Some(actor), &mut [collide, false, false].map(Value::Bool))?;
            self.store.set_unstamped(actor, classes::Emitter::ActorForcesEnabled, Value::Bool(collide));
            // Touch events can replace the children or delete the actor, so the rest of the report no longer applies.
            if self.store.is_deleted(actor) || !self.store.objects_of(actor, classes::Emitter::Emitters).flatten().eq(emitters.iter().copied()) {
                return Ok(());
            }
        }
        if let Some(size) = cylinder {
            self.resize_actor_forces(actor, size)?;
        }
        if finished && !emitters.is_empty() && self.store.read_or(actor, classes::Emitter::AutoDestroy, false) {
            self.destroy(actor)?;
        }
        Ok(())
    }

    fn note_emitter_settings(&mut self, actor: ObjectId) {
        let (store, host) = (&self.store, &mut self.actor_fx.emitters);
        if host.settings.get(&actor).is_some_and(|&(read_at, _)| store.object(actor).written() < read_at) {
            return;
        }
        let now = Settings::read(store, actor);
        if host.settings.get(&actor).is_none_or(|(_, held)| *held != now) {
            host.settings_changed.push(actor);
        }
        host.settings.insert(actor, (store.stamp(), now));
    }

    fn resize_actor_forces(&mut self, actor: ObjectId, [radius, height]: [f32; 2]) -> Result<(), Error> {
        if [radius, height] != [classes::Emitter::EmitterRadius, classes::Emitter::EmitterHeight].map(|size| self.store.read_or(actor, size, 0.0)) {
            self.store.set_unstamped(actor, classes::Emitter::EmitterRadius, Value::Float(radius));
            self.store.set_unstamped(actor, classes::Emitter::EmitterHeight, Value::Float(height));
            let native = group::Placement::SetCollisionSize;
            crate::natives::call(self, crate::natives::Source::Known(native.into()), Some(actor), &mut [Value::Float(radius), Value::Float(height)])?;
        }
        Ok(())
    }
}

fn beam_hit_list_outdated(store: &ObjectStore, emitter: ObjectId) -> bool {
    store.array_len(emitter, classes::BeamEmitter::HitActors) != store.array_len(emitter, classes::BeamEmitter::BeamEndPoints)
}

pub(crate) fn initialize_particle_fields(store: &mut ObjectStore, emitter: ObjectId) {
    use classes::{ParticleEmitter as P, SpriteEmitter as S, StripEmitter as T};
    let max = store.read_or(emitter, P::MaxParticles, 0);
    let extent = store.vector(emitter, P::ExtentMultiplier);
    let normal = store.vector(emitter, (S::ProjectionNormal, T::ProjectionNormal));
    store.set_unstamped(emitter, P::MaxActiveParticles, Value::Int(max));
    store.set_unstamped(emitter, P::RealExtentMultiplier, Value::Vector(extent));
    store.set_unstamped(emitter, (S::RealProjectionNormal, T::RealProjectionNormal), Value::Vector(normal.safe_normal()));
    store.set_unstamped(emitter, P::Initialized, Value::Bool(true));
}

fn own_emitters(store: &mut ObjectStore, actor: ObjectId, emitters: &[ObjectId]) {
    let fogless = store.read_or(actor, classes::Emitter::DisableFogging, false);
    let mut projectors = false;
    for &emitter in emitters {
        if store.read_or(emitter, classes::ParticleEmitter::Disabled, false) {
            continue;
        }
        projectors |= store.read_or(emitter, classes::ParticleEmitter::AcceptsProjectors, false);
        let real_fogless = fogless || store.read_or(emitter, classes::ParticleEmitter::DisableFogging, false);
        store.set_unstamped(emitter, classes::ParticleEmitter::Owner, Value::Object(Some(actor)));
        if !store.read_or(emitter, classes::ParticleEmitter::Initialized, false) {
            initialize_particle_fields(store, emitter);
        }
        store.set_unstamped(emitter, classes::ParticleEmitter::RealDisableFogging, Value::Bool(real_fogless));
    }
    store.set_unstamped(actor, classes::Emitter::Initialized, Value::Int(1));
    store.set_unstamped(actor, classes::Emitter::UseParticleProjectors, Value::Bool(projectors));
}

fn write_back(store: &mut ObjectStore, disabled: &mut FxHashSet<ObjectId>, report: &EmitterReport) {
    for p in &report.emitters {
        let disables = p.auto_disabled && !disabled.contains(&p.emitter);
        if !disables && store.read_or(p.emitter, classes::ParticleEmitter::Disabled, false) {
            continue;
        }
        store.set_unstamped(p.emitter, classes::ParticleEmitter::InitialDelay, Value::Float(p.initial_delay));
        store.set_unstamped(p.emitter, classes::ParticleEmitter::GlobalOffset, Value::Vector(p.global_offset));
        store.set_unstamped(p.emitter, classes::ParticleEmitter::WarmedUp, Value::Bool(p.warmed_up));
        store.set_unstamped(p.emitter, classes::ParticleEmitter::InactiveTime, Value::Float(p.inactive_time));
        store.set_unstamped(p.emitter, classes::ParticleEmitter::Inactive, Value::Bool(p.inactive));
        store.set_unstamped(p.emitter, classes::ParticleEmitter::AllParticlesDead, Value::Bool(p.all_particles_dead));
        store.set_unstamped(p.emitter, classes::ParticleEmitter::TimeTillReset, Value::Float(p.time_till_reset));
        if disables {
            store.set(p.emitter, classes::ParticleEmitter::Disabled, Value::Bool(true));
            disabled.insert(p.emitter);
        }
    }
    let (min, max) = report.bounding_box.unwrap_or_default();
    let bounds = Value::Struct(vec![Value::Vector(min), Value::Vector(max), Value::Byte(u8::from(report.bounding_box.is_some()))]);
    store.set_unstamped(report.actor, classes::Emitter::BoundingBox, bounds);
    store.set_unstamped(report.actor, classes::Emitter::GlobalOffset, Value::Vector(report.global_offset));
    store.set_unstamped(report.actor, classes::Emitter::TimeTillReset, Value::Float(report.time_till_reset));
}

fn write_active_particles(store: &mut ObjectStore, holds: &mut FxHashMap<ObjectId, ActiveHold>, tick: u64, report: &EmitterReport) {
    for p in &report.emitters {
        let hold = holds.entry(p.emitter).or_default();
        if store.object(p.emitter).written() >= hold.looked_at {
            hold.until = tick + REPORT_LAG_TICKS;
        }
        hold.looked_at = store.stamp();
        if tick >= hold.until {
            store.set_unstamped(p.emitter, classes::ParticleEmitter::ActiveParticles, Value::Int(p.active_particles));
            store.set_unstamped(p.emitter, classes::ParticleEmitter::ParticleIndex, Value::Int(p.particle_index));
        }
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/emitter.rs"]
mod tests;
