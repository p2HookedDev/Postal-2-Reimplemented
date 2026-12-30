use super::*;
use p2_script::flags::{CPF_PARM, FUNC_EVENT};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType, Script, token::Token};

const REPLACEMENT: &str = "Replacement";
const DELETE_ON_TOUCH: &str = "DeleteOnTouch";
const SPRITE: &str = "SpriteEmitter";
const TRAIL: &str = "SuperSpriteEmitter";
const STRIP: &str = "StripEmitter";
const SPAWN: &str = "SpawnParticle";
const SPAWN_LENGTH: &str = "SpawnParticleLength";
const FORCE_SPAWN: &str = "ForceSpawn";
const RESIZE: &str = "SetMaxParticles";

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
    let other = package.class("Other", None);
    package.property(other, "Disabled", PropertyType::Bool, 0);
    package.property(other, "ParticleIndex", PropertyType::Int, 0);
    let particles = package.class("ParticleEmitter", None);
    let disabled = package.property(particles, "Disabled", PropertyType::Bool, 0);
    let enable = package.function(particles, "EnableAgain", FUNC_EVENT);
    package.script(enable, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(disabled).token(Token::False).return_void());
    for name in ["DisableFogging", "AcceptsProjectors", "Initialized", "Inactive", "RealDisableFogging", "WarmedUp", "AllParticlesDead"] {
        package.property(particles, name, PropertyType::Bool, 0);
    }
    package.property(particles, "Owner", PropertyType::Object, 0);
    let index = package.property(particles, "ParticleIndex", PropertyType::Int, 0);
    let hold = package.function(particles, "HoldIndex", FUNC_EVENT);
    let script = Script::new().token(Token::Let).token(Token::InstanceVariable).object(index).token(Token::InstanceVariable).object(index);
    package.script(hold, script.return_void());
    for name in ["ActiveParticles", "MaxParticles", "MaxActiveParticles", "KillPending"] {
        package.property(particles, name, PropertyType::Int, 0);
    }
    for name in ["InactiveTime", "InitialDelay", "TimeTillReset"] {
        package.property(particles, name, PropertyType::Float, 0);
    }
    package.property(particles, "StartLocationOffset", PropertyType::Struct(vector), 0);
    let range = package.struct_type("Range");
    for member in ["Min", "Max"] {
        package.property(range, member, PropertyType::Float, 0);
    }
    package.property(particles, "LifetimeRange", PropertyType::Struct(range), 0);
    package.default_value(particles, "LifetimeRange", DefaultValue::Struct {
        name: "Range", fields: vec![("Min", DefaultValue::Float(4.0)), ("Max", DefaultValue::Float(4.0))],
    });
    let sprite = package.class(SPRITE, Some(particles));
    let trail = package.class(TRAIL, Some(sprite));
    for name in ["LineStart", "LineEnd"] {
        package.property(trail, name, PropertyType::Struct(vector), 0);
    }
    let strip = package.class(STRIP, Some(particles));
    for class in [trail, strip] {
        package.property(class, "AllowParticleSpawn", PropertyType::Bool, 0);
        package.default_value(class, "AllowParticleSpawn", DefaultValue::Bool(true));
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
    let p = ParticleReport { emitter, inactive: true, inactive_time, initial_delay: 0.25, time_till_reset: 2.0, warmed_up: true, all_particles_dead: false, auto_disabled: None, global_offset, active_particles: 0, particle_index: 0 };
    EmitterReport { actor, finished: false, cylinder: None, bounding_box: None, global_offset, time_till_reset: 4.0, emitters: vec![p] }
}

fn hosted_counts(vm: &mut TestVm, actor: ObjectId, particles: ObjectId, [active, index]: [i32; 2]) -> [i32; 2] {
    vm.store.next_stamp();
    let mut sent = report(actor, particles, 0.5);
    (sent.emitters[0].active_particles, sent.emitters[0].particle_index) = (active, index);
    vm.set_emitter_reports(vec![sent]);
    vm.emitter_tick(actor, 0.0).unwrap();
    [classes::ParticleEmitter::ActiveParticles, classes::ParticleEmitter::ParticleIndex].map(|count| vm.store.read_or(particles, count, 0))
}

fn edit_offset(vm: &mut TestVm, particles: ObjectId, x: i32) {
    vm.store.set_vector(particles, classes::ParticleEmitter::StartLocationOffset, Vector::new(x as f32, 0.0, 0.0));
}

fn finished_report(actor: ObjectId, children: &[ObjectId]) -> EmitterReport {
    let one = auto_disabled(report(actor, children[0], 0.5), 0);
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

fn auto_disabled(mut report: EmitterReport, revision: u32) -> EmitterReport {
    for p in &mut report.emitters {
        (p.all_particles_dead, p.auto_disabled) = (true, Some(revision));
    }
    report
}

type TestVm = Vm<std::sync::Arc<p2_package::Loader>>;

fn started_child(vm: &mut TestVm, actor: ObjectId, class: &str) -> ObjectId {
    use classes::ParticleEmitter as P;
    let class = vm.find_class("Fixture", class).unwrap();
    let child = vm.new_object(class, None);
    assert!(vm.store.set(child, P::MaxParticles, Value::Int(4)));
    set_children(vm, actor, &[Some(child)]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert_eq!(vm.store.read_or(child, P::Owner, None), Some(actor));
    assert_eq!(vm.store.read_or(child, P::MaxActiveParticles, 0), 4);
    child
}

fn all_dead(vm: &TestVm, child: ObjectId) -> bool {
    vm.store.get(child, classes::ParticleEmitter::AllParticlesDead) == Some(Value::Bool(true))
}

fn wakes(vm: &mut TestVm, actor: ObjectId, class: &str, (native, args): (&str, &[Value]), (field, value): (&str, Value)) -> bool {
    let child = started_child(vm, actor, class);
    assert!(vm.store.set(child, field, value), "{class} has no {field}");
    assert!(vm.store.set(child, classes::ParticleEmitter::AllParticlesDead, Value::Bool(true)));
    vm.call_native(native, Some(child), &mut args.to_vec()).unwrap();
    !all_dead(vm, child)
}

fn job_reporting_death(vm: &mut TestVm, actor: ObjectId, child: ObjectId, script: impl Fn(&mut TestVm, usize)) {
    vm.store.next_stamp();
    let mut sent = report(actor, child, 0.5);
    sent.emitters[0].all_particles_dead = true;
    vm.set_emitter_reports(vec![sent]);
    script(vm, 0);
    for moment in 1..=2 {
        vm.emitter_tick(actor, 0.0).unwrap();
        script(vm, moment);
    }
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
fn a_report_gap_releases_particle_counts_but_keeps_newer_script_assignments() {
    let (mut vm, actor, emitter) = emitter_vm("report-gap");
    let mut first = report(actor, emitter, 0.1);
    first.emitters[0].auto_disabled = Some(0);
    vm.set_emitter_reports(vec![first.clone()]);
    vm.emitter_tick(actor, 0.0).unwrap();
    let held = vm.actor_fx.emitters.active_holds[&emitter].until;
    assert_eq!(vm.store.particle_disable_revision(emitter), 1);
    vm.set_emitter_reports(vec![first.clone()]);
    assert_eq!(vm.actor_fx.emitters.active_holds[&emitter].until, held);
    vm.set_emitter_reports(Vec::new());
    assert!(vm.actor_fx.emitters.active_holds.is_empty());
    assert!(vm.store.set(emitter, classes::ParticleEmitter::Disabled, Value::Bool(false)));
    vm.set_emitter_reports(vec![first]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert!(!vm.store.read_or(emitter, classes::ParticleEmitter::Disabled, false));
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

    vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 0.75), 0)]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert!(vm.store.read_or(particles, classes::ParticleEmitter::Disabled, false));
    assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InactiveTime, 0.0), 0.75);

    vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 1.0), 0)]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert_eq!(vm.store.read_or(particles, classes::ParticleEmitter::InactiveTime, 0.0), 0.75, "a disabled emitter is left alone");

    vm.store.set(particles, classes::ParticleEmitter::Disabled, Value::Bool(false));
    vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 1.0), 0)]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert!(!vm.store.read_or(particles, classes::ParticleEmitter::Disabled, false), "a report from before a script's enable does not undo it");

    vm.set_emitter_reports(vec![auto_disabled(report(actor, particles, 1.0), 2)]);
    vm.emitter_tick(actor, 0.0).unwrap();
    assert!(vm.store.read_or(particles, classes::ParticleEmitter::Disabled, false), "the emitter ended again after the enable");
    assert_eq!(vm.store.particle_disable_revision(particles), 3);
}

#[test]
fn an_inherited_script_assignment_marks_only_the_child_it_restarts() {
    use classes::ParticleEmitter as P;
    let (mut vm, actor, beam) = beam_vm("script-enables-a-beam");
    let other = vm.find_class("Fixture", "Other").unwrap();
    let other = vm.new_object(other, None);
    vm.store.next_stamp();
    let old = vm.store.object(other).drawn();
    assert!(vm.store.set(other, "Disabled", Value::Bool(false)));
    assert_eq!(vm.store.object(other).drawn(), old);
    assert_eq!(vm.store.particle_disable_revision(other), 0);
    for revision in 1..=2 {
        vm.store.next_stamp();
        vm.event(beam, "EnableAgain", []).unwrap();
        assert_eq!(vm.store.particle_disable_revision(beam), revision);
        assert_eq!(vm.store.object(beam).drawn(), vm.store.stamp());
    }
    assert!(vm.store.set(beam, P::ActiveParticles, Value::Int(3)));
    assert!(vm.store.set(beam, P::ParticleIndex, Value::Int(2)));
    for _ in 0..4 {
        vm.store.next_stamp();
        vm.set_emitter_reports(vec![auto_disabled(report(actor, beam, 0.5), 1)]);
        vm.emitter_tick(actor, 0.0).unwrap();
        for field in [P::Disabled, P::Inactive, P::AllParticlesDead] {
            assert!(!vm.store.read_or(beam, field, true), "{field:?}");
        }
        assert_eq!(vm.store.read_or(beam, P::ActiveParticles, -1), 3);
        assert_eq!(vm.store.read_or(beam, P::ParticleIndex, -1), 2);
    }
    assert_eq!(hosted_counts(&mut vm, actor, beam, [1, 1]), [1, 1]);
}

#[test]
fn a_script_reassigning_an_inherited_particle_index_keeps_it_private_to_the_vm() {
    let (mut vm, _, _) = emitter_vm("counts-script-assignment");
    let [beam, other] = ["BeamEmitter", "Other"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    let old = vm.store.object(beam).drawn();
    for revision in 1..=2 {
        vm.store.next_stamp();
        vm.event(beam, "HoldIndex", []).unwrap();
        assert_eq!(vm.store.particle_count_revision(beam), revision);
        assert_eq!(vm.store.object(beam).written(), vm.store.stamp());
        assert_eq!(vm.store.object(beam).drawn(), old);
        assert_eq!(vm.store.particle_disable_revision(beam), 0);
    }
    assert!(vm.store.set(other, "ParticleIndex", Value::Int(1)));
    assert_eq!(vm.store.particle_count_revision(other), 0);
}

#[test]
fn active_particles_come_from_the_host_once_no_vm_write_is_newer_than_the_report() {
    let (mut vm, actor, particles) = emitter_vm("emitter-tick-active-particles");
    let counts = [[3, 3], [4, 0], [5, 1]].map(|pair| hosted_counts(&mut vm, actor, particles, pair));
    assert_eq!(counts, [[0, 0], [0, 0], [5, 1]], "a newly reported emitter waits out the report's lag");
    assert!(vm.store.set(particles, classes::ParticleEmitter::ActiveParticles, Value::Int(9)));
    let counts = [[6, 2], [7, 3], [10, 2]].map(|pair| hosted_counts(&mut vm, actor, particles, pair));
    assert_eq!(counts, [[9, 1], [9, 1], [10, 2]], "a pending spawn keeps the VM's count and slot together");
}

#[test]
fn particle_counts_arrive_while_a_script_edits_another_field_every_tick() {
    let (mut vm, actor, particles) = emitter_vm("counts-during-unrelated-edits");
    let seen = [[7, 2], [8, 3], [9, 1], [10, 4]].map(|sent| {
        edit_offset(&mut vm, particles, sent[0]);
        hosted_counts(&mut vm, actor, particles, sent)
    });
    assert_eq!(seen, [[0, 0], [0, 0], [9, 1], [10, 4]]);
}

#[test]
fn assigning_either_count_its_own_value_restarts_the_hold_and_other_edits_do_not() {
    use classes::ParticleEmitter as P;
    let (mut vm, actor, particles) = emitter_vm("counts-assigned-again");
    for count in [P::ActiveParticles, P::ParticleIndex] {
        let settled = [[5, 2]; 3].map(|sent| hosted_counts(&mut vm, actor, particles, sent));
        assert_eq!(settled[2], [5, 2], "{count:?}: setup");
        let seen = [([6, 3], true), ([7, 1], true), ([8, 4], false), ([9, 6], false)].map(|(sent, assigned)| {
            if assigned {
                let same = vm.store.read_or(particles, count, -1);
                assert!(vm.store.set(particles, count, Value::Int(same)));
            }
            edit_offset(&mut vm, particles, sent[0]);
            hosted_counts(&mut vm, actor, particles, sent)
        });
        assert_eq!(seen, [[5, 2], [5, 2], [5, 2], [9, 6]], "{count:?}");
    }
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

#[test]
fn a_direct_spawn_wakes_a_sprite_emitter_at_once_only_when_a_particle_can_start() {
    let (mut vm, actor, _) = emitter_vm("wake-sprites");
    let lifetime = |min, max| ("LifetimeRange", Value::Struct(vec![Value::Float(min), Value::Float(max)]));
    for class in [SPRITE, TRAIL] {
        for (edit, expected) in [
            (("MaxParticles", Value::Int(1)), true),
            (lifetime(0.0, 1.0), true),
            (("Owner", Value::Object(None)), false),
            (("MaxParticles", Value::Int(0)), false),
            (("MaxActiveParticles", Value::Int(0)), false),
            (("KillPending", Value::Int(1)), false),
            (lifetime(1.0, 0.0), false),
        ] {
            let case = format!("{class} {edit:?}");
            assert_eq!(wakes(&mut vm, actor, class, (SPAWN, &[Value::Int(1)]), edit), expected, "{case}");
        }
    }
    let forbidden = ("AllowParticleSpawn", Value::Bool(false));
    assert!(wakes(&mut vm, actor, TRAIL, (SPAWN, &[Value::Int(1)]), forbidden), "a direct sprite spawn ignores AllowParticleSpawn");
}

#[test]
fn a_strip_spawn_wakes_its_emitter_without_looking_at_kill_pending_or_lifetime() {
    let (mut vm, actor, _) = emitter_vm("wake-strips");
    let calls: [(&str, &[Value]); 2] = [(SPAWN, &[Value::Int(1)]), (FORCE_SPAWN, &[Value::Int(19), Value::Float(0.7)])];
    for call in calls {
        for (edit, expected) in [
            (("MaxParticles", Value::Int(1)), true),
            (("KillPending", Value::Int(1)), true),
            (("LifetimeRange", Value::Struct(vec![Value::Float(0.0); 2])), true),
            (("Owner", Value::Object(None)), false),
            (("MaxParticles", Value::Int(0)), false),
            (("AllowParticleSpawn", Value::Bool(false)), false),
        ] {
            let case = format!("{call:?} {edit:?}");
            assert_eq!(wakes(&mut vm, actor, STRIP, call, edit), expected, "{case}");
        }
    }
    assert!(!wakes(&mut vm, actor, STRIP, (SPAWN, &[Value::Int(1)]), ("MaxActiveParticles", Value::Int(0))), "no usable slots");
}

#[test]
fn a_direct_spawn_of_no_particles_wakes_nothing() {
    let (mut vm, actor, _) = emitter_vm("wake-no-amount");
    for class in [SPRITE, TRAIL, STRIP] {
        for amount in [0, -1] {
            assert!(!wakes(&mut vm, actor, class, (SPAWN, &[Value::Int(amount)]), ("MaxParticles", Value::Int(4))), "{class} {amount}");
        }
    }
}

#[test]
fn an_old_report_cannot_undo_a_restart_and_a_new_one_can_end_it() {
    let (mut vm, actor, _) = emitter_vm("wake-report-lag");
    let exact_spacing = vec![Value::Vector(Vector::ZERO), Value::Vector(Vector::new(2.0, 0.0, 0.0)), Value::Float(2.0)];
    let calls = [
        (SPRITE, SPAWN, vec![Value::Int(1)]),
        (TRAIL, SPAWN, vec![Value::Int(1)]),
        (TRAIL, SPAWN_LENGTH, exact_spacing),
        (STRIP, SPAWN, vec![Value::Int(1)]),
        (STRIP, FORCE_SPAWN, vec![Value::Int(19), Value::Float(0.7)]),
        (TRAIL, RESIZE, vec![Value::Int(4)]),
        (STRIP, RESIZE, vec![Value::Int(4)]),
    ];
    for (class, native, args) in calls {
        for moment in 0..=2 {
            for calling_jobs in [1, 2] {
                let case = format!("{class} {native} at moment {moment} of {calling_jobs} jobs");
                let child = started_child(&mut vm, actor, class);
                for _ in 0..3 {
                    job_reporting_death(&mut vm, actor, child, |_, _| {});
                }
                assert!(all_dead(&vm, child), "{case}: setup");
                for job in 0..calling_jobs {
                    job_reporting_death(&mut vm, actor, child, |vm, now| {
                        if now == moment {
                            vm.call_native(native, Some(child), &mut args.clone()).unwrap();
                        }
                    });
                    assert!(!all_dead(&vm, child), "{case}: calling job {job}");
                }
                let edit_another_field = |vm: &mut TestVm, now: usize| {
                    vm.store.set_vector(child, classes::ParticleEmitter::StartLocationOffset, Vector::new(now as f32, 0.0, 0.0));
                };
                job_reporting_death(&mut vm, actor, child, edit_another_field);
                assert!(!all_dead(&vm, child), "{case}: overlapped job");
                job_reporting_death(&mut vm, actor, child, edit_another_field);
                assert!(all_dead(&vm, child), "{case}: a fresh death report was lost during an unrelated edit");
            }
        }
    }
}
