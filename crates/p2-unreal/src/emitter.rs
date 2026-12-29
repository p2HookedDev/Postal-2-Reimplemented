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

    pub(crate) fn emitter_tick(&mut self, actor: ObjectId) -> Result<(), Error> {
        if !self.store.is_a(actor, Kind::Emitter) || self.store.is_deleted(actor) {
            return Ok(());
        }
        self.note_emitter_settings(actor);
        let mut emitters = std::mem::take(&mut self.actor_fx.emitters.spare);
        emitters.clear();
        emitters.extend(self.store.objects_of(actor, classes::Emitter::Emitters).flatten());
        own_emitters(&mut self.store, actor, &emitters);
        let has_emitters = !emitters.is_empty();
        let host = &mut self.actor_fx.emitters;
        host.spare = emitters;
        let Some(&at) = host.report_index.get(&actor) else { return Ok(()) };
        let report = &host.reports[at];
        write_back(&mut self.store, &mut host.disabled, report);
        write_active_particles(&mut self.store, &mut host.active_holds, host.ticks, report);
        let (finished, cylinder) = (report.finished, report.cylinder);
        self.actor_force_collision(actor, cylinder)?;
        if finished && has_emitters && self.store.read_or(actor, classes::Emitter::AutoDestroy, false) {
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

    fn actor_force_collision(&mut self, actor: ObjectId, cylinder: Option<[f32; 2]>) -> Result<(), Error> {
        let collide = cylinder.is_some();
        if collide != self.store.read_or(actor, classes::Emitter::ActorForcesEnabled, false) {
            let native = group::Placement::SetCollision;
            crate::natives::call(self, crate::natives::Source::Known(native.into()), Some(actor), &mut [collide, false, false].map(Value::Bool))?;
            self.store.set_unstamped(actor, classes::Emitter::ActorForcesEnabled, Value::Bool(collide));
        }
        let Some([radius, height]) = cylinder else { return Ok(()) };
        if [radius, height] != [classes::Emitter::EmitterRadius, classes::Emitter::EmitterHeight].map(|size| self.store.read_or(actor, size, 0.0)) {
            self.store.set_unstamped(actor, classes::Emitter::EmitterRadius, Value::Float(radius));
            self.store.set_unstamped(actor, classes::Emitter::EmitterHeight, Value::Float(height));
            let native = group::Placement::SetCollisionSize;
            crate::natives::call(self, crate::natives::Source::Known(native.into()), Some(actor), &mut [Value::Float(radius), Value::Float(height)])?;
        }
        Ok(())
    }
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
            let max = store.read_or(emitter, classes::ParticleEmitter::MaxParticles, 0);
            store.set_unstamped(emitter, classes::ParticleEmitter::MaxActiveParticles, Value::Int(max));
        }
        store.set_unstamped(emitter, classes::ParticleEmitter::Initialized, Value::Bool(true));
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
mod tests {
    use super::*;
    use p2_test_package::{PackageBuilder, PropertyType};

    fn emitter_vm(folder: &str) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId, ObjectId) {
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let actor = package.class("Actor", None);
        let emitter = package.class("Emitter", Some(actor));
        package.array_property(emitter, "Emitters", PropertyType::Object, 0);
        for name in ["AutoDestroy", "AutoReset", "DisableFogging", "UseParticleProjectors"] {
            package.property(emitter, name, PropertyType::Bool, 0);
        }
        package.property(emitter, "Initialized", PropertyType::Int, 0);
        package.property(emitter, "TimeTillReset", PropertyType::Float, 0);
        package.property(emitter, "GlobalOffset", PropertyType::Struct(vector), 0);
        let particles = package.class("ParticleEmitter", None);
        for name in ["Disabled", "DisableFogging", "AcceptsProjectors", "Initialized", "Inactive", "RealDisableFogging", "WarmedUp", "AllParticlesDead"] {
            package.property(particles, name, PropertyType::Bool, 0);
        }
        package.property(particles, "Owner", PropertyType::Object, 0);
        for name in ["ActiveParticles", "ParticleIndex", "MaxParticles", "MaxActiveParticles"] {
            package.property(particles, name, PropertyType::Int, 0);
        }
        for name in ["InactiveTime", "InitialDelay", "TimeTillReset"] {
            package.property(particles, name, PropertyType::Float, 0);
        }
        let dir = package.write_to_temp(folder).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let [actor, particles] = ["Emitter", "ParticleEmitter"].map(|name| {
            let class = vm.find_class("Fixture", name).unwrap();
            vm.new_object(class, None)
        });
        vm.store.set(actor, classes::Emitter::Emitters, Value::Array(vec![Value::Object(Some(particles))]));
        (vm, actor, particles)
    }

    fn report(actor: ObjectId, emitter: ObjectId, inactive_time: f32) -> EmitterReport {
        let global_offset = Vector::new(1.0, 2.0, 3.0);
        let p = ParticleReport { emitter, inactive: true, inactive_time, initial_delay: 0.25, time_till_reset: 2.0, warmed_up: true, all_particles_dead: false, auto_disabled: false, global_offset, active_particles: 0, particle_index: 0 };
        EmitterReport { actor, finished: false, cylinder: None, bounding_box: None, global_offset, time_till_reset: 4.0, emitters: vec![p] }
    }

    fn hosted_tick(vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, actor: ObjectId, particles: ObjectId, active: i32) -> i32 {
        vm.store.next_stamp();
        let mut sent = report(actor, particles, 0.5);
        (sent.emitters[0].active_particles, sent.emitters[0].particle_index) = (active, active % 4);
        vm.set_emitter_reports(vec![sent]);
        vm.emitter_tick(actor).unwrap();
        vm.store.read_or(particles, classes::ParticleEmitter::ActiveParticles, 0)
    }

    fn auto_disabled(mut report: EmitterReport) -> EmitterReport {
        for p in &mut report.emitters {
            (p.all_particles_dead, p.auto_disabled) = (true, true);
        }
        report
    }

    #[test]
    fn replacing_reports_returns_only_the_previous_snapshot() {
        let (mut vm, actor, emitter) = emitter_vm("report-reuse");
        let first = report(actor, emitter, 0.1);
        let second = report(actor, emitter, 0.2);
        let sent = vec![first.clone()];
        let buffer = sent[0].emitters.as_ptr();
        assert!(vm.replace_emitter_reports(sent).is_empty());
        let retired = vm.replace_emitter_reports(vec![second.clone()]);
        assert_eq!(retired[0].emitters.as_ptr(), buffer);
        assert_eq!(retired, [first]);
        assert_eq!(vm.replace_emitter_reports(Vec::new()), [second]);
        assert!(vm.actor_fx.emitters.report_index.is_empty());
    }

    #[test]
    fn report_gaps_release_particle_holds_and_disable_tracking() {
        let (mut vm, actor, emitter) = emitter_vm("report-gap");
        let mut first = report(actor, emitter, 0.1);
        first.emitters[0].auto_disabled = true;
        vm.set_emitter_reports(vec![first.clone()]);
        vm.emitter_tick(actor).unwrap();
        let held = vm.actor_fx.emitters.active_holds[&emitter].until;
        assert!(vm.actor_fx.emitters.disabled.contains(&emitter));
        vm.set_emitter_reports(vec![first]);
        assert_eq!(vm.actor_fx.emitters.active_holds[&emitter].until, held);
        vm.set_emitter_reports(Vec::new());
        assert!(vm.actor_fx.emitters.disabled.is_empty());
        assert!(vm.actor_fx.emitters.active_holds.is_empty());
    }

    #[test]
    fn the_tick_writes_the_hosts_step_back_and_an_auto_destroy_disable_once() {
        let (mut vm, actor, particles) = emitter_vm("emitter-tick-write-back");
        vm.set_emitter_reports(vec![report(actor, particles, 0.5)]);
        vm.emitter_tick(actor).unwrap();
        assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::Owner, None), Some(actor));
        assert!(vm.store.read_or(particles, classes::ParticleEmitter::Inactive, false));
        assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InactiveTime, 0.0), 0.5);
        assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InitialDelay, 0.0), 0.25);
        assert_eq!(vm.store.read_or(actor, classes::Emitter::Initialized, 0), 1);
        assert_eq!(vm.store.read_or(actor, classes::Emitter::TimeTillReset, 0.0), 4.0);
        assert_eq!(vm.store.vector(actor, classes::Emitter::GlobalOffset), Vector::new(1.0, 2.0, 3.0));
        assert!(!vm.store.read_or(particles, classes::ParticleEmitter::Disabled, false));

        vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 0.75))]);
        vm.emitter_tick(actor).unwrap();
        assert!(vm.store.read_or(particles, classes::ParticleEmitter::Disabled, false));
        assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InactiveTime, 0.0), 0.75);

        vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 1.0))]);
        vm.emitter_tick(actor).unwrap();
        assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InactiveTime, 0.0), 0.75, "a disabled emitter is left alone");

        vm.store.set(particles, classes::ParticleEmitter::Disabled, Value::Bool(false));
        vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 1.0))]);
        vm.emitter_tick(actor).unwrap();
        assert!(!vm.store.read_or(particles, classes::ParticleEmitter::Disabled, false), "a report from before a script's enable does not undo it");
    }

    #[test]
    fn active_particles_come_from_the_host_once_no_vm_write_is_newer_than_the_report() {
        let (mut vm, actor, particles) = emitter_vm("emitter-tick-active-particles");
        assert_eq!([3, 4, 5].map(|active| hosted_tick(&mut vm, actor, particles, active)), [0, 0, 5], "a newly reported emitter waits out the report's lag");
        assert!(vm.store.set(particles, classes::ParticleEmitter::ActiveParticles, Value::Int(9)));
        assert_eq!([6, 7, 10].map(|active| hosted_tick(&mut vm, actor, particles, active)), [9, 9, 10], "a spawn the host has not stepped yet keeps the VM's count");
        assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::ParticleIndex, -1), 2, "the slot comes back with the count");
    }

    #[test]
    fn the_first_tick_initialises_the_cap_from_max_particles_once() {
        let (mut vm, actor, particles) = emitter_vm("emitter-tick-max-active");
        vm.store.set(particles, classes::ParticleEmitter::MaxParticles, Value::Int(6));
        vm.emitter_tick(actor).unwrap();
        vm.store.set(particles, classes::ParticleEmitter::MaxParticles, Value::Int(9));
        vm.emitter_tick(actor).unwrap();
        assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::MaxActiveParticles, 0), 6);
    }

    #[test]
    fn emitter_settings_reach_the_host_on_the_first_tick_and_after_a_script_changes_them() {
        let (mut vm, actor, _) = emitter_vm("emitter-tick-settings");
        vm.emitter_tick(actor).unwrap();
        assert_eq!(vm.take_changed_emitter_settings(), [actor]);
        vm.emitter_tick(actor).unwrap();
        assert!(vm.take_changed_emitter_settings().is_empty());
        vm.store.set(actor, classes::Emitter::AutoReset, Value::Bool(true));
        vm.emitter_tick(actor).unwrap();
        assert_eq!(vm.take_changed_emitter_settings(), [actor]);
        vm.store.set(actor, classes::Emitter::AutoDestroy, Value::Bool(true));
        assert_eq!(vm.take_changed_emitter_settings(), [actor], "a write after the emitter's tick reaches the host the same frame");
    }
}
