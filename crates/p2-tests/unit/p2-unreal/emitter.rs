use super::*;
use p2_script::flags::{CPF_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};

const REPLACEMENT: &str = "Replacement";
const DELETE_ON_TOUCH: &str = "DeleteOnTouch";

fn emitter_vm(folder: &str) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId, ObjectId) {
    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let actor = package.class("Actor", None);
    let [deleted, ..] = ["bDeleteMe", "bCollideActors", "bBlockNonZeroExtentTraces"].map(|name| package.property(actor, name, PropertyType::Bool, 0));
    package.property(actor, "Location", PropertyType::Struct(vector), 0);
    package.property(actor, "Tag", PropertyType::Name, 0);
    package.array_property(actor, "Touching", PropertyType::Object, 0);
    for name in ["CollisionRadius", "CollisionHeight"] {
        package.property(actor, name, PropertyType::Float, 0);
    }
    let emitter = package.class("Emitter", Some(actor));
    let children = package.array_property(emitter, "Emitters", PropertyType::Object, 0);
    let replacement = package.property(emitter, REPLACEMENT, PropertyType::Object, 0);
    let deletes = package.property(emitter, DELETE_ON_TOUCH, PropertyType::Bool, 0);
    for event in ["Touch", "UnTouch"] {
        package.probe(emitter, crate::states::probe_bit(event).unwrap());
        let function = package.function(emitter, event, FUNC_EVENT);
        package.property(function, "Other", PropertyType::Object, CPF_PARM);
        let code = Script::new()
            .token(Token::Let).token(Token::DynArrayElement).token(Token::IntZero).token(Token::InstanceVariable).object(children)
            .token(Token::InstanceVariable).object(replacement)
            .token(Token::LetBool).token(Token::InstanceVariable).object(deleted).token(Token::InstanceVariable).object(deletes);
        package.script(function, code.return_void());
    }
    for name in ["AutoDestroy", "AutoReset", "DisableFogging", "UseParticleProjectors", "ActorForcesEnabled"] {
        package.property(emitter, name, PropertyType::Bool, 0);
    }
    package.property(emitter, "Initialized", PropertyType::Int, 0);
    for name in ["TimeTillReset", "EmitterRadius", "EmitterHeight"] {
        package.property(emitter, name, PropertyType::Float, 0);
    }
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
    let end_point = package.struct_type("ParticleBeamEndPoint");
    package.property(end_point, "ActorTag", PropertyType::Name, 0);
    package.property(end_point, "Weight", PropertyType::Float, 0);
    let beam = package.class("BeamEmitter", Some(particles));
    package.array_property(beam, "BeamEndPoints", PropertyType::Struct(end_point), 0);
    package.array_property(beam, "HitActors", PropertyType::Object, 0);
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
    vm.emitter_tick(actor, 0.0).unwrap();
    vm.store.read_or(particles, classes::ParticleEmitter::ActiveParticles, 0)
}

fn finished_report(actor: ObjectId, children: &[ObjectId]) -> EmitterReport {
    let one = auto_disabled(report(actor, children[0], 0.5));
    let emitters = children.iter().map(|&emitter| ParticleReport { emitter, ..one.emitters[0] }).collect();
    EmitterReport { finished: true, cylinder: Some([30.0, 40.0]), emitters, ..one }
}

fn set_children(vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, actor: ObjectId, children: &[Option<ObjectId>]) {
    let children = children.iter().map(|&child| Value::Object(child)).collect();
    assert!(vm.store.set(actor, classes::Emitter::Emitters, Value::Array(children)));
}

fn beam_vm(folder: &str) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId, ObjectId) {
    let (mut vm, actor, _) = emitter_vm(folder);
    let class = vm.find_class("Fixture", "BeamEmitter").unwrap();
    let beam = vm.new_object(class, None);
    set_children(&mut vm, actor, &[Some(beam)]);
    (vm, actor, beam)
}

fn tagged_actor(vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, tag: &str) -> ObjectId {
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let (actor, tag) = (vm.new_object(class, None), vm.intern(tag));
    assert!(vm.store.set(actor, classes::Actor::Tag, Value::Name(tag)));
    actor
}

fn set_end_points(vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, beam: ObjectId, tags: &[&str]) {
    let ends = tags.iter().map(|tag| Value::Struct(vec![Value::Name(vm.intern(tag)), Value::Float(1.0)])).collect();
    assert!(vm.store.set(beam, classes::BeamEmitter::BeamEndPoints, Value::Array(ends)));
}

fn hit_actors(vm: &Vm<std::sync::Arc<p2_package::Loader>>, beam: ObjectId) -> Vec<Option<ObjectId>> {
    vm.store.objects_of(beam, classes::BeamEmitter::HitActors).collect()
}

fn touching_peer(vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, actor: ObjectId) -> ObjectId {
    use classes::Actor as A;
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let peer = vm.new_object(class, None);
    for blocks in [actor, peer] {
        assert!(vm.store.set(blocks, A::bBlockNonZeroExtentTraces, Value::Bool(true)));
    }
    assert!(vm.store.set(peer, A::bCollideActors, Value::Bool(true)));
    for size in [A::CollisionRadius, A::CollisionHeight] {
        assert!(vm.store.set(peer, size, Value::Float(10.0)));
    }
    peer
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
    vm.emitter_tick(actor, 0.0).unwrap();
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
    vm.emitter_tick(actor, 0.0).unwrap();
    assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::Owner, None), Some(actor));
    assert!(vm.store.read_or(particles, classes::ParticleEmitter::Inactive, false));
    assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InactiveTime, 0.0), 0.5);
    assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InitialDelay, 0.0), 0.25);
    assert_eq!(vm.store.read_or(actor, classes::Emitter::Initialized, 0), 1);
    assert_eq!(vm.store.read_or(actor, classes::Emitter::TimeTillReset, 0.0), 4.0);
    assert_eq!(vm.store.vector(actor, classes::Emitter::GlobalOffset), Vector::new(1.0, 2.0, 3.0));
    assert!(!vm.store.read_or(particles, classes::ParticleEmitter::Disabled, false));

    vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 0.75))]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert!(vm.store.read_or(particles, classes::ParticleEmitter::Disabled, false));
    assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InactiveTime, 0.0), 0.75);

    vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 1.0))]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InactiveTime, 0.0), 0.75, "a disabled emitter is left alone");

    vm.store.set(particles, classes::ParticleEmitter::Disabled, Value::Bool(false));
    vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 1.0))]);
    vm.emitter_tick(actor, 0.0).unwrap();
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
    vm.emitter_tick(actor, 0.0).unwrap();
    vm.store.set(particles, classes::ParticleEmitter::MaxParticles, Value::Int(9));
    vm.emitter_tick(actor, 0.0).unwrap();
    assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::MaxActiveParticles, 0), 6);
}

#[test]
fn emitter_settings_reach_the_host_on_the_first_tick_and_after_a_script_changes_them() {
    let (mut vm, actor, _) = emitter_vm("emitter-tick-settings");
    vm.emitter_tick(actor, 0.0).unwrap();
    assert_eq!(vm.take_changed_emitter_settings(), [actor]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert!(vm.take_changed_emitter_settings().is_empty());
    vm.store.set(actor, classes::Emitter::AutoReset, Value::Bool(true));
    vm.emitter_tick(actor, 0.0).unwrap();
    assert_eq!(vm.take_changed_emitter_settings(), [actor]);
    vm.store.set(actor, classes::Emitter::AutoDestroy, Value::Bool(true));
    assert_eq!(vm.take_changed_emitter_settings(), [actor], "a write after the emitter's tick reaches the host the same frame");
}

#[test]
fn a_report_from_before_a_child_list_change_is_not_applied() {
    use classes::{Emitter as E, ParticleEmitter as P};

    let changes: [(&str, &[usize]); 5] = [("removed", &[0]), ("reordered", &[1, 0]), ("replaced", &[0, 2]), ("added", &[0, 1, 2]), ("emptied", &[])];
    for (change, now) in changes {
        let (mut vm, actor, first) = emitter_vm(&format!("emitter-tick-stale-{change}"));
        let class = vm.find_class("Fixture", "ParticleEmitter").unwrap();
        let children = [first, vm.new_object(class, None), vm.new_object(class, None)];
        for child in children {
            vm.store.set(child, P::MaxParticles, Value::Int(6));
        }
        vm.store.set(actor, E::AutoDestroy, Value::Bool(true));
        set_children(&mut vm, actor, &now.iter().map(|&at| Some(children[at])).collect::<Vec<_>>());
        vm.set_emitter_reports(vec![finished_report(actor, &children[..2])]);
        vm.emitter_tick(actor, 0.0).unwrap();

        assert!(!vm.store.is_deleted(actor), "{change}");
        assert!(!vm.store.read_or(actor, E::ActorForcesEnabled, false), "{change}");
        assert_eq!(vm.store.read_or(actor, classes::Actor::CollisionRadius, 0.0), 0.0, "{change}");
        assert_eq!(vm.store.read_or(actor, E::TimeTillReset, 0.0), 0.0, "{change}");
        for (at, child) in children.into_iter().enumerate() {
            assert!(!vm.store.read_or(child, P::Disabled, false), "{change} {at}");
            assert_eq!(vm.store.read_or(child, P::InactiveTime, 0.0), 0.0, "{change} {at}");
            let (owner, slots) = if now.contains(&at) { (Some(actor), 6) } else { (None, 0) };
            assert_eq!(vm.store.read_or(child, P::Owner, None), owner, "{change} {at}");
            assert_eq!(vm.store.read_or(child, P::MaxActiveParticles, 0), slots, "{change} {at}");
        }
        assert_eq!(vm.take_changed_emitter_settings(), [actor], "{change}");
    }
}

#[test]
fn a_report_applies_again_once_it_names_the_current_children() {
    use classes::{Emitter as E, ParticleEmitter as P};

    let (mut vm, actor, first) = emitter_vm("emitter-tick-current-list");
    let class = vm.find_class("Fixture", "ParticleEmitter").unwrap();
    let [second, removed] = [(); 2].map(|()| vm.new_object(class, None));
    set_children(&mut vm, actor, &[Some(first), None, Some(second)]);
    vm.set_emitter_reports(vec![finished_report(actor, &[first, removed, second])]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert!(!vm.store.read_or(first, P::Disabled, false));

    vm.set_emitter_reports(vec![finished_report(actor, &[first, second])]);
    vm.emitter_tick(actor, 0.0).unwrap();
    for child in [first, second] {
        assert!(vm.store.read_or(child, P::Disabled, false), "an auto-disable skipped as stale is written later");
        assert_eq!(vm.store.read_or(child, P::InactiveTime, 0.0), 0.5);
    }
    assert!(!vm.store.read_or(removed, P::Disabled, false));
    assert!(vm.store.read_or(actor, E::ActorForcesEnabled, false));
    assert_eq!([classes::Actor::CollisionRadius, classes::Actor::CollisionHeight].map(|size| vm.store.read_or(actor, size, 0.0)), [30.0, 40.0]);
    assert!(!vm.store.is_deleted(actor), "the actor does not destroy itself");

    vm.store.set(actor, E::AutoDestroy, Value::Bool(true));
    vm.emitter_tick(actor, 0.0).unwrap();
    assert!(vm.store.is_deleted(actor));
}

#[test]
fn a_touch_event_that_replaces_the_children_ends_the_report() {
    use classes::{Actor as A, Emitter as E};

    for enters in [true, false] {
        let (mut vm, actor, old) = emitter_vm(&format!("emitter-tick-touch-replaces-{enters}"));
        let class = vm.find_class("Fixture", "ParticleEmitter").unwrap();
        let new = vm.new_object(class, None);
        let peer = touching_peer(&mut vm, actor);
        assert!(vm.store.set(actor, REPLACEMENT, Value::Object(Some(new))));
        assert!(vm.store.set(actor, E::AutoDestroy, Value::Bool(true)));
        let mut stale = finished_report(actor, &[old]);
        if !enters {
            stale.cylinder = None;
            assert!(vm.store.set(actor, E::ActorForcesEnabled, Value::Bool(true)));
            assert!(vm.store.set(actor, A::bCollideActors, Value::Bool(true)));
            assert!(vm.link_touching(actor, peer));
        }
        vm.set_emitter_reports(vec![stale]);
        vm.emitter_tick(actor, 0.0).unwrap();

        assert_eq!(vm.store.object_list(actor, E::Emitters), [new], "the event ran");
        assert!(!vm.store.is_deleted(actor), "enters: {enters}");
        assert_eq!(vm.store.read_or(actor, E::ActorForcesEnabled, !enters), enters);
        assert_eq!(vm.store.read_or(actor, A::bCollideActors, !enters), enters);
        assert_eq!([E::EmitterRadius, E::EmitterHeight].map(|size| vm.store.read_or(actor, size, -1.0)), [0.0; 2]);
        assert_eq!([A::CollisionRadius, A::CollisionHeight].map(|size| vm.store.read_or(actor, size, -1.0)), [0.0; 2]);

        vm.set_emitter_reports(vec![EmitterReport { finished: false, ..finished_report(actor, &[new]) }]);
        vm.emitter_tick(actor, 0.0).unwrap();
        assert!(vm.store.read_or(actor, E::ActorForcesEnabled, false));
        assert_eq!([A::CollisionRadius, A::CollisionHeight].map(|size| vm.store.read_or(actor, size, -1.0)), [30.0, 40.0]);
    }
}

#[test]
fn an_actor_deleted_by_its_touch_event_is_not_resized() {
    use classes::{Actor as A, Emitter as E};

    let (mut vm, actor, child) = emitter_vm("emitter-tick-touch-deletes");
    touching_peer(&mut vm, actor);
    assert!(vm.store.set(actor, REPLACEMENT, Value::Object(Some(child))));
    assert!(vm.store.set(actor, DELETE_ON_TOUCH, Value::Bool(true)));
    vm.set_emitter_reports(vec![finished_report(actor, &[child])]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert!(vm.store.is_deleted(actor), "the event ran");
    assert_eq!(vm.store.read_or(actor, E::EmitterRadius, -1.0), 0.0);
    assert_eq!(vm.store.read_or(actor, A::CollisionRadius, -1.0), 0.0);
}

#[test]
fn a_beam_hit_list_is_looked_up_again_only_when_its_length_differs() {
    let (mut vm, _, beam) = beam_vm("beam-hit-count");
    let [first, second, other] = ["Target", "Target", "Other"].map(|tag| tagged_actor(&mut vm, tag));
    set_end_points(&mut vm, beam, &["target", "Nobody", "Other"]);
    vm.update_beam_hit_list(beam);
    assert_eq!(hit_actors(&vm, beam), [Some(first), None, Some(other)]);

    let late = tagged_actor(&mut vm, "Nobody");
    set_end_points(&mut vm, beam, &["Other", "Nobody", "Target"]);
    vm.update_beam_hit_list(beam);
    assert_eq!(hit_actors(&vm, beam), [Some(first), None, Some(other)], "edited tags and a late actor leave the cache");

    assert!(vm.destroy(first).unwrap());
    set_end_points(&mut vm, beam, &["Target", "Nobody"]);
    vm.update_beam_hit_list(beam);
    assert_eq!(hit_actors(&vm, beam), [Some(second), Some(late)]);

    set_end_points(&mut vm, beam, &[]);
    vm.update_beam_hit_list(beam);
    assert!(hit_actors(&vm, beam).is_empty());
}

#[test]
fn a_hit_list_a_script_filled_stays_while_its_length_fits() {
    let (mut vm, actor, beam) = beam_vm("beam-hit-script");
    let target = tagged_actor(&mut vm, "Target");
    set_end_points(&mut vm, beam, &["Target", "Target"]);
    let chosen = [Some(actor), None].map(Value::Object).to_vec();
    assert!(vm.store.set(beam, classes::BeamEmitter::HitActors, Value::Array(chosen)));
    vm.update_beam_hit_list(beam);
    assert_eq!(hit_actors(&vm, beam), [Some(actor), None]);

    assert!(vm.store.set(beam, classes::BeamEmitter::HitActors, Value::Array(Vec::new())));
    vm.update_beam_hit_list(beam);
    assert_eq!(hit_actors(&vm, beam), [Some(target); 2]);
}

#[test]
fn filling_a_hit_list_does_not_mark_the_beam_written() {
    let (mut vm, _, beam) = beam_vm("beam-hit-stamp");
    let target = tagged_actor(&mut vm, "Target");
    set_end_points(&mut vm, beam, &["Target"]);
    let written = vm.store.object(beam).written();
    vm.store.next_stamp();
    vm.update_beam_hit_list(beam);
    assert_eq!(hit_actors(&vm, beam), [Some(target)]);
    assert_eq!(vm.store.object(beam).written(), written);
}

#[test]
fn the_tick_fills_the_hit_list_of_a_beam_about_to_update() {
    use classes::ParticleEmitter as P;

    let (mut vm, actor, beam) = beam_vm("beam-hit-tick");
    let target = tagged_actor(&mut vm, "Target");
    set_end_points(&mut vm, beam, &["Target"]);
    let waiting = report(actor, beam, 0.0);
    vm.emitter_tick(actor, 1.0).unwrap();
    assert!(hit_actors(&vm, beam).is_empty(), "no report yet");

    vm.set_emitter_reports(vec![waiting.clone()]);
    vm.emitter_tick(actor, 0.125).unwrap();
    assert!(hit_actors(&vm, beam).is_empty(), "still in its start delay");

    vm.store.set(beam, P::Disabled, Value::Bool(true));
    vm.emitter_tick(actor, 0.25).unwrap();
    assert!(hit_actors(&vm, beam).is_empty(), "disabled");
    vm.store.set(beam, P::Disabled, Value::Bool(false));

    let mut dead = waiting.clone();
    dead.emitters[0].all_particles_dead = true;
    vm.set_emitter_reports(vec![dead]);
    vm.emitter_tick(actor, 0.25).unwrap();
    assert!(hit_actors(&vm, beam).is_empty(), "all particles dead");

    vm.set_emitter_reports(vec![waiting]);
    vm.emitter_tick(actor, 0.25).unwrap();
    assert_eq!(hit_actors(&vm, beam), [Some(target)], "the delay ends in this step");
}
