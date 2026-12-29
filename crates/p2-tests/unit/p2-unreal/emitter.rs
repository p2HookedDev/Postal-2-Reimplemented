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
