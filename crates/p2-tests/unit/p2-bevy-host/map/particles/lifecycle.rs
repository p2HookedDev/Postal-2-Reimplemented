use super::*;

struct RoundTrip {
    vm: Vm<Arc<Loader>>,
    actor: ObjectId,
    pool: Particles,
    values: crate::emitter_changes::EmitterValues,
    reports: Vec<p2_unreal::emitter::EmitterReport>,
    snapshot: Vec<crate::actors::EmitterDisabled>,
    read_at: u64,
}

impl RoundTrip {
    const TICK: f32 = 0.1;

    fn game(folder: &str) -> Self {
        use p2_test_package::{DefaultValue, PackageBuilder, PropertyType as Ty};
        let mut package = PackageBuilder::new("Fixture");
        let base = package.class("Actor", None);
        let emitter = package.class("Emitter", Some(base));
        package.array_property(emitter, "Emitters", Ty::Object, 0);
        let particles = package.class("ParticleEmitter", None);
        for name in ["Disabled", "AutoDestroy", "RespawnDeadParticles", "AutomaticInitialSpawning"] {
            package.property(particles, name, Ty::Bool, 0);
        }
        package.property(particles, "Owner", Ty::Object, 0);
        package.property(particles, "Initialized", Ty::Bool, 0);
        for name in ["MaxParticles", "MaxActiveParticles", "ActiveParticles", "ParticleIndex", "KillPending"] {
            package.property(particles, name, Ty::Int, 0);
        }
        let range = package.struct_type("Range");
        for member in ["Min", "Max"] {
            package.property(range, member, Ty::Float, 0);
        }
        package.property(particles, "LifetimeRange", Ty::Struct(range), 0);
        package.default_value(particles, "LifetimeRange", DefaultValue::Struct {
            name: "Range", fields: vec![("Min", DefaultValue::Float(4.0)), ("Max", DefaultValue::Float(4.0))],
        });
        let sprite = package.class("SpriteEmitter", Some(particles));
        package.class("SuperSpriteEmitter", Some(sprite));
        let strip = package.class("StripEmitter", Some(particles));
        package.property(strip, "AllowParticleSpawn", Ty::Bool, 0);
        package.default_value(strip, "AllowParticleSpawn", DefaultValue::Bool(true));
        let dir = package.write_to_temp(folder).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load("Fixture").unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Emitter").unwrap();
        let actor = vm.new_object(class, None);
        Self { vm, actor, pool: Particles::default(), values: Default::default(), reports: Vec::new(), snapshot: Vec::new(), read_at: 0 }
    }

    fn child(&mut self, class: &str, limit: i32) -> ObjectId {
        let class = self.vm.find_class("Fixture", class).unwrap();
        let child = self.vm.new_object(class, None);
        self.set_limit(child, limit);
        child
    }

    fn first_host_read(&mut self) {
        let born = emitter_actor(&self.vm, self.actor).unwrap();
        let (props, draws): (Vec<_>, Vec<_>) = born.emitters.into_iter().enumerate()
            .map(|(source, (props, path))| (props, EmitterDraw { source, path, ..Default::default() }))
            .unzip();
        let mut host = particle_actor(self.actor, Entity::PLACEHOLDER, Emitter::new(born.settings, props, 1), draws);
        host.objects = born.objects;
        self.pool.actors.push(host);
        self.pool.index_particle_emitters(0);
    }

    fn new(folder: &str) -> (Self, [ObjectId; 2]) {
        let mut trip = Self::game(folder);
        let [ending, lasting] = ["SuperSpriteEmitter", "SpriteEmitter"].map(|class| trip.child(class, 2));
        assert!(trip.vm.store.set(ending, p2_unreal::classes::ParticleEmitter::AutoDestroy, p2_unreal::Value::Bool(true)));
        trip.order([ending, lasting]);
        trip.first_host_read();
        trip.host_tick();
        trip.vm_tick();
        trip.host_tick();
        assert_eq!(trip.disabled(ending), [false, true], "the host ends the child before the game hears of it");
        assert_eq!(trip.disabled(lasting), [false, false]);
        (trip, [ending, lasting])
    }

    fn resting(folder: &str, class: &str, limit: i32) -> (Self, ObjectId) {
        let mut trip = Self::game(folder);
        let child = trip.child(class, limit);
        trip.order([child]);
        trip.first_host_read();
        trip.host_tick();
        trip.tick_with(Vec::new());
        (trip, child)
    }

    fn order<const N: usize>(&mut self, children: [ObjectId; N]) {
        let children = children.map(|child| p2_unreal::Value::Object(Some(child))).to_vec();
        assert!(self.vm.store.set(self.actor, p2_unreal::classes::Emitter::Emitters, p2_unreal::Value::Array(children)));
    }

    fn enable(&mut self, child: ObjectId) {
        assert!(self.vm.store.set(child, p2_unreal::classes::ParticleEmitter::Disabled, p2_unreal::Value::Bool(false)));
    }

    fn set_limit(&mut self, child: ObjectId, limit: i32) {
        assert!(self.vm.store.set(child, p2_unreal::classes::ParticleEmitter::MaxParticles, p2_unreal::Value::Int(limit)));
    }

    fn resize(&mut self, child: ObjectId, slots: i32) {
        self.vm.call_native("SetMaxParticles", Some(child), &mut [p2_unreal::Value::Int(slots)]).unwrap();
    }

    fn spawn(&mut self, child: ObjectId, amount: i32) {
        self.vm.call_native("SpawnParticle", Some(child), &mut [p2_unreal::Value::Int(amount)]).unwrap();
    }

    fn vm_tick(&mut self) {
        self.tick_with(vec![emitter_report(&self.pool.actors[0], Vec::new())]);
    }

    fn overlapped_vm_tick(&mut self) {
        let before_the_newest_step = self.reports[self.reports.len() - 2].clone();
        self.tick_with(vec![before_the_newest_step]);
    }

    fn tick_with(&mut self, reports: Vec<p2_unreal::emitter::EmitterReport>) {
        self.vm.replace_emitter_reports(reports);
        self.vm.tick_actor(self.actor, Self::TICK).unwrap();
    }

    fn restore_after_failed_load(&mut self) {
        self.values = Default::default();
        self.snapshot.clear();
        self.tick_with(Vec::new());
    }

    fn host_tick(&mut self) {
        use p2_unreal::HostCommand;
        self.vm.store.next_stamp();
        let mark = self.vm.store.stamp();
        self.vm.store.next_stamp();
        let store = &self.vm.store;
        if self.snapshot.is_empty()
            || store.objects_of(self.actor, p2_unreal::classes::Emitter::Emitters).flatten().chain([self.actor]).any(|object| store.object(object).drawn() > self.read_at)
        {
            self.snapshot = crate::actors::emitters_disabled(&self.vm, self.actor);
            self.read_at = mark;
        }
        let changes = self.values.changes(&self.vm, &[self.actor], mark);
        let pending: Vec<_> = self.vm.take_commands(|command| matches!(command, HostCommand::Particle(_))).collect();
        let mut commands = Vec::new();
        for command in pending {
            let HostCommand::Particle(command) = command else { unreachable!() };
            commands.push(command.with_properties(|child| crate::actors::emitter_properties(&self.vm, child)));
        }
        self.pool.change_looks(changes, Vec::new());
        self.pool.apply_commands(Endings::Decide, commands, &[]);
        let host = &mut self.pool.actors[0];
        sync_disabled(host, &self.snapshot);
        for emitter in host.simulation.emitters_mut() {
            emitter.mark_rendered();
        }
        host.simulation.tick_owner(Self::TICK, Owner::default());
        self.reports.push(emitter_report(host, Vec::new()));
    }

    fn slot(&self, child: ObjectId) -> usize {
        self.pool.particle_emitters[&child].1
    }

    fn disabled(&self, child: ObjectId) -> [bool; 2] {
        let host = self.pool.actors[0].simulation.emitters()[self.slot(child)].props().disabled;
        [self.vm.store.read_or(child, p2_unreal::classes::ParticleEmitter::Disabled, false), host]
    }

    fn drawn(&self, child: ObjectId) -> usize {
        let mut submitted = DrawnActor::default();
        fill_draw_buffers(&self.pool.actors[0], &mut submitted, true, p2_particles::View::default());
        submitted.emitters[self.slot(child)].sprites.len()
    }

    fn picture(&self, child: ObjectId) -> ([bool; 2], usize) {
        (self.disabled(child), self.drawn(child))
    }

    fn slots(&self, child: ObjectId) -> [[usize; 2]; 2] {
        use p2_unreal::classes::ParticleEmitter as P;
        let game = [P::ActiveParticles, P::ParticleIndex].map(|field| usize::try_from(self.vm.store.read_or(child, field, -1)).unwrap());
        let host = &self.pool.actors[0].simulation.emitters()[self.slot(child)];
        [game, [host.active_particles(), host.particle_index()]]
    }

    fn limits(&self, child: ObjectId) -> [i32; 2] {
        let host = self.pool.actors[0].simulation.emitters()[self.slot(child)].props().max_particles;
        [self.vm.store.read_or(child, p2_unreal::classes::ParticleEmitter::MaxParticles, -1), host]
    }
}

#[test]
fn a_child_a_script_enables_in_the_tick_that_disabled_it_draws_its_new_particles() {
    let (mut trip, [ending, _]) = RoundTrip::new("child-enabled-in-the-same-tick");
    trip.vm_tick();
    assert_eq!(trip.disabled(ending), [true, true]);
    trip.enable(ending);
    trip.spawn(ending, 1);
    for _ in 0..2 {
        trip.host_tick();
        assert_eq!((trip.disabled(ending), trip.drawn(ending)), ([false, false], 1));
        trip.vm_tick();
        assert_eq!(trip.disabled(ending), [false, false]);
    }
}

#[test]
fn a_dead_child_enabled_again_is_disabled_again_in_the_game() {
    let (mut trip, [ending, _]) = RoundTrip::new("dead-child-enabled-again");
    trip.vm_tick();
    trip.host_tick();
    assert_eq!(trip.disabled(ending), [true, true]);
    trip.enable(ending);
    trip.vm_tick();
    assert_eq!(trip.disabled(ending), [false, true], "the report from before the script's write does not undo it");
    trip.host_tick();
    trip.vm_tick();
    assert_eq!(trip.disabled(ending), [true, true]);
    trip.enable(ending);
    trip.spawn(ending, 1);
    trip.host_tick();
    assert_eq!((trip.disabled(ending), trip.drawn(ending)), ([false, false], 1));
}

#[test]
fn an_enable_after_a_gap_in_the_reports_reaches_the_child() {
    let (mut trip, [ending, _]) = RoundTrip::new("child-enabled-after-a-report-gap");
    trip.vm_tick();
    trip.host_tick();
    trip.vm.replace_emitter_reports(Vec::new());
    trip.enable(ending);
    trip.spawn(ending, 1);
    trip.host_tick();
    trip.vm_tick();
    assert_eq!((trip.disabled(ending), trip.drawn(ending)), ([false, false], 1));
}

#[test]
fn a_snapshot_older_than_the_childs_end_does_not_enable_it() {
    let (mut trip, [ending, _]) = RoundTrip::new("snapshot-before-the-end");
    let early = crate::actors::emitters_disabled(&trip.vm, trip.actor);
    sync_disabled(&mut trip.pool.actors[0], &early);
    assert_eq!(trip.disabled(ending), [false, true]);
    trip.vm_tick();
    sync_disabled(&mut trip.pool.actors[0], &early);
    assert_eq!(trip.disabled(ending), [true, true]);
    trip.host_tick();
    assert_eq!(trip.disabled(ending), [true, true]);
    trip.enable(ending);
    trip.spawn(ending, 1);
    trip.host_tick();
    assert_eq!((trip.disabled(ending), trip.drawn(ending)), ([false, false], 1));
}

#[test]
fn a_spawn_after_resize_advances_the_empty_slot_until_the_actor_sets_its_owner() {
    use p2_unreal::{Value, classes::ParticleEmitter as P};
    let (mut trip, [child, _]) = RoundTrip::new("spawn-before-owner");
    trip.vm_tick();
    trip.host_tick();
    trip.enable(child);
    trip.vm.call_native("SetMaxParticles", Some(child), &mut [Value::Int(3)]).unwrap();
    assert_eq!(trip.vm.store.read_or(child, P::Owner, None), None);
    trip.spawn(child, 1);
    assert_eq!(trip.vm.store.read_or(child, P::ParticleIndex, -1), 1);
    trip.tick_with(Vec::new());
    assert_eq!(trip.vm.store.read_or(child, P::Owner, None), Some(trip.actor));
    trip.host_tick();
    assert_eq!(trip.picture(child), ([false, false], 0));
    let state = &trip.pool.actors[0].simulation.emitters()[trip.slot(child)];
    assert_eq!((state.active_particles(), state.particle_index(), state.last_serial()), (1, 1, 0));
    trip.spawn(child, 1);
    trip.host_tick();
    assert_eq!(trip.picture(child), ([false, false], 1));
    let state = &trip.pool.actors[0].simulation.emitters()[trip.slot(child)];
    assert_eq!((state.active_particles(), state.particle_index(), state.last_serial()), (2, 2, 1));
}

#[test]
fn a_reinitialized_child_that_ends_again_is_disabled_in_the_game() {
    let (mut trip, [ending, _]) = RoundTrip::new("reinitialized-child-ends-again");
    trip.vm_tick();
    trip.host_tick();
    trip.enable(ending);
    trip.resize(ending, 2);
    trip.host_tick();
    assert_eq!(trip.disabled(ending), [false, false]);
    trip.host_tick();
    assert_eq!(trip.disabled(ending), [false, true]);
    trip.vm_tick();
    assert_eq!(trip.disabled(ending), [true, true]);
}

#[test]
fn a_child_enabled_and_moved_in_the_tick_that_disabled_it_draws_at_its_new_place() {
    let (mut trip, [ending, lasting]) = RoundTrip::new("child-enabled-and-moved");
    trip.vm_tick();
    trip.enable(ending);
    trip.spawn(ending, 1);
    trip.order([lasting, ending]);
    trip.host_tick();
    assert_eq!([lasting, ending].map(|child| trip.slot(child)), [0, 1]);
    assert_eq!([lasting, ending].map(|child| trip.drawn(child)), [0, 1]);
    trip.vm_tick();
    assert_eq!([lasting, ending].map(|child| trip.disabled(child)), [[false; 2]; 2]);
}

#[derive(Clone, Copy, Debug)]
enum ScriptTime {
    OverlapBeforeTick,
    OverlapAfterTick,
    BeforeReport,
}

#[derive(Clone, Copy, Debug)]
enum ScriptCall {
    Spawn,
    Refill,
    RefillAndSpawn,
    RefillWithOwner,
    KeepRespawning,
}

impl ScriptCall {
    fn run(self, trip: &mut RoundTrip, child: ObjectId) {
        use p2_unreal::{Value, classes::ParticleEmitter as P};
        if matches!(self, Self::KeepRespawning) {
            assert!(trip.vm.store.set(child, P::RespawnDeadParticles, Value::Bool(true)));
        }
        if matches!(self, Self::Refill | Self::RefillAndSpawn | Self::RefillWithOwner) {
            assert!(trip.vm.store.set(child, P::AutomaticInitialSpawning, Value::Bool(true)));
            trip.resize(child, 2);
        }
        if matches!(self, Self::RefillWithOwner) {
            assert!(trip.vm.store.set(child, P::Owner, Value::Object(Some(trip.actor))));
        }
        if matches!(self, Self::Spawn | Self::RefillAndSpawn | Self::RefillWithOwner) {
            trip.spawn(child, 1);
        }
    }
}

fn script_before_a_late_end(folder: &str, time: ScriptTime, script: impl Fn(&mut RoundTrip, ObjectId)) -> (RoundTrip, ObjectId, ([bool; 2], usize)) {
    let (mut trip, [ending, _]) = RoundTrip::new(folder);
    if matches!(time, ScriptTime::OverlapBeforeTick) {
        script(&mut trip, ending);
    }
    trip.overlapped_vm_tick();
    if matches!(time, ScriptTime::OverlapAfterTick) {
        script(&mut trip, ending);
    }
    trip.host_tick();
    if matches!(time, ScriptTime::BeforeReport) {
        script(&mut trip, ending);
    }
    let before_the_report = trip.picture(ending);
    trip.overlapped_vm_tick();
    (trip, ending, before_the_report)
}

#[test]
fn a_revived_child_outlives_the_late_end_and_can_still_end_again() {
    for time in [ScriptTime::OverlapBeforeTick, ScriptTime::OverlapAfterTick, ScriptTime::BeforeReport] {
        for call in [ScriptCall::Spawn, ScriptCall::Refill, ScriptCall::RefillAndSpawn, ScriptCall::RefillWithOwner] {
            let case = format!("revived-{time:?}-{call:?}");
            let (mut trip, child, early) = script_before_a_late_end(&case, time, |trip, child| {
                trip.enable(child);
                call.run(trip, child);
            });
            let spawned = usize::from(matches!(call, ScriptCall::Spawn | ScriptCall::RefillWithOwner));
            let host_heard = !matches!(time, ScriptTime::BeforeReport);
            assert_eq!(early, if host_heard { ([false, false], spawned) } else { ([false, true], 0) }, "{case}: before the late end");
            assert!(!trip.disabled(child)[0], "{case}: the late end undid the script's enable");
            for _ in 0..2 {
                trip.host_tick();
                assert_eq!(trip.picture(child), ([false, false], spawned), "{case}");
                trip.overlapped_vm_tick();
            }
            let ended_again = (0..100).any(|_| {
                trip.host_tick();
                trip.overlapped_vm_tick();
                trip.disabled(child) == [true, true]
            });
            assert!(ended_again, "{case}: the child's next end never reached the game");
        }
    }
}

#[test]
fn only_a_write_to_disabled_revives_a_child_before_its_late_end() {
    for time in [ScriptTime::OverlapBeforeTick, ScriptTime::OverlapAfterTick, ScriptTime::BeforeReport] {
        for call in [ScriptCall::Spawn, ScriptCall::RefillWithOwner, ScriptCall::RefillAndSpawn, ScriptCall::Refill, ScriptCall::KeepRespawning] {
            let case = format!("not-enabled-{time:?}-{call:?}");
            let (mut trip, child, early) = script_before_a_late_end(&case, time, |trip, child| call.run(trip, child));
            assert_eq!(early, ([false, true], 0), "{case}: before the late end");
            trip.host_tick();
            assert_eq!(trip.picture(child), ([true, true], 0), "{case}");
        }
    }
}

#[test]
fn a_child_enabled_without_new_particles_never_draws_and_ends_again() {
    for time in [ScriptTime::OverlapBeforeTick, ScriptTime::OverlapAfterTick, ScriptTime::BeforeReport] {
        let case = format!("enabled-but-dead-{time:?}");
        let (mut trip, child, early) = script_before_a_late_end(&case, time, |trip, child| {
            trip.enable(child);
            ScriptCall::KeepRespawning.run(trip, child);
        });
        assert_eq!(early, ([false, true], 0), "{case}: before the late end");
        assert!(!trip.disabled(child)[0], "{case}: the late end undid the script's enable");
        for _ in 0..2 {
            trip.host_tick();
            assert_eq!((trip.disabled(child)[1], trip.drawn(child)), (true, 0), "{case}");
            trip.overlapped_vm_tick();
        }
        assert_eq!(trip.disabled(child), [true, true], "{case}: the second end never reached the game");
    }
}

#[test]
fn an_enable_the_host_saw_before_the_end_does_not_block_it() {
    let (mut trip, child, _) = script_before_a_late_end("enabled-before-the-end", ScriptTime::OverlapAfterTick, |_, _| {});
    trip.host_tick();
    assert_eq!(trip.disabled(child), [true, true]);
    trip.enable(child);
    trip.overlapped_vm_tick();
    trip.host_tick();
    assert_eq!(trip.disabled(child), [false, true], "the host enabled the dead child and ended it again");
    trip.overlapped_vm_tick();
    trip.host_tick();
    assert_eq!(trip.disabled(child), [false, true], "the new end is still on its way");
    trip.overlapped_vm_tick();
    assert_eq!(trip.disabled(child), [true, true]);
}

#[test]
fn a_child_revived_after_a_failed_load_dropped_the_games_answer_draws() {
    let (mut trip, child, _) = script_before_a_late_end("revived-after-a-failed-load", ScriptTime::OverlapAfterTick, |_, _| {});
    assert_eq!(trip.disabled(child), [true, true]);
    trip.restore_after_failed_load();
    trip.enable(child);
    trip.spawn(child, 1);
    trip.host_tick();
    trip.vm_tick();
    trip.host_tick();
    assert_eq!((trip.disabled(child), trip.drawn(child)), ([false, false], 1));
}

#[test]
fn direct_spawns_use_the_slots_of_the_last_resize_after_a_script_edits_the_limit() {
    for (case, slots, limit, three, one_more) in [("slots-lowered", 4, 2, ([3, 3], 3), ([4, 0], 4)), ("slots-raised", 2, 4, ([2, 0], 2), ([2, 1], 2))] {
        let (mut trip, child) = RoundTrip::resting(case, "SuperSpriteEmitter", 1);
        trip.resize(child, slots);
        trip.set_limit(child, limit);
        trip.tick_with(Vec::new());
        trip.spawn(child, 3);
        trip.host_tick();
        assert_eq!((trip.slots(child), trip.drawn(child)), ([three.0; 2], three.1), "{case}");
        assert_eq!(trip.limits(child), [limit; 2], "{case}");
        trip.spawn(child, 1);
        trip.host_tick();
        assert_eq!((trip.slots(child), trip.drawn(child)), ([one_more.0; 2], one_more.1), "{case}: one more");
        for _ in 0..3 {
            trip.vm_tick();
            trip.host_tick();
        }
        assert_eq!((trip.slots(child), trip.drawn(child)), ([one_more.0; 2], one_more.1), "{case}: after the reports");
        assert_eq!(trip.limits(child), [limit; 2], "{case}: after the reports");
    }
}

#[test]
fn a_child_resized_to_no_slots_stays_empty_when_a_script_raises_the_limit() {
    use p2_unreal::{Value, classes::ParticleEmitter as P};
    let (mut trip, child) = RoundTrip::resting("slots-none", "SuperSpriteEmitter", 2);
    trip.resize(child, 0);
    trip.set_limit(child, 4);
    assert!(trip.vm.store.set(child, P::AutomaticInitialSpawning, Value::Bool(true)));
    trip.tick_with(Vec::new());
    trip.spawn(child, 3);
    for step in 0..20 {
        trip.host_tick();
        assert_eq!((trip.slots(child), trip.drawn(child)), ([[0; 2]; 2], 0), "step {step}");
    }
    assert_eq!(trip.limits(child), [4; 2]);
}

#[test]
fn a_child_started_before_the_host_first_reads_it_keeps_its_slots() {
    for (change, slots, limit, used, drawn) in [("lowered", 4, 2, [3, 3], 3), ("raised", 2, 4, [2, 0], 2)] {
        for added_later in [false, true] {
            let case = format!("first-read-{change}-{added_later}");
            let mut trip = RoundTrip::game(&case);
            let first = trip.child("SpriteEmitter", 1);
            let child = trip.child("SuperSpriteEmitter", slots);
            if added_later {
                trip.order([first]);
                trip.first_host_read();
                trip.host_tick();
            }
            trip.order([first, child]);
            trip.tick_with(Vec::new());
            trip.set_limit(child, limit);
            assert_eq!(trip.vm.store.read_or(child, p2_unreal::classes::ParticleEmitter::MaxActiveParticles, -1), slots, "{case}");
            if !added_later {
                trip.first_host_read();
            }
            trip.spawn(child, 3);
            trip.host_tick();
            assert_eq!((trip.slots(child), trip.drawn(child)), ([used; 2], drawn), "{case}");
            assert_eq!(trip.limits(child), [limit; 2], "{case}");
        }
    }
}

#[test]
fn forced_spawns_wrap_at_the_limit_of_their_call_and_leave_the_spare_slots_to_direct_ones() {
    use p2_unreal::Value;
    for (case, host_saw_the_reset, limit_at_the_read) in [("forced-restored", false, 4), ("forced-after-the-reset", true, 2), ("forced-lowered", false, 2)] {
        let (mut trip, child) = RoundTrip::resting(case, "StripEmitter", 4);
        trip.vm.call_native("ForceInit", Some(child), &mut []).unwrap();
        trip.tick_with(Vec::new());
        if host_saw_the_reset {
            trip.host_tick();
        }
        trip.set_limit(child, 2);
        for _ in 0..3 {
            trip.vm.call_native("ForceSpawn", Some(child), &mut [Value::Int(0), Value::Float(0.0)]).unwrap();
        }
        trip.set_limit(child, limit_at_the_read);
        trip.host_tick();
        let live = |trip: &RoundTrip| trip.pool.actors[0].simulation.emitters()[trip.slot(child)].live_particles();
        assert_eq!((trip.slots(child), live(&trip)), ([[2, 1]; 2], 2), "{case}");
        assert_eq!(trip.limits(child), [limit_at_the_read; 2], "{case}");
        trip.spawn(child, 2);
        trip.host_tick();
        assert_eq!((trip.slots(child), live(&trip)), ([[3, 3]; 2], 3), "{case}: direct spawns");
    }
}

#[test]
fn a_new_strip_limit_takes_effect_after_writing_the_current_slot() {
    use p2_unreal::Value;
    let (mut trip, child) = RoundTrip::resting("forced-next-slot", "StripEmitter", 5);
    trip.spawn(child, 3);
    trip.set_limit(child, 2);
    trip.vm.call_native("ForceSpawn", Some(child), &mut [Value::Int(0), Value::Float(0.0)]).unwrap();
    trip.set_limit(child, 5);
    trip.host_tick();
    assert_eq!(trip.slots(child), [[4, 0]; 2]);
    assert_eq!(trip.pool.actors[0].simulation.emitters()[trip.slot(child)].live_particles(), 4);
}

#[test]
fn reset_commands_keep_their_own_slots_until_the_next_reset() {
    for class in ["SuperSpriteEmitter", "StripEmitter"] {
        for raised in [None, Some(4)] {
            let case = format!("queued-resets-{class}-{raised:?}");
            let (mut trip, child) = RoundTrip::resting(&case, class, 1);
            trip.resize(child, 3);
            trip.tick_with(Vec::new());
            trip.spawn(child, 3);
            trip.resize(child, 0);
            if let Some(limit) = raised {
                trip.set_limit(child, limit);
            }
            trip.tick_with(Vec::new());
            trip.spawn(child, 1);
            trip.host_tick();
            let host = &trip.pool.actors[0].simulation.emitters()[trip.slot(child)];
            assert_eq!(host.last_serial(), 3, "{case} lost the first batch");
            assert_eq!(trip.slots(child), [[0; 2]; 2]);
            assert_eq!(host.live_particles(), 0);
            assert_eq!(trip.limits(child), [raised.unwrap_or(0); 2]);
            trip.resize(child, 2);
            trip.tick_with(Vec::new());
            trip.spawn(child, 1);
            trip.host_tick();
            let host = &trip.pool.actors[0].simulation.emitters()[trip.slot(child)];
            assert_eq!((host.last_serial(), host.live_particles()), (4, 1), "{case}");
            assert_eq!(trip.slots(child), [[1; 2]; 2]);
        }
    }
}

#[test]
fn a_queued_spawn_uses_the_settings_at_the_call() {
    use p2_unreal::Value;
    let lifetime = |seconds| Value::Struct(vec![Value::Float(seconds); 2]);
    let gates = [
        ("SuperSpriteEmitter", "SpawnParticle", "MaxParticles", Value::Int(2), Value::Int(0)),
        ("SuperSpriteEmitter", "SpawnParticle", "KillPending", Value::Int(0), Value::Int(1)),
        ("SuperSpriteEmitter", "SpawnParticleLength", "KillPending", Value::Int(0), Value::Int(1)),
        ("StripEmitter", "SpawnParticle", "MaxParticles", Value::Int(2), Value::Int(0)),
        ("StripEmitter", "SpawnParticle", "AllowParticleSpawn", Value::Bool(true), Value::Bool(false)),
        ("StripEmitter", "ForceSpawn", "MaxParticles", Value::Int(2), Value::Int(0)),
        ("StripEmitter", "ForceSpawn", "AllowParticleSpawn", Value::Bool(true), Value::Bool(false)),
        ("SuperSpriteEmitter", "SpawnParticle", "LifetimeRange", lifetime(4.0), lifetime(0.0)),
    ];
    for (class, native, gate, open, closed) in gates {
        for (accepted, at_call, later) in [(false, &closed, &open), (true, &open, &closed)] {
            let case = format!("gate-{class}-{native}-{gate}-{accepted}");
            let (mut trip, child) = RoundTrip::resting(&case, class, 4);
            trip.set_limit(child, 2);
            assert!(trip.vm.store.set(child, gate, at_call.clone()), "{case}");
            let mut args = match native {
                "SpawnParticle" => vec![Value::Int(1)],
                "ForceSpawn" => vec![Value::Int(0), Value::Float(0.0)],
                "SpawnParticleLength" => vec![Value::Vector(Vector::ZERO), Value::Vector(Vector::new(3.0, 0.0, 0.0)), Value::Float(2.0)],
                _ => unreachable!(),
            };
            for _ in 0..3 {
                trip.vm.call_native(native, Some(child), &mut args).unwrap();
            }
            assert!(trip.vm.store.set(child, gate, later.clone()), "{case}");
            trip.host_tick();
            let [active, cursor] = match (native, gate, accepted) {
                ("ForceSpawn", "MaxParticles", false) => [0, 0],
                ("ForceSpawn", ..) => [2, 1],
                _ => [3, 3],
            };
            let (serial, live) = if accepted { (3, active) } else { (0, 0) };
            let host = &trip.pool.actors[0].simulation.emitters()[trip.slot(child)];
            assert_eq!((host.last_serial(), host.live_particles()), (serial, live), "{case}");
            assert_eq!(trip.slots(child), [[active, cursor]; 2], "{case}");
        }
    }
}
