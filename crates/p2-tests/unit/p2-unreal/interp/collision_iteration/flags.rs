use super::*;
use p2_test_package::DefaultValue;

const SET: &str = "SetCollision";
const ONLY: &str = "OnlyAffectPawns";
const FILTER: &str = "ChangeFilter";
const COLLIDE: &str = "ChangeCollision";
const PAWN: &str = "Pawn";
const PLAYERS: &str = "bBlockPlayers";
const ON_ENTRY: &str = "PeerOnEntry";
const ON_EXIT: &str = "PeerOnExit";
const OLD_FILTER: &str = "OldFilter";
const NEW_FILTER: &str = "NewFilter";
const DIRTY: &str = "DirtyOnEntry";
const TOUCH: &str = "Touch";
const UNTOUCH: &str = "UnTouch";

fn collision_switches() -> PackageBuilder {
    let (mut p, actor, class, _) = trace_package();
    let pawn = p.class(PAWN, Some(class));
    let touching = p.array_property(actor, "Touching", Ty::Object, 0);
    p.property(actor, "Owner", Ty::Object, 0);
    p.property(actor, "bBlockActors", Ty::Bool, 0);
    p.property(actor, "bStatic", Ty::Bool, 0);
    p.property(actor, "bWorldGeometry", Ty::Bool, 0);
    let players = p.property(actor, PLAYERS, Ty::Bool, 0);
    let only = p.property(actor, "bOnlyAffectPawns", Ty::Bool, 0);
    let dirty = p.property(actor, "bNetDirty", Ty::Bool, 0);
    p.property(actor, "bBlockNonZeroExtentTraces", Ty::Bool, 0);
    declare_radius(&mut p, actor, COLLIDERS, COLLIDING);
    let current = p.property(class, CURRENT, Ty::Object, 0);
    let seen = p.array_property(class, SEEN, Ty::Object, 0);
    for (event, count_name, filter) in [(TOUCH, ON_ENTRY, NEW_FILTER), (UNTOUCH, ON_EXIT, OLD_FILTER)] {
        if let Some(bit) = crate::states::probe_bit(event) {
            p.probe(class, bit);
            p.probe(pawn, bit);
        }
        let f = p.function(class, event, p2_script::flags::FUNC_EVENT);
        let other = p.property(f, "Other", Ty::Object, CPF_PARM);
        let count = p.int_property(class, count_name, 0);
        p.default_value(class, count_name, DefaultValue::Int(-1));
        let observed = p.property(class, filter, Ty::Bool, 0);
        let code = Script::new().token(Token::Let).token(Token::InstanceVariable).object(count)
            .token(Token::Context).token(Token::LocalVariable).object(other).word(6).byte(4)
            .token(Token::DynArrayLength).token(Token::InstanceVariable).object(touching)
            .token(Token::LetBool).token(Token::InstanceVariable).object(observed).token(Token::InstanceVariable).object(only);
        if event == TOUCH {
            let flag = p.property(class, DIRTY, Ty::Bool, 0);
            p.script(f, code.token(Token::LetBool).token(Token::InstanceVariable).object(flag)
                .token(Token::InstanceVariable).object(dirty).return_void());
        } else {
            let head = code.token(Token::LetBool).token(Token::InstanceVariable).object(players).token(Token::True)
                .token(Token::Iterator).native(COLLIDING).token(Token::ObjectConst).object(class)
                .token(Token::InstanceVariable).object(current).token(Token::FloatConst).int(400.0_f32.to_bits() as i32)
                .token(Token::EndFunctionParms);
            let pop = head.offset() + 3 + append_seen(Script::new(), seen, current).offset();
            p.script(f, append_seen(head.word(pop as u16), seen, current).token(Token::IteratorNext).token(Token::IteratorPop).return_void());
        }
    }
    for (name, index, entry) in [(ONLY, 0, FILTER), (SET, 262, COLLIDE)] {
        let native = p.native_function(actor, name, index);
        let f = p.function(class, entry, 0);
        let arg = p.property(f, "Enabled", Ty::Bool, CPF_PARM);
        let start = if index == 0 {
            p.property(native, "B", Ty::Bool, CPF_PARM);
            Script::new().token(Token::FinalFunction).object(native)
        } else {
            for field in ["NewColActors", "NewBlockActors", "NewBlockPlayers"] {
                p.property(native, field, Ty::Bool, OPTIONAL);
            }
            Script::new().native(index)
        };
        p.script(f, start.token(Token::LocalVariable).object(arg).token(Token::EndFunctionParms).return_void());
    }
    p
}

fn switch_fixture(tag: &str) -> (Vm<Arc<Loader>>, ObjectId, ObjectId, ObjectId) {
    let (mut vm, class, receiver) = fixture(collision_switches(), tag);
    let pawn = vm.find_class("Fixture", PAWN).unwrap();
    let pawn = trace_target(&mut vm, pawn);
    let prop = trace_target(&mut vm, class);
    for actor in [receiver, pawn, prop] {
        assert!(vm.store.set(actor, Actor::bBlockNonZeroExtentTraces, Bool(true)));
        assert!(vm.store.set(actor, Actor::Location, vector(0.0, 0.0, 0.0)));
    }
    (vm, receiver, pawn, prop)
}

fn switch_flag(vm: &mut Vm<Arc<Loader>>, receiver: ObjectId, function: &str, value: Value) {
    let class = vm.store.object(receiver).class.unwrap();
    let f = vm.find_function(class, function).unwrap().unwrap();
    assert_eq!(vm.call(&f, Some(receiver), class, [value]).unwrap(), None);
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn cycling_static_collision_only_revisits_the_actors_whose_flags_changed() {
    const COUNT: usize = 39;
    const SPACING: f32 = 800.0;
    const OTHERS: usize = 1024;
    let (mut vm, class, _) = fixture(collision_switches(), "static-collision-cycle");
    let walls = (0..COUNT).map(|i| {
        let wall = trace_target(&mut vm, class);
        assert!(vm.store.set(wall, Actor::bStatic, Bool(true)));
        assert!(vm.store.set(wall, Actor::bWorldGeometry, Bool(true)));
        assert!(vm.store.set(wall, Actor::bCollideActors, Bool(false)));
        assert!(vm.store.set(wall, Actor::bBlockZeroExtentTraces, Bool(false)));
        assert!(vm.store.set(wall, Actor::Location, vector(SPACING * i as f32, 0.0, 0.0)));
        wall
    }).collect::<Vec<_>>();
    for _ in 0..OTHERS {
        let bystander = trace_target(&mut vm, class);
        assert!(vm.store.set(bystander, Actor::Location, vector(0.0, 4000.0, 0.0)));
    }
    vm.cache_world_shapes(p2_collision::StaticWorld::new(None, Vec::new(), None));
    vm.collision_hash();
    vm.diagnostics.count_work = true;
    for enabled in [true, false] {
        for &wall in &walls {
            switch_flag(&mut vm, wall, COLLIDE, Bool(enabled));
            assert!(vm.store.set(wall, Actor::bBlockZeroExtentTraces, Bool(enabled)));
        }
        let nearby = vm.colliders_near([0.0, 0.0], [SPACING * (COUNT - 1) as f32, 0.0], 10.0);
        let expected = if enabled { walls.as_slice() } else { &[] };
        assert_eq!(nearby.iter().map(|entry| entry.actor).collect::<Vec<_>>(), expected);
        assert!(nearby.iter().all(|entry| entry.blocks));
        vm.give_entries(nearby);
        assert_eq!(vm.collision_hash_census(), (OTHERS + expected.len(), 0, 0));
    }
    let counts = vm.take_work_counts();
    let reads = counts.iter().find(|(name, _)| *name == "hash actor").unwrap().1;
    assert_eq!(reads, 2 * walls.len() as u64);
}

#[test]
fn an_unchanged_static_collision_setting_still_relinks_in_script_order() {
    let (mut vm, wall, pawn, prop) = switch_fixture("static-relink");
    assert!(vm.store.set(wall, Actor::bStatic, Bool(true)));
    assert!(vm.store.set(wall, Actor::bCollideActors, Bool(true)));
    let order = |vm: &mut Vm<Arc<Loader>>| vm.radius_actors(Vector::ZERO, 400.0, |_, id| Some(id));
    assert_eq!(order(&mut vm), [wall, pawn, prop]);
    switch_flag(&mut vm, wall, COLLIDE, Bool(true));
    assert!(vm.hash.built);
    assert_eq!(order(&mut vm), [pawn, prop, wall]);
    vm.hash.built = false;
    assert_eq!(order(&mut vm), [pawn, prop, wall]);
    assert!(vm.store.object_list(wall, Actor::Touching).is_empty());
}

#[test]
fn pawn_filter_restarts_contacts_and_preserves_blocking_flags() {
    for mode in [Off, On] {
        let (mut vm, receiver, pawn, prop) = switch_fixture("pawn-filter");
        vm.profile_functions(mode);
        switch_flag(&mut vm, receiver, FILTER, Bool(true));
        assert_eq!(vm.store.get(receiver, Actor::bOnlyAffectPawns), Some(Bool(false)));
        assert_eq!(vm.store.get(receiver, Actor::bNetDirty), Some(Bool(false)));
        switch_flag(&mut vm, receiver, COLLIDE, Bool(true));
        assert_eq!(vm.store.object_list(receiver, Actor::Touching).len(), 2);
        vm.store.set(receiver, Actor::bNetDirty, Bool(false));
        switch_flag(&mut vm, receiver, FILTER, Bool(true));
        assert_eq!(vm.store.get(receiver, Actor::Touching), Some(sequence(&[pawn])));
        assert_eq!(vm.store.get(pawn, Actor::Touching), Some(sequence(&[receiver])));
        assert_eq!(vm.store.get(prop, Actor::Touching), Some(sequence(&[])));
        assert_eq!(vm.store.get(receiver, OLD_FILTER), Some(Bool(false)));
        assert_eq!(vm.store.get(receiver, NEW_FILTER), Some(Bool(true)));
        assert_eq!(vm.store.get(receiver, DIRTY), Some(Bool(true)));
        assert_eq!(vm.store.get(receiver, Actor::bBlockPlayers), Some(Bool(false)));
        vm.store.set(receiver, SEEN, sequence(&[]));
        vm.store.set(receiver, Actor::bNetDirty, Bool(false));
        switch_flag(&mut vm, receiver, FILTER, Bool(true));
        assert_eq!(vm.store.get(receiver, SEEN), Some(sequence(&[])));
        assert_eq!(vm.store.get(receiver, Actor::bNetDirty), Some(Bool(false)));
        switch_flag(&mut vm, receiver, FILTER, Bool(false));
        assert_eq!(vm.store.get(receiver, OLD_FILTER), Some(Bool(true)));
        assert_eq!(vm.store.get(receiver, NEW_FILTER), Some(Bool(false)));
        assert_eq!(vm.store.get(prop, Actor::Touching), Some(sequence(&[receiver])));
    }
}

#[test]
fn collision_unlinks_before_untouch_and_notifies_the_peer_first() {
    for fixed in [false, true] {
        let (mut vm, receiver, pawn, prop) = switch_fixture("collision-unlink");
        assert!(vm.store.set(receiver, Actor::bStatic, Bool(fixed)));
        vm.store.set(prop, Actor::bCollideActors, Bool(false));
        switch_flag(&mut vm, receiver, COLLIDE, Bool(true));
        assert_eq!(vm.store.get(receiver, ON_ENTRY), Some(Int(0)));
        assert_eq!(vm.store.get(pawn, ON_ENTRY), Some(Int(1)));
        switch_flag(&mut vm, receiver, COLLIDE, Bool(false));
        assert_eq!(vm.store.get(pawn, ON_EXIT), Some(Int(1)));
        assert_eq!(vm.store.get(receiver, ON_EXIT), Some(Int(0)));
        for actor in [pawn, receiver] {
            assert_eq!(vm.store.get(actor, SEEN), Some(sequence(&[pawn])));
            assert!(vm.store.object_list(actor, Actor::Touching).is_empty());
        }
        assert_eq!(vm.store.get(receiver, Actor::bBlockPlayers), Some(Bool(false)));
    }
}

#[test]
fn blocking_changes_only_affect_the_next_collision_enable() {
    let (mut vm, receiver, pawn, prop) = switch_fixture("collision-blocking");
    vm.store.set(prop, Actor::bBlockActors, Bool(true));
    switch_flag(&mut vm, receiver, COLLIDE, Bool(true));
    vm.store.set(receiver, Actor::bNetDirty, Bool(false));
    let mut args = [Value::Map, Bool(true), Bool(true)];
    assert_eq!(vm.call_native(SET, Some(receiver), &mut args).unwrap(), None);
    assert_eq!(vm.store.get(receiver, Actor::bCollideActors), Some(Bool(true)));
    assert_eq!(vm.store.get(receiver, Actor::bNetDirty), Some(Bool(true)));
    assert_eq!(vm.store.get(receiver, ON_EXIT), Some(Int(-1)));
    assert_eq!(vm.store.get(prop, Actor::Touching), Some(sequence(&[receiver])));
    switch_flag(&mut vm, receiver, COLLIDE, Bool(false));
    switch_flag(&mut vm, receiver, COLLIDE, Bool(true));
    assert_eq!(vm.store.get(receiver, Actor::bBlockActors), Some(Bool(true)));
    assert_eq!(vm.store.get(receiver, Actor::bBlockPlayers), Some(Bool(true)));
    assert_eq!(vm.store.get(receiver, Actor::Touching), Some(sequence(&[pawn])));
}

#[test]
fn enabling_collision_skips_the_owner_and_keeps_other_contacts() {
    let (mut vm, receiver, pawn, prop) = switch_fixture("collision-owner");
    assert!(vm.store.set(receiver, Actor::Owner, Object(Some(pawn))));
    switch_flag(&mut vm, receiver, COLLIDE, Bool(true));
    assert_eq!(vm.store.get(receiver, Actor::Touching), Some(sequence(&[prop])));
    assert!(vm.store.object_list(pawn, Actor::Touching).is_empty());
}
