use super::*;
use super::engine::trace_package;
use crate::FunctionProfiling::{Off, On};
use crate::classes::{Actor, LevelInfo};
use crate::enums::ENetMode;
use p2_test_package::DefaultValue;
use PropertyType as Ty;

mod autonomous;
mod destruction;

const PACKAGE: &str = "Fixture";
const NO_DELETE: &str = "bNoDelete";
const SPAWN: &str = "Spawn";
const DESTROY: &str = "Destroy";
const COUNT: &str = "Count";
const INITIAL: &str = "Initial";
const INITIAL_TAG: &str = "InitialTag";
const EARLY: &str = "Early";
const LATE: &str = "Late";
const FIXED: &str = "Fixed";
const LEVEL: &str = "LevelInfo";
const NET: &str = "GotNetEvent";
const TELEPORTED: &str = "SawTeleport";
const MOVE: &str = "Move";

fn actors() -> PackageBuilder {
    let (mut p, actor, class, vec) = trace_package();
    let rotation = structure(&mut p, "Rotator", &["Pitch", "Yaw", "Roll"], Ty::Int);
    for field in ["Velocity", "Acceleration", "RelativeLocation"] {
        p.property(actor, field, vec, 0);
    }
    for field in ["Rotation", "RelativeRotation"] {
        p.property(actor, field, rotation, 0);
    }
    for field in ["Owner", "Instigator", "Base"] {
        p.property(actor, field, Ty::Object, 0);
    }
    for field in ["bStatic", NO_DELETE, "bMovable", "bPendingDelete", "bCollideWorld", "bCollideWhenPlacing"] {
        p.property(actor, field, Ty::Bool, 0);
    }
    for field in ["SpawnPropertyText", "SpawnPropertyValue"] {
        p.array_property(actor, field, Ty::Str, 0);
    }
    for field in ["Skins", "Attached"] {
        p.array_property(actor, field, Ty::Object, 0);
    }
    p.property(actor, "Physics", Ty::Byte, 0);
    p.property(actor, "AttachmentBone", Ty::Name, 0);
    let teleport = p.property(actor, "bJustTeleported", Ty::Bool, 0);
    let observed = p.property(class, TELEPORTED, Ty::Bool, 0);
    let tag = p.property(actor, "Tag", Ty::Name, 0);
    let count = p.int_property(class, COUNT, 0);
    let initial = p.int_property(class, INITIAL, 0);
    let initial_tag = p.property(class, INITIAL_TAG, Ty::Name, 0);
    let net = p.property(class, NET, Ty::Bool, 0);
    let level = p.class(LEVEL, Some(actor));
    p.property(level, "NetMode", Ty::Byte, 0);
    let fixed = p.class(FIXED, Some(class));
    p.default_value(fixed, NO_DELETE, DefaultValue::Bool(true));
    let destroy = p.native_function(actor, DESTROY, 279);
    p.property(destroy, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    let early = p.class(EARLY, Some(class));
    let late = p.class(LATE, Some(class));
    let mut event = |owner, name: &str, body: Script| {
        if let Some(bit) = crate::states::probe_bit(name) {
            p.probe(owner, bit);
        }
        let f = p.function(owner, name, p2_script::flags::FUNC_EVENT);
        p.script(f, body.return_void());
    };
    event(class, "BaseChange", Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(observed)
        .token(Token::InstanceVariable).object(teleport));
    event(class, "PreBeginPlay", Script::new().token(Token::Let).token(Token::InstanceVariable).object(initial)
        .token(Token::InstanceVariable).object(count).token(Token::Let).token(Token::InstanceVariable).object(initial_tag)
        .token(Token::InstanceVariable).object(tag));
    event(class, "PostNetBeginPlay", Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(net).token(Token::True));
    for (subclass, callback) in [(early, "PostBeginPlay"), (late, "SetInitialState")] {
        event(subclass, callback, Script::new().native(279).token(Token::EndFunctionParms));
    }
    p
}

#[test]
fn spawn_consumes_advanced_properties_after_the_call_and_applies_the_tag_last() {
    for mode in [Off, On] {
        let (mut vm, class, source) = fixture(actors(), "spawn-fields");
        vm.profile_functions(mode);
        let location = vector(7.0, 3.0, 5.0);
        let rotation = rot(100, 200, 300);
        let owner = Object(Some(source));
        let target = Object(Some(vm.class_object(class)));
        let tag = Name(vm.intern("Custom"));
        let skin = Object(Some(vm.stub("Fixture.Paint", "Material")));
        assert!(vm.store.set(source, Actor::Location, location.clone()));
        assert!(vm.store.set(source, Actor::Rotation, rotation.clone()));
        assert!(vm.store.set(source, Actor::Instigator, owner.clone()));
        let add = "AddSpawnProperty";
        for value in ["7", "42tail"] {
            assert_eq!(vm.call_native(add, Some(source), &mut [Str(COUNT.into()), Str(value.into())]).unwrap(), None);
        }
        let Some(Object(Some(first))) = vm.call_native(SPAWN, Some(source), &mut [target.clone()]).unwrap() else { panic!() };
        assert_eq!(vm.store.get(first, INITIAL), Some(Int(0)));
        assert_eq!(vm.store.get(first, Actor::Location), Some(location));
        assert_eq!(vm.store.get(first, Actor::Rotation), Some(rotation));
        let mut args = [target, owner.clone(), tag.clone(), vector(1.0, 2.0, 3.0), rot(1, 2, 3), skin.clone(), Bool(true)];
        let Some(Object(Some(child))) = vm.call_native(SPAWN, Some(source), &mut args).unwrap() else { panic!() };
        assert_eq!(vm.store.get(child, INITIAL), Some(Int(42)));
        assert_eq!(vm.store.get(child, INITIAL_TAG), Some(Name(vm.store.class(class).name)));
        assert_eq!(vm.store.get(child, Actor::Tag), Some(tag));
        assert_eq!(vm.store.get(child, Actor::Location), Some(args[3].clone()));
        assert_eq!(vm.store.get(child, Actor::Rotation), Some(args[4].clone()));
        assert_eq!(vm.store.get(child, Actor::Owner), Some(owner.clone()));
        assert_eq!(vm.store.get(child, Actor::Instigator), Some(owner));
        assert_eq!(vm.store.get(child, Actor::Skins), Some(Value::Array(vec![skin])));
        let empty = |vm: &Vm<Arc<Loader>>| {
            for field in [Actor::SpawnPropertyText, Actor::SpawnPropertyValue] {
                assert_eq!(vm.store.get(source, field), Some(Value::Array(Vec::new())));
            }
        };
        empty(&vm);
        args[0] = Object(None);
        vm.call_native(add, Some(source), &mut [Str(COUNT.into()), Str("9".into())]).unwrap();
        assert_eq!(vm.call_native(SPAWN, Some(source), &mut args).unwrap(), Some(Object(None)));
        empty(&vm);
    }
}

#[test]
fn spawn_distinguishes_early_and_late_destruction_and_client_events() {
    let (mut vm, class, source) = fixture(actors(), "spawn-events");
    let spawn = |vm: &mut Vm<Arc<Loader>>, name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        let target = Object(Some(vm.class_object(class)));
        vm.call_native(SPAWN, Some(source), &mut [target]).unwrap()
    };
    assert_eq!(spawn(&mut vm, FIXED), Some(Object(None)));
    assert_eq!(spawn(&mut vm, EARLY), Some(Object(None)));
    let Some(Object(Some(late))) = spawn(&mut vm, LATE) else { panic!("late deletion discarded the result") };
    assert!(vm.store.is_deleted(late));
    let level = vm.find_class(PACKAGE, LEVEL).unwrap();
    let level = vm.new_object(level, None);
    vm.set_level(level);
    let target = Object(Some(vm.class_object(class)));
    for mode in [ENetMode::Standalone, ENetMode::Client] {
        assert!(vm.store.set(level, LevelInfo::NetMode, Byte(mode as u8)));
        let Some(Object(Some(child))) = vm.call_native(SPAWN, Some(source), &mut [target.clone()]).unwrap() else { panic!() };
        assert_eq!(vm.store.get(child, NET), Some(Bool(mode != ENetMode::Client)));
        for (world, placing, required) in [(false, false, false), (true, false, true), (false, true, mode != ENetMode::Client)] {
            assert!(vm.store.set(child, Actor::bCollideWorld, Bool(world)));
            assert!(vm.store.set(child, Actor::bCollideWhenPlacing, Bool(placing)));
            assert_eq!(vm.needs_fit(|field| vm.store.read_or(child, field, false)), required);
        }
        for fixed in [true, false, false] {
            assert!(vm.store.set(child, Actor::bNoDelete, Bool(fixed)));
            assert_eq!(vm.call_native(DESTROY, Some(child), &mut []).unwrap(), Some(Bool(!fixed)));
            assert_eq!(vm.store.is_deleted(child), !fixed);
            assert_eq!(vm.store.get(child, Actor::bPendingDelete), Some(Bool(!fixed)));
        }
    }
}

#[test]
fn tiny_moves_preserve_position_and_collision_order_but_smooth_clears_teleport() {
    let (mut vm, class, mover) = fixture(actors(), "tiny-moves");
    let other = vm.new_object(class, None);
    for id in [mover, other] {
        assert!(vm.store.set(id, Actor::bCollideActors, Bool(true)));
    }
    let order = |vm: &mut Vm<Arc<Loader>>| vm.radius_actors(Vector::ZERO, 10.0, |_, id| Some(id));
    assert_eq!(order(&mut vm), [mover, other]);
    for name in [MOVE, "MoveSmooth"] {
        assert!(vm.store.set(mover, Actor::bJustTeleported, Bool(true)));
        for movable in [false, true] {
            assert!(vm.store.set(mover, Actor::bMovable, Bool(movable)));
            for dx in [0.0, 0.00005, -0.0001] {
                assert_eq!(vm.call_native(name, Some(mover), &mut [vector(dx, 0.0, 0.0)]).unwrap(), Some(Bool(movable)));
                assert_eq!(vm.store.vector(mover, Actor::Location), Vector::ZERO);
                assert_eq!(vm.store.get(mover, Actor::bJustTeleported), Some(Bool(name == MOVE)));
                assert_eq!(order(&mut vm), [mover, other]);
            }
        }
    }
    let d = 0.0001_f32.next_up();
    assert_eq!(vm.call_native(MOVE, Some(mover), &mut [vector(d, 0.0, 0.0)]).unwrap(), Some(Bool(true)));
    assert_eq!(vm.store.vector(mover, Actor::Location).x, d);
    assert_eq!(order(&mut vm), [other, mover]);
}

#[test]
fn relative_placement_and_physics_respect_the_base_and_attachment_bone() {
    use crate::enums::EPhysics;
    let (mut vm, class, child) = fixture(actors(), "relative-moves");
    let base = vm.new_object(class, None);
    let offset = vector(10.0, 0.0, 0.0);
    let turn = rot(0, 16384, 0);
    let place = |vm: &mut Vm<Arc<Loader>>, name, arg| vm.call_native(name, Some(child), &mut [arg]).unwrap();
    const LOCATION: &str = "SetRelativeLocation";
    const ROTATION: &str = "SetRelativeRotation";
    const PHYSICS: &str = "SetPhysics";
    assert_eq!(place(&mut vm, LOCATION, offset.clone()), Some(Bool(false)));
    assert_eq!(place(&mut vm, ROTATION, turn.clone()), Some(Bool(false)));
    assert!(vm.store.set(child, Actor::bMovable, Bool(true)));
    assert_eq!(place(&mut vm, ROTATION, turn.clone()), Some(Bool(true)));
    assert_eq!(vm.store.get(child, Actor::Rotation), Some(turn.clone()));
    assert!(vm.store.set(base, Actor::Location, vector(20.0, 0.0, 0.0)));
    assert!(vm.store.set(base, Actor::Rotation, turn.clone()));
    assert_eq!(place(&mut vm, "SetBase", Object(Some(base))), None);
    assert_eq!(place(&mut vm, LOCATION, offset.clone()), Some(Bool(true)));
    let position = vm.store.vector(child, Actor::Location);
    assert!((position - Vector::new(20.0, 10.0, 0.0)).size_squared() < 1e-8);
    assert_eq!(vm.store.vector(child, Actor::RelativeLocation), position - vm.store.vector(base, Actor::Location));
    assert_eq!(place(&mut vm, ROTATION, turn.clone()), Some(Bool(true)));
    assert_eq!(vm.store.rotator_of(child, Actor::Rotation).yaw & 65535, 32768);
    assert_eq!(place(&mut vm, "SetRotation", turn.clone()), Some(Bool(true)));
    assert_eq!(vm.store.rotator_of(child, Actor::RelativeRotation).yaw, 0);
    let bone = vm.intern("Hand");
    assert!(vm.store.set(child, Actor::AttachmentBone, Name(bone)));
    assert_eq!(place(&mut vm, LOCATION, offset.clone()), Some(Bool(true)));
    assert_eq!(place(&mut vm, ROTATION, rot(1, 2, 3)), Some(Bool(true)));
    assert_eq!(vm.store.get(child, Actor::RelativeLocation), Some(offset.clone()));
    assert_eq!(vm.store.get(child, Actor::RelativeRotation), Some(rot(1, 2, 3)));
    assert_eq!(vm.store.get(child, Actor::Rotation), Some(turn));
    assert_eq!(vm.store.vector(child, Actor::Location), position);
    assert_eq!(place(&mut vm, PHYSICS, Byte(EPhysics::Falling as u8)), None);
    assert_eq!(vm.store.get(child, Actor::Base), Some(Object(None)));
    assert_eq!(vm.store.get(base, Actor::Attached), Some(Value::Array(Vec::new())));
    for field in [Actor::Velocity, Actor::Acceleration] {
        assert!(vm.store.set(child, field, offset.clone()));
    }
    assert_eq!(place(&mut vm, PHYSICS, Byte(EPhysics::None as u8)), None);
    for field in [Actor::Velocity, Actor::Acceleration] {
        assert_eq!(vm.store.vector(child, field), Vector::ZERO);
    }
}

#[test]
fn teleport_marks_the_actor_before_the_detach_callback() {
    let (mut vm, class, child) = fixture(actors(), "detach-teleport");
    let base = vm.new_object(class, None);
    assert!(vm.store.set(child, Actor::bMovable, Bool(true)));
    vm.set_base(child, Some(base), Vector::new(0.0, 0.0, 1.0)).unwrap();
    assert_eq!(vm.store.get(child, TELEPORTED), Some(Bool(false)));
    let mut args = [vector(1.0, 0.0, 0.0), Bool(true)];
    assert_eq!(vm.call_native("SetLocation", Some(child), &mut args).unwrap(), Some(Bool(true)));
    assert_eq!(vm.store.get(child, Actor::Base), Some(Object(None)));
    assert_eq!(vm.store.get(child, TELEPORTED), Some(Bool(true)));
}
