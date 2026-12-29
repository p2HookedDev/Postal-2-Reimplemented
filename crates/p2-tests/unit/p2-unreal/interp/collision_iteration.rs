use super::*;
use super::engine::{trace_package, trace_target};
use crate::FunctionProfiling::{Off, On};
use crate::classes::Actor;
use PropertyType as Ty;

mod flags;

const MOVABLE: &str = "bMovable";
const SET_LOCATION: &str = "SetLocation";
const RESULT: &str = "ReturnValue";
const COLLIDERS: &str = "CollidingActors";
const CURRENT: &str = "Current";
const SEEN: &str = "Seen";
const WALK: &str = "Walk";
const SIGHT: &str = "Sight";
const RADIUS: &str = "RadiusWalk";
const VISIBLE_LIST: &str = "VisibleList";
const REPOSITION: &str = "Reposition";
const VISIBLE: u16 = 312;
const COLLIDING: u16 = 321;
const OPTIONAL: u32 = CPF_PARM | CPF_OPTIONAL_PARM;

fn append_seen(s: Script, seen: i32, current: i32) -> Script {
    s.token(Token::Let).token(Token::DynArrayElement)
        .token(Token::DynArrayLength).token(Token::InstanceVariable).object(seen)
        .token(Token::InstanceVariable).object(seen).token(Token::InstanceVariable).object(current)
}

fn declare_radius(p: &mut PackageBuilder, actor: i32, name: &str, index: u16) -> i32 {
    let native = p.native_function(actor, name, index);
    p.property(native, "BaseClass", Ty::Object, CPF_PARM);
    p.property(native, "Actor", Ty::Object, CPF_PARM | CPF_OUT_PARM);
    p.property(native, "Radius", Ty::Float, if index == 311 { OPTIONAL } else { CPF_PARM });
    native
}

fn radius_walks() -> PackageBuilder {
    let (mut p, actor, class, vec) = trace_package();
    p.property(actor, "bWorldGeometry", Ty::Bool, 0);
    let hidden = p.property(actor, "bHidden", Ty::Bool, 0);
    let current = p.property(class, CURRENT, Ty::Object, 0);
    let seen = p.array_property(class, SEEN, Ty::Object, 0);
    for (name, index, entry) in [
        (COLLIDERS, COLLIDING, WALK), ("VisibleCollidingActors", VISIBLE, SIGHT),
        ("RadiusActors", 310, RADIUS), ("VisibleActors", 311, VISIBLE_LIST),
    ] {
        let native = declare_radius(&mut p, actor, name, index);
        p.property(native, "Loc", vec, OPTIONAL);
        let f = p.function(class, entry, 0);
        let radius = p.property(f, "Reach", Ty::Float, CPF_PARM);
        let hide = p.property(f, "Hide", Ty::Object, CPF_PARM);
        let start = || Script::new().token(Token::Iterator).native(index)
            .token(Token::ObjectConst).object(class).token(Token::InstanceVariable).object(current);
        let mut code = start().token(Token::LocalVariable).object(radius).token(Token::Nothing);
        if index == VISIBLE {
            p.property(native, "bIgnoreHidden", Ty::Bool, OPTIONAL);
            let ignore = p.property(f, "Ignore", Ty::Bool, CPF_PARM);
            code = code.token(Token::LocalVariable).object(ignore);
        }
        let finish = |head: Script, destination: Option<i32>| {
            let body = |s: Script| {
                let s = append_seen(s, seen, current);
                let s = if let Some(at) = destination {
                    s.native(267).token(Token::LocalVariable).object(at).token(Token::EndFunctionParms)
                } else {
                    s.token(Token::LetBool).token(Token::Context).token(Token::LocalVariable).object(hide)
                        .word(5).byte(4).token(Token::InstanceVariable).object(hidden).token(Token::True)
                };
                s.token(Token::IteratorNext)
            };
            let head = head.token(Token::EndFunctionParms);
            let pop = head.offset() + 2 + body(Script::new()).offset();
            body(head.word(pop as u16)).token(Token::IteratorPop).return_void()
        };
        p.script(f, finish(code, None));
        if entry == VISIBLE_LIST {
            p.property(actor, MOVABLE, Ty::Bool, 0);
            let set = p.native_function(actor, SET_LOCATION, 267);
            p.property(set, "NewLocation", vec, CPF_PARM);
            p.property(set, "bIgnoreEncroachment", Ty::Bool, OPTIONAL);
            p.property(set, RESULT, Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
            let reposition = p.function(class, REPOSITION, 0);
            let dest = p.property(reposition, "Destination", vec, CPF_PARM);
            p.script(reposition, finish(start(), Some(dest)));
        }
    }
    p
}

#[test]
fn collision_walks_yield_later_cells_first_and_check_visibility_on_advance() {
    let (mut vm, class, this) = fixture(radius_walks(), "collision-order");
    let [near, x, neg, z, y, next_x, _edge] = [
        vector(24.0, 0.0, 0.0), vector(256.0, 0.0, 0.0), vector(-256.0, 0.0, 0.0),
        vector(0.0, 0.0, 256.0), vector(0.0, 256.0, 0.0), vector(304.0, 0.0, 0.0),
        vector(512.0, 0.0, 0.0),
    ].map(|at| {
        let actor = trace_target(&mut vm, class);
        assert!(vm.store.set(actor, Actor::Location, at));
        actor
    });
    let all = [x, next_x, y, z, near, neg];
    let visible = [x, next_x, y, z, neg];
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (entry, ignore, expected) in [(WALK, None, &all[..]), (SIGHT, Some(false), &all[..]), (SIGHT, Some(true), &visible[..])] {
            let f = vm.find_function(class, entry).unwrap().unwrap();
            for (reach, order) in [(512.0, expected), (24.0, &[][..])] {
                assert!(vm.store.set(near, Actor::bHidden, Bool(false)));
                assert!(vm.store.set(this, SEEN, Value::Array(Vec::new())));
                assert!(vm.store.set(this, CURRENT, Object(Some(this))));
                let args = [Float(reach), Object(Some(near))].into_iter().chain(ignore.map(Bool));
                vm.call(&f, Some(this), class, args).unwrap();
                assert_eq!(vm.store.get(this, SEEN), Some(sequence(order)), "{entry} {ignore:?}");
                assert_eq!(vm.store.get(this, CURRENT), Some(Object(None)));
                assert_eq!(vm.store.get(near, Actor::bHidden), Some(Bool(!order.is_empty())));
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn level_walks_check_live_visibility_and_only_radius_adds_the_candidate_size() {
    let (mut vm, class, this) = fixture(radius_walks(), "level-radius");
    let [near, edge, beyond] = [10.0, 20.0, 30.0].map(|x| {
        let id = vm.new_object(class, None);
        assert!(vm.store.set(id, Actor::Location, vector(x, 0.0, 0.0)));
        assert!(vm.store.set(id, Actor::CollisionRadius, Float(10.0)));
        id
    });
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (entry, reach, expected) in [
            (RADIUS, 20.0, &[this, near, edge][..]),
            (VISIBLE_LIST, 20.0, &[this][..]),
            (VISIBLE_LIST, 0.0, &[this, edge, beyond][..]),
        ] {
            let f = vm.find_function(class, entry).unwrap().unwrap();
            assert!(vm.store.set(near, Actor::bHidden, Bool(false)));
            assert!(vm.store.set(this, SEEN, Value::Array(Vec::new())));
            vm.call(&f, Some(this), class, [Float(reach), Object(Some(near))]).unwrap();
            assert_eq!(vm.store.get(this, SEEN), Some(sequence(expected)), "{entry} {reach}");
            assert_eq!(vm.store.get(this, CURRENT), Some(Object(None)));
        }
    }
}

#[test]
fn visible_walk_without_a_radius_keeps_the_original_centre() {
    let (mut vm, class, this) = fixture(radius_walks(), "visible-centre");
    let walk = vm.find_function(class, REPOSITION).unwrap().unwrap();
    assert!(vm.store.set(this, Actor::bMovable, Bool(true)));
    let blocker = trace_target(&mut vm, class);
    let end = vector(100.0, 0.0, 0.0);
    let start = vector(80.0, 0.0, 0.0);
    let visible = |vm: &mut Vm<Arc<Loader>>, args: &mut [Value]| vm.call_native("FastTrace", Some(this), args).unwrap();
    assert_eq!(visible(&mut vm, &mut [end.clone()]), Some(Bool(true)));
    assert!(vm.store.set(blocker, Actor::bWorldGeometry, Bool(true)));
    vm.relocate(blocker);
    assert_eq!(visible(&mut vm, &mut [end.clone()]), Some(Bool(false)));
    assert_eq!(visible(&mut vm, &mut [end.clone(), start.clone()]), Some(Bool(true)));
    let candidate = vm.new_object(class, None);
    assert!(vm.store.set(candidate, Actor::Location, end));
    assert!(vm.store.set(blocker, Actor::bHidden, Bool(true)));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(this, Actor::Location, vector(0.0, 0.0, 0.0)));
        assert!(vm.store.set(this, SEEN, Value::Array(Vec::new())));
        vm.call(&walk, Some(this), class, [start.clone()]).unwrap();
        assert_eq!(vm.store.get(this, Actor::Location), Some(start.clone()));
        assert_eq!(vm.store.get(this, SEEN), Some(sequence(&[this])));
    }
}

#[test]
fn first_shared_cell_accounts_for_padding_clipping_and_same_cell_relinks() {
    let (mut vm, class, _) = fixture(radius_walks(), "radius-extents");
    let [a, b, c] = [32.0, 138.5, 139.0].map(|x| {
        let actor = trace_target(&mut vm, class);
        assert!(vm.store.set(actor, Actor::Location, vector(x, 0.0, 0.0)));
        actor
    });
    let query = |vm: &mut Vm<Arc<Loader>>, x, r| vm.radius_actors(Vector::new(x, 0.0, 0.0), r, |_, id| Some(id));
    assert_eq!(query(&mut vm, 0.0, 300.0), [c, a, b]);
    assert!(vm.store.set(a, Actor::Location, vector(33.0, 0.0, 0.0)));
    vm.relocate(a);
    assert_eq!(query(&mut vm, 0.0, 300.0), [c, b, a]);
    assert_eq!(query(&mut vm, 140.0, 10.0), [b, c]);
    assert!(vm.store.set(b, Actor::CollisionRadius, Float(8.0)));
    vm.relocate(b);
    assert_eq!(query(&mut vm, 0.0, 300.0), [c, b, a]);
    vm.hash.built = false;
    assert_eq!(query(&mut vm, 140.0, 10.0), [c, b]);
}

const CHILD: &str = "SpawnedChild";
const PEER: &str = "Peer";
const PRIOR: &str = "PriorPeer";
const ONCE: &str = "DoSpawn";

const VETO: &str = "Veto";
const GAINED: &str = "Gained";

fn spawn_on_first_hit() -> PackageBuilder {
    use p2_test_package::DefaultValue;
    let (mut p, actor, class, _) = trace_package();
    p.array_property(actor, "Touching", Ty::Object, 0);
    p.property(actor, "Owner", Ty::Object, 0);
    p.property(actor, "bBlockActors", Ty::Bool, 0);
    p.property(actor, "bSkipEncroachmentCheck", Ty::Bool, 0);
    p.property(actor, "bStatic", Ty::Bool, 0);
    p.property(actor, MOVABLE, Ty::Bool, 0);
    p.default_value(class, MOVABLE, DefaultValue::Bool(true));
    let extent = "bBlockNonZeroExtentTraces";
    p.property(actor, extent, Ty::Bool, 0);
    for flag in ["bCollideActors", extent] {
        p.default_value(class, flag, DefaultValue::Bool(true));
    }
    for field in ["CollisionRadius", "CollisionHeight"] {
        p.default_value(class, field, DefaultValue::Float(10.0));
    }
    let spawn = p.native_function(actor, "Spawn", 278);
    p.property(spawn, "SpawnClass", Ty::Object, CPF_PARM);
    p.property(spawn, RESULT, Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    declare_radius(&mut p, actor, COLLIDERS, COLLIDING);
    let [child, peer, prior, current] = [CHILD, PEER, PRIOR, CURRENT].map(|name| p.property(class, name, Ty::Object, 0));
    let once = p.property(class, ONCE, Ty::Bool, 0);
    let seen = p.array_property(class, SEEN, Ty::Object, 0);
    let [veto, gained] = [VETO, GAINED].map(|field| p.array_property(class, field, Ty::Object, 0));
    let [(encroach, _), (gain, _), (touch, other)] = ["EncroachingOn", "GainedChild", "Touch"].map(|event| {
        if let Some(bit) = crate::states::probe_bit(event) {
            p.probe(class, bit);
        }
        let f = p.function(class, event, p2_script::flags::FUNC_EVENT);
        (f, p.property(f, "Other", Ty::Object, CPF_PARM))
    });
    p.property(encroach, RESULT, Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    let record = Script::new().token(Token::Let).token(Token::InstanceVariable).object(prior)
        .token(Token::Context).token(Token::LocalVariable).object(other).word(5).byte(4)
        .token(Token::InstanceVariable).object(peer)
        .token(Token::Let).token(Token::InstanceVariable).object(peer).token(Token::LocalVariable).object(other);
    let walk = p.function(class, WALK, 0);
    for (f, code, output) in [(walk, Script::new(), seen), (touch, record, seen), (encroach, Script::new(), veto), (gain, Script::new(), gained)] {
        let head = code.token(Token::Iterator).byte(0x61).byte(65)
            .token(Token::ObjectConst).object(class).token(Token::InstanceVariable).object(current)
            .token(Token::FloatConst).int(400.0_f32.to_bits() as i32).token(Token::EndFunctionParms);
        let spawn = |code: Script| code.token(Token::Let).token(Token::InstanceVariable).object(child).byte(0x61).byte(22)
            .token(Token::ObjectConst).object(class).token(Token::EndFunctionParms);
        let body = |code: Script| {
            let code = append_seen(code, output, current);
            if f != walk {
                return code;
            }
            run_once(code, once, spawn)
        };
        let pop = head.offset() + 3 + body(Script::new()).offset();
        let code = body(head.word(pop as u16)).token(Token::IteratorNext);
        assert_eq!(code.offset(), pop);
        let result = if f == encroach { Token::True } else { Token::Nothing };
        p.script(f, code.token(Token::IteratorPop).token(Token::Return).token(result));
    }
    p
}

#[test]
fn spawn_hides_the_new_actor_during_touch_and_restores_it_after_encroachment() {
    for mode in [Off, On] {
        let (mut vm, class, this) = fixture(spawn_on_first_hit(), "radius-touch");
        vm.profile_functions(mode);
        assert!(vm.store.set(this, Actor::bCollideActors, Bool(false)));
        assert!(vm.store.set(this, ONCE, Bool(true)));
        let [near, far] = [5.0, 256.0].map(|x| {
            let object = trace_target(&mut vm, class);
            assert!(vm.store.set(object, Actor::Location, vector(x, 0.0, 0.0)));
            object
        });
        let f = vm.find_function(class, WALK).unwrap().unwrap();
        vm.call(&f, Some(this), class, []).unwrap();
        let child = vm.store.read_or(this, CHILD, None::<ObjectId>).unwrap();
        assert_eq!(vm.store.get(this, SEEN), Some(sequence(&[far, near])));
        assert!(vm.store.read_or(child, Actor::bCollideActors, false));
        assert!(vm.may_overlap(child, near));
        assert!(vm.shapes_overlap(child, near));
        assert_eq!(vm.store.get(child, Actor::Touching), Some(sequence(&[near])));
        assert_eq!(vm.store.get(near, Actor::Touching), Some(sequence(&[child])));
        for (actor, other, prior) in [(child, near, None), (near, child, Some(near))] {
            assert_eq!(vm.store.get(actor, PEER), Some(Object(Some(other))));
            assert_eq!(vm.store.get(actor, PRIOR), Some(Object(prior)));
            assert_eq!(vm.store.get(actor, SEEN), Some(sequence(&[far, near])));
            assert_eq!(vm.store.get(actor, CURRENT), Some(Object(None)));
        }
        assert_eq!(vm.radius_actors(Vector::ZERO, 400.0, |_, id| Some(id)), [far, near, child]);
        assert!(vm.diagnostics.missing_natives.is_empty());
    }
}

#[test]
fn gained_child_can_find_the_new_actor_in_a_warm_hash() {
    let (mut vm, class, owner) = fixture(spawn_on_first_hit(), "spawn-owner");
    assert!(vm.store.set(owner, Actor::bCollideActors, Bool(false)));
    assert!(vm.radius_actors(Vector::ZERO, 400.0, |_, id| Some(id)).is_empty());
    let target = Object(Some(vm.class_object(class)));
    let Some(Object(Some(child))) = vm.call_native("Spawn", Some(owner), &mut [target, Object(Some(owner))]).unwrap() else { panic!() };
    assert_eq!(vm.store.get(owner, GAINED), Some(sequence(&[child])));
}

fn sequence(ids: &[ObjectId]) -> Value {
    Value::Array(ids.iter().map(|&id| Object(Some(id))).collect())
}

#[test]
fn far_move_hides_the_mover_from_touch_queries_then_relinks_even_after_a_veto() {
    for mode in [Off, On] {
        let (mut vm, class, mover) = fixture(spawn_on_first_hit(), "far-move-touch");
        vm.profile_functions(mode);
        let other = trace_target(&mut vm, class);
        let to = vector(50.0, 0.0, 0.0);
        let move_to = |vm: &mut Vm<Arc<Loader>>, location| vm.call_native(SET_LOCATION, Some(mover), &mut [location]).unwrap();
        assert_eq!(move_to(&mut vm, to.clone()), Some(Bool(true)));
        for actor in [mover, other] {
            assert_eq!(vm.store.get(actor, SEEN), Some(sequence(&[other])));
        }
        let origin = vector(0.0, 0.0, 0.0);
        assert_eq!(move_to(&mut vm, origin.clone()), Some(Bool(true)));
        for actor in [mover, other] {
            assert!(vm.store.set(actor, Actor::bBlockActors, Bool(true)));
        }
        assert_eq!(move_to(&mut vm, to.clone()), Some(Bool(false)));
        assert_eq!(vm.store.get(mover, Actor::Location), Some(origin));
        assert_eq!(vm.store.get(mover, VETO), Some(sequence(&[other])));
        assert_eq!(vm.radius_actors(Vector::ZERO, 400.0, |_, id| Some(id)), [other, mover]);
        assert!(vm.store.set(mover, Actor::bSkipEncroachmentCheck, Bool(true)));
        assert_eq!(move_to(&mut vm, to.clone()), Some(Bool(true)));
        assert_eq!(vm.store.get(mover, Actor::Location), Some(to));
    }
}

#[test]
fn nested_placement_restores_collision_membership_after_rebuild_and_error() {
    let query = |vm: &mut Vm<Arc<Loader>>| vm.radius_actors(Vector::ZERO, 400.0, |_, id| Some(id));
    for (fixed, rebuild) in [(false, true), (true, true), (true, false)] {
        let (mut vm, class, outer) = fixture(spawn_on_first_hit(), "rebuild-unlinked");
        let inner = trace_target(&mut vm, class);
        for actor in [outer, inner] {
            assert!(vm.store.set(actor, Actor::bStatic, Bool(fixed)));
        }
        assert_eq!(query(&mut vm), [outer, inner]);
        let result = vm.while_unlinked(outer, |vm| {
            let result = vm.while_unlinked(inner, |vm| {
                if rebuild {
                    vm.hash.built = false;
                }
                assert!(query(vm).is_empty());
                Err::<(), _>("callback failed")
            });
            vm.relocate(outer);
            assert!(vm.hash.built);
            assert_eq!(query(vm), [inner]);
            result
        });
        assert!(result.is_err());
        assert!(vm.hash.built);
        assert_eq!(query(&mut vm), [inner, outer]);
        vm.relocate(inner);
        assert!(vm.hash.built);
        assert_eq!(query(&mut vm), [outer, inner]);
        vm.hash.built = false;
        assert_eq!(query(&mut vm), [outer, inner]);
    }
}
