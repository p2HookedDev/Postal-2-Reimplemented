use super::*;
use super::engine::{trace_package, trace_target};
use crate::FunctionProfiling::{Off, On};
use crate::classes::Actor;
use PropertyType as Ty;

const CURRENT: &str = "Current";
const SEEN: &str = "Seen";
const WALK: &str = "Walk";
const SIGHT: &str = "Sight";
const VISIBLE: u16 = 312;
const COLLIDING: u16 = 321;
const OPTIONAL: u32 = CPF_PARM | CPF_OPTIONAL_PARM;

fn append_seen(s: Script, seen: i32, current: i32) -> Script {
    s.token(Token::Let).token(Token::DynArrayElement)
        .token(Token::DynArrayLength).token(Token::InstanceVariable).object(seen)
        .token(Token::InstanceVariable).object(seen).token(Token::InstanceVariable).object(current)
}

fn radius_walks() -> PackageBuilder {
    let (mut p, actor, class, vec) = trace_package();
    let hidden = p.property(actor, "bHidden", Ty::Bool, 0);
    let current = p.property(class, CURRENT, Ty::Object, 0);
    let seen = p.array_property(class, SEEN, Ty::Object, 0);
    for (name, index, entry) in [("CollidingActors", COLLIDING, WALK), ("VisibleCollidingActors", VISIBLE, SIGHT)] {
        let native = p.native_function(actor, name, index);
        p.property(native, "BaseClass", Ty::Object, CPF_PARM);
        p.property(native, "Actor", Ty::Object, CPF_PARM | CPF_OUT_PARM);
        p.property(native, "Radius", Ty::Float, CPF_PARM);
        p.property(native, "Loc", vec, OPTIONAL);
        let f = p.function(class, entry, 0);
        let radius = p.property(f, "Reach", Ty::Float, CPF_PARM);
        let hide = p.property(f, "Hide", Ty::Object, CPF_PARM);
        let mut code = Script::new().token(Token::Iterator).byte(0x60 + (index >> 8) as u8).byte(index as u8)
            .token(Token::ObjectConst).object(class).token(Token::InstanceVariable).object(current)
            .token(Token::LocalVariable).object(radius).token(Token::Nothing);
        if index == VISIBLE {
            p.property(native, "bIgnoreHidden", Ty::Bool, OPTIONAL);
            let ignore = p.property(f, "Ignore", Ty::Bool, CPF_PARM);
            code = code.token(Token::LocalVariable).object(ignore);
        }
        let body = |s: Script| append_seen(s, seen, current)
            .token(Token::LetBool).token(Token::Context).token(Token::LocalVariable).object(hide)
            .word(5).byte(4).token(Token::InstanceVariable).object(hidden).token(Token::True)
            .token(Token::IteratorNext);
        let head = code.token(Token::EndFunctionParms);
        let pop = head.offset() + 2 + body(Script::new()).offset();
        p.script(f, body(head.word(pop as u16)).token(Token::IteratorPop).token(Token::Return).token(Token::Nothing));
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
                let sequence = order.iter().map(|&id| Object(Some(id))).collect();
                assert_eq!(vm.store.get(this, SEEN), Some(Value::Array(sequence)), "{entry} {ignore:?}");
                assert_eq!(vm.store.get(this, CURRENT), Some(Object(None)));
                assert_eq!(vm.store.get(near, Actor::bHidden), Some(Bool(!order.is_empty())));
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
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

fn spawn_on_first_hit() -> PackageBuilder {
    use p2_test_package::DefaultValue;
    let (mut p, actor, class, _) = trace_package();
    p.array_property(actor, "Touching", Ty::Object, 0);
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
    p.property(spawn, "ReturnValue", Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    let native = p.native_function(actor, "CollidingActors", COLLIDING);
    p.property(native, "BaseClass", Ty::Object, CPF_PARM);
    p.property(native, "Actor", Ty::Object, CPF_PARM | CPF_OUT_PARM);
    p.property(native, "Radius", Ty::Float, CPF_PARM);
    let [child, peer, prior, current] = [CHILD, PEER, PRIOR, CURRENT].map(|name| p.property(class, name, Ty::Object, 0));
    let once = p.property(class, ONCE, Ty::Bool, 0);
    let seen = p.array_property(class, SEEN, Ty::Object, 0);
    let event = "Touch";
    p.probe(class, crate::states::probe_bit(event).unwrap());
    let touch = p.function(class, event, p2_script::flags::FUNC_EVENT);
    let other = p.property(touch, "Other", Ty::Object, CPF_PARM);
    let record = Script::new().token(Token::Let).token(Token::InstanceVariable).object(prior)
        .token(Token::Context).token(Token::LocalVariable).object(other).word(5).byte(4)
        .token(Token::InstanceVariable).object(peer)
        .token(Token::Let).token(Token::InstanceVariable).object(peer).token(Token::LocalVariable).object(other);
    let walk = p.function(class, WALK, 0);
    for (f, code) in [(walk, Script::new()), (touch, record)] {
        let head = code.token(Token::Iterator).byte(0x61).byte(65)
            .token(Token::ObjectConst).object(class).token(Token::InstanceVariable).object(current)
            .token(Token::FloatConst).int(400.0_f32.to_bits() as i32).token(Token::EndFunctionParms);
        let spawn_once = |code: Script| code.token(Token::LetBool).token(Token::InstanceVariable).object(once).token(Token::False)
            .token(Token::Let).token(Token::InstanceVariable).object(child).byte(0x61).byte(22)
            .token(Token::ObjectConst).object(class).token(Token::EndFunctionParms);
        let body = |code: Script| {
            let code = append_seen(code, seen, current);
            if f == touch {
                return code;
            }
            let next = code.offset() + 8 + spawn_once(Script::new()).offset();
            spawn_once(code.token(Token::JumpIfNot).word(next as u16).token(Token::InstanceVariable).object(once))
        };
        let pop = head.offset() + 3 + body(Script::new()).offset();
        let code = body(head.word(pop as u16)).token(Token::IteratorNext);
        assert_eq!(code.offset(), pop);
        p.script(f, code.token(Token::IteratorPop).token(Token::Return).token(Token::Nothing));
    }
    p
}

#[test]
fn spawned_actor_joins_nested_touch_walks_but_not_the_outer_snapshot() {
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
        let sequence = |ids: &[ObjectId]| Some(Value::Array(ids.iter().map(|&id| Object(Some(id))).collect()));
        assert_eq!(vm.store.get(this, SEEN), sequence(&[far, near]));
        assert!(vm.store.read_or(child, Actor::bCollideActors, false));
        assert!(vm.may_overlap(child, near));
        assert!(vm.shapes_overlap(child, near));
        assert_eq!(vm.store.get(child, Actor::Touching), sequence(&[near]));
        assert_eq!(vm.store.get(near, Actor::Touching), sequence(&[child]));
        for (actor, other, prior) in [(child, near, None), (near, child, Some(near))] {
            assert_eq!(vm.store.get(actor, PEER), Some(Object(Some(other))));
            assert_eq!(vm.store.get(actor, PRIOR), Some(Object(prior)));
            assert_eq!(vm.store.get(actor, SEEN), sequence(&[far, near, child]));
            assert_eq!(vm.store.get(actor, CURRENT), Some(Object(None)));
        }
        assert!(vm.diagnostics.missing_natives.is_empty());
    }
}
