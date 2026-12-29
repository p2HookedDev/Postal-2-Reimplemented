use super::*;
use crate::classes::{Actor, KarmaParams, KarmaParamsRBFull};
use crate::FunctionProfiling::{Off, On};
use p2_package::Loader;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use Value::{Bool, Byte, Float, Object};

const PACKAGE: &str = "Fixture";
const ACTOR: &str = "Actor";
const COLLISION: &str = "KarmaParamsCollision";
const PARAMS: &str = "KarmaParams";
const FULL: &str = "KarmaParamsRBFull";
const DAMP: &str = "KSetDampingProps";
const TENSOR: &str = "KSetInertiaTensor";
const OFFSET: &str = "KSetCOMOffset";
const UPRIGHT: &str = "KSetStayUpright";
const GET_OFFSET: &str = "KGetCOMOffset";
const GET_POSITION: &str = "KGetCOMPosition";
const GET_TENSOR: &str = "KGetInertiaTensor";
const GET_DAMP: &str = "KGetDampingProps";
const IMPULSE: &str = "KAddImpulse";
const FORCE: &str = "KAddForce";
const TORQUE: &str = "KAddTorque";
const DISABLE: &str = "KDisableKarma";
const WAKE: &str = "KWake";
const BLOCK: &str = "KSetBlockKarma";
const PAIR_OFF: &str = "KDisableCollision";
const PAIR_ON: &str = "KEnableCollision";
const PLACE: &str = "SetLocation";
const MOVE: &str = "Move";
const TURN: &str = "SetRotation";
const CONSTRAINT: &str = "KConstraint";
const STEP: f32 = 1.0 / 60.0;

type TestVm = Vm<Arc<Loader>>;

fn body_package() -> PackageBuilder {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let v = Ty::Struct(vector);
    let rotator = p.struct_type("Rotator");
    for angle in ["Pitch", "Yaw", "Roll"] {
        p.property(rotator, angle, Ty::Int, 0);
    }
    let actor = p.class(ACTOR, None);
    p.property(actor, "KParams", Ty::Object, 0);
    p.property(actor, "Physics", Ty::Byte, 0);
    p.property(actor, "Location", v, 0);
    p.property(actor, "Rotation", Ty::Struct(rotator), 0);
    p.property(actor, "Velocity", v, 0);
    p.property(actor, "DrawScale", Ty::Float, 0);
    p.property(actor, "bStasis", Ty::Bool, 0);
    p.property(actor, "bMovable", Ty::Bool, 0);
    p.property(actor, "bBlockKarma", Ty::Bool, 0);
    p.class(CONSTRAINT, Some(actor));
    let collision = p.class(COLLISION, None);
    let params = p.class(PARAMS, Some(collision));
    for field in ["KMass", "KLinearDamping", "KAngularDamping"] {
        p.property(params, field, Ty::Float, 0);
    }
    for field in ["KStartEnabled", "bKNonSphericalInertia", "bKStayUpright", "bKAllowRotate"] {
        p.property(params, field, Ty::Bool, 0);
    }
    let full = p.class(FULL, Some(params));
    let tensor = p.property(full, "KInertiaTensor", Ty::Float, 0);
    p.array_dim(tensor, 6);
    p.property(full, "KCOMOffset", v, 0);
    for (name, args) in [
        (DAMP, &[Ty::Float, Ty::Float][..]), (TENSOR, &[v, v]), (OFFSET, &[v]),
        (UPRIGHT, &[Ty::Bool, Ty::Bool]), (IMPULSE, &[v, v]), (FORCE, &[v]),
        (TORQUE, &[v]), (DISABLE, &[]), (WAKE, &[]),
        (BLOCK, &[Ty::Bool]), (PAIR_OFF, &[Ty::Object]), (PAIR_ON, &[Ty::Object]),
        (PLACE, &[v, Ty::Bool]), (MOVE, &[v]), (TURN, &[Ty::Struct(rotator)]),
    ] {
        let native = p.native_function(actor, name, 0);
        let wrapper = p.function(actor, &format!("Call{name}"), 0);
        let mut code = Script::new().token(Token::FinalFunction).object(native);
        for (i, &ty) in args.iter().enumerate() {
            let field = format!("Arg{i}");
            p.property(native, &field, ty, CPF_PARM);
            let arg = p.property(wrapper, &field, ty, CPF_PARM);
            code = code.token(Token::LocalVariable).object(arg);
        }
        if matches!(name, IMPULSE | FORCE) {
            let ty = if name == IMPULSE { Ty::Name } else { v };
            p.property(native, "Optional", ty, CPF_PARM | CPF_OPTIONAL_PARM);
        }
        p.script(wrapper, code.token(Token::EndFunctionParms).return_void());
    }
    p
}

fn make_prop(tag: &str) -> (TestVm, ObjectId, ObjectId) {
    let dir = body_package().write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    vm.karma.world = Some(World::with_threads(Vector::ZERO, 1));
    let [actor, params] = [ACTOR, FULL].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    assert!(vm.store.set(actor, Actor::KParams, Object(Some(params))));
    assert!(vm.store.set(actor, Actor::DrawScale, Float(1.0)));
    assert!(vm.store.set(actor, Actor::bBlockKarma, Bool(true)));
    assert!(vm.store.set(params, KarmaParams::KMass, Float(2.0)));
    assert!(vm.store.set(params, KarmaParams::KStartEnabled, Bool(true)));
    assert!(vm.store.set(params, KarmaParams::bKNonSphericalInertia, Bool(true)));
    for (i, x) in [1.0, 0.0, 0.0, 1.0, 0.0, 1.0].into_iter().enumerate() {
        assert!(vm.store.set_element(params, KarmaParamsRBFull::KInertiaTensor, i, Float(x)));
    }
    (vm, actor, params)
}

fn command(vm: &mut TestVm, actor: ObjectId, name: &str, args: impl IntoIterator<Item = Value>) {
    let class = vm.store.object(actor).class.unwrap();
    let f = vm.find_function(class, &format!("Call{name}")).unwrap().unwrap();
    assert_eq!(vm.call(&f, Some(actor), class, args).unwrap(), None);
    assert!(vm.diagnostics.missing_natives.is_empty());
}

fn activate_prop(vm: &mut TestVm, actor: ObjectId) -> BodyId {
    assert!(vm.store.set(actor, Actor::Physics, Byte(EPhysics::Karma as u8)));
    vm.karma_body(actor).unwrap()
}

#[test]
fn parameter_classes_gate_setters_and_leave_missing_outputs_alone() {
    let (mut vm, actor, full) = make_prop("body-properties");
    let [collision, plain] = [COLLISION, PARAMS].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    let offset = Value::Vector(Vector::new(0.5, -0.25, 0.125));
    let a = Value::Vector(Vector::new(2.0, 0.1, 0.2));
    let b = Value::Vector(Vector::new(3.0, 0.3, 4.0));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for params in [None, Some(collision), Some(plain), Some(full)] {
            assert!(vm.store.set(actor, Actor::KParams, Object(params)));
            command(&mut vm, actor, DAMP, [Float(0.25), Float(0.75)]);
            command(&mut vm, actor, OFFSET, [offset.clone()]);
            command(&mut vm, actor, TENSOR, [a.clone(), b.clone()]);
            command(&mut vm, actor, UPRIGHT, [Bool(true), Bool(false)]);
            let mut damping = [Float(9.0), Float(8.0)];
            let mut tensor = [offset.clone(), offset.clone()];
            let mut com = [a.clone()];
            let mut position = [b.clone()];
            for (name, out) in [(GET_DAMP, &mut damping[..]), (GET_TENSOR, &mut tensor), (GET_OFFSET, &mut com), (GET_POSITION, &mut position)] {
                assert_eq!(vm.call_native(name, Some(actor), out).unwrap(), None);
            }
            if let Some(k) = params.filter(|&k| k != collision) {
                assert_eq!(damping, [Float(0.25), Float(0.75)]);
                assert_eq!(vm.store.get(k, KarmaParams::bKStayUpright), Some(Bool(true)));
                assert_eq!(vm.store.get(k, KarmaParams::bKAllowRotate), Some(Bool(false)));
            } else {
                assert_eq!(damping, [Float(9.0), Float(8.0)]);
            }
            if params == Some(full) {
                assert_eq!(com[0], offset);
                assert_eq!(tensor, [b.clone(), a.clone()]);
            } else {
                assert_eq!(com[0], a);
                assert_eq!(tensor, [offset.clone(), offset.clone()]);
            }
            assert_eq!(position[0], b);
        }
    }
}

#[test]
fn parameter_refresh_moves_a_deferred_center_only_after_unlocking() {
    let (mut vm, actor, params) = make_prop("body-center");
    let origin = Vector::new(10.0, 30.0, 20.0);
    vm.store.set_vector(actor, Actor::Location, origin);
    vm.store.set(actor, Actor::DrawScale, Float(2.0));
    let id = activate_prop(&mut vm, actor);
    let center = |vm: &mut TestVm| {
        let mut out = [Value::Vector(Vector::ZERO)];
        vm.call_native(GET_POSITION, Some(actor), &mut out).unwrap();
        out[0].clone()
    };
    let offset = Vector::new(0.5, -0.25, 0.125);
    command(&mut vm, actor, UPRIGHT, [Bool(true), Bool(true)]);
    command(&mut vm, actor, OFFSET, [Value::Vector(offset)]);
    assert_eq!(vm.store.vector(params, KarmaParamsRBFull::KCOMOffset), offset);
    assert_eq!(center(&mut vm), Value::Vector(origin));
    command(&mut vm, actor, UPRIGHT, [Bool(false), Bool(false)]);
    assert_eq!(center(&mut vm), Value::Vector(origin));
    command(&mut vm, actor, DAMP, [Float(0.25), Float(0.75)]);
    assert_eq!(center(&mut vm), Value::Vector(origin + offset * 100.0));
    assert_eq!(vm.karma_body(actor), Some(id));
}

#[test]
fn a_prop_finishes_its_last_moving_step_at_the_solved_location() {
    let (mut vm, actor, _) = make_prop("body-settle");
    let id = activate_prop(&mut vm, actor);
    vm.karma.world.as_mut().unwrap().set_velocity(id, Vector::new(5.0, 0.0, 0.0));
    assert!(vm.karma_tick(STEP / 4.0).is_empty());
    let settled = (0..60).any(|_| {
        assert!(vm.karma_tick(STEP).is_empty());
        vm.karma.world.as_ref().unwrap().is_sleeping(id)
    });
    assert!(settled);
    assert!(vm.karma_tick(STEP).is_empty());
    let solved = vm.karma.world.as_ref().unwrap().pose(id).unwrap().0;
    assert!(solved.x > 0.5);
    let shown = vm.store.vector(actor, Actor::Location);
    assert!((shown - solved).size() < 0.001, "shown at {shown:?}, solved at {solved:?}");
}

#[test]
fn disabling_a_spinning_prop_finishes_the_step_and_holds_its_velocity() {
    let (mut vm, actor, _) = make_prop("body-disabled-pose");
    let id = activate_prop(&mut vm, actor);
    let world = vm.karma.world.as_mut().unwrap();
    let speed = Vector::new(60.0, 0.0, 0.0);
    world.set_velocity(id, speed);
    world.set_spin(id, Vector::new(0.0, 0.0, 1.0));
    assert!(vm.karma_tick(STEP * 1.25).is_empty());
    assert_eq!(vm.store.vector(actor, Actor::Velocity), speed);
    let start = vm.store.rotator_of(actor, Actor::Rotation);
    command(&mut vm, actor, DISABLE, []);
    assert!(vm.karma_tick(STEP / 4.0).is_empty());
    let middle = vm.store.rotator_of(actor, Actor::Rotation);
    assert_eq!(vm.store.vector(actor, Actor::Velocity), Vector::ZERO);
    assert!(vm.karma_tick(STEP).is_empty());
    let world = vm.karma.world.as_ref().unwrap();
    assert!(world.is_sleeping(id));
    let (location, rotation) = world.pose(id).unwrap();
    let end = vm.store.rotator_of(actor, Actor::Rotation);
    assert_eq!(end, quat_to_rotator(rotation));
    assert!(start.yaw < middle.yaw && middle.yaw < end.yaw);
    assert_eq!(vm.store.vector(actor, Actor::Location), location);
    command(&mut vm, actor, WAKE, []);
    assert_eq!(vm.karma.world.as_ref().unwrap().velocity(id), Some(speed));
}

#[test]
fn script_placement_supersedes_a_disabled_props_unfinished_step() {
    let (mut vm, actor, _) = make_prop("body-disabled-placement");
    let id = activate_prop(&mut vm, actor);
    vm.karma.world.as_mut().unwrap().set_velocity(id, Vector::new(60.0, 0.0, 0.0));
    assert!(vm.karma_tick(STEP * 1.25).is_empty());
    assert!(vm.karma.world.as_ref().unwrap().is_interpolating(id));
    command(&mut vm, actor, DISABLE, []);
    let placed = Vector::new(19.0, -21.0, 40.0);
    let rotation = Rotator::new(0, 65536 + 32, 0);
    vm.store.set_vector(actor, Actor::Location, placed);
    assert!(vm.store.set(actor, Actor::Rotation, Value::Rotator(rotation)));
    for delta in [STEP / 4.0, STEP] {
        assert!(vm.karma_tick(delta).is_empty());
        assert_eq!(vm.store.vector(actor, Actor::Location), placed);
        assert_eq!(vm.store.rotator_of(actor, Actor::Rotation), rotation);
        let world = vm.karma.world.as_ref().unwrap();
        assert!(world.is_sleeping(id));
        assert_eq!(world.pose(id).unwrap().0, placed);
    }
}

#[test]
fn a_script_can_move_a_disabled_prop_before_switching_off_its_support() {
    for (action, immediate) in [(PLACE, true), (PLACE, false), (MOVE, true)] {
        let (mut vm, support, params) = make_prop("body-placed-before-removal");
        let load = vm.duplicate_object(support);
        assert!(vm.store.set(load, Actor::bMovable, Bool(true)));
        let other_params = vm.duplicate_object(params);
        vm.store.set(load, Actor::KParams, Object(Some(other_params)));
        vm.store.set_vector(load, Actor::Location, Vector::new(0.0, 0.0, 2.0));
        let [base, id] = [support, load].map(|actor| activate_prop(&mut vm, actor));
        assert!(vm.karma_tick(STEP).is_empty());
        assert!(vm.karma.world.as_ref().unwrap().is_constrained(base));
        command(&mut vm, load, DISABLE, []);
        let placed = Vector::new(500.0, 0.0, 2.0);
        if action == MOVE {
            command(&mut vm, load, action, [Value::Vector(Vector::new(500.0, 0.0, 0.0))]);
        } else {
            command(&mut vm, load, action, [Value::Vector(placed), Bool(true)]);
        }
        assert_eq!(vm.store.vector(load, Actor::Location), placed);
        if immediate {
            command(&mut vm, support, BLOCK, [Bool(false)]);
        } else {
            assert!(vm.store.set(support, Actor::Physics, Byte(EPhysics::None as u8)));
        }
        assert!(vm.karma_tick(STEP / 4.0).is_empty());
        let world = vm.karma.world.as_ref().unwrap();
        assert!(world.is_sleeping(id), "{action}, immediate removal {immediate}");
        assert_eq!(world.pose(id).unwrap().0, placed);
    }
}

#[test]
fn rejected_placement_leaves_the_body_alone_and_a_turn_updates_it_immediately() {
    let (mut vm, actor, _) = make_prop("body-placed-turn");
    let id = activate_prop(&mut vm, actor);
    command(&mut vm, actor, DISABLE, []);
    let rotation = Rotator::new(0, 16384, 0);
    let before = vm.karma.world.as_ref().unwrap().pose(id);
    command(&mut vm, actor, PLACE, [Value::Vector(Vector::new(21.0, 0.0, 0.0)), Bool(true)]);
    command(&mut vm, actor, TURN, [Value::Rotator(rotation)]);
    assert_eq!(vm.karma.world.as_ref().unwrap().pose(id), before);
    assert!(vm.store.set(actor, Actor::bMovable, Bool(true)));
    command(&mut vm, actor, TURN, [Value::Rotator(rotation)]);
    assert_eq!(vm.store.rotator_of(actor, Actor::Rotation), rotation);
    let world = vm.karma.world.as_ref().unwrap();
    assert!(world.is_sleeping(id));
    assert_eq!(quat_to_rotator(world.pose(id).unwrap().1), rotation);
}

#[test]
fn disable_holds_motion_until_wake_and_impulse_wakes_a_prop() {
    let (mut vm, actor, _) = make_prop("body-wake");
    let id = activate_prop(&mut vm, actor);
    let speed = Vector::new(30.0, 0.0, 0.0);
    vm.karma.world.as_mut().unwrap().set_velocity(id, speed);
    for action in [WAKE, IMPULSE] {
        command(&mut vm, actor, DISABLE, []);
        assert!(vm.store.set(actor, Actor::bStasis, Bool(true)));
        command(&mut vm, actor, FORCE, [Value::Vector(speed)]);
        command(&mut vm, actor, TORQUE, [Value::Vector(speed)]);
        let world = vm.karma.world.as_mut().unwrap();
        world.step(STEP);
        assert!(world.is_sleeping(id));
        assert_eq!(world.velocity(id), Some(Vector::ZERO));
        assert_eq!(vm.store.get(actor, Actor::bStasis), Some(Bool(true)));
        let expected = if action == WAKE {
            command(&mut vm, actor, action, []);
            speed
        } else {
            let impulse = Value::Vector(Vector::new(0.0, 2_000.0, 0.0));
            command(&mut vm, actor, action, [impulse, Value::Vector(Vector::ZERO)]);
            Vector::new(30.0, 10.0, 0.0)
        };
        assert_eq!(vm.store.get(actor, Actor::bStasis), Some(Bool(false)));
        let world = vm.karma.world.as_ref().unwrap();
        assert!(!world.is_sleeping(id));
        assert_eq!(world.velocity(id), Some(expected));
    }
}

#[test]
fn force_lasts_one_step_and_damping_changes_the_live_velocity() {
    let (mut vm, actor, params) = make_prop("body-force");
    let id = activate_prop(&mut vm, actor);
    let force = Vector::new(120.0, 0.0, 0.0);
    command(&mut vm, actor, FORCE, [Value::Vector(force)]);
    let world = vm.karma.world.as_mut().unwrap();
    for _ in 0..2 {
        world.step(STEP);
        assert!((world.velocity(id).unwrap().x - 50.0).abs() < 0.001);
    }
    vm.store.set(params, KarmaParams::KMass, Float(4.0));
    command(&mut vm, actor, DAMP, [Float(6.0), Float(0.0)]);
    let world = vm.karma.world.as_mut().unwrap();
    assert_eq!(world.mass(id), Some(4.0));
    world.step(STEP);
    let slowed = world.velocity(id).unwrap().x;
    assert!(slowed > 0.0 && slowed < 50.0);
}

#[test]
fn torque_observes_tensor_order_and_the_upright_yaw_setting() {
    let turn = |moment, upright, yaw| {
        let (mut vm, actor, _) = make_prop("body-spin");
        let id = activate_prop(&mut vm, actor);
        let first = Value::Vector(Vector::new(1.0, 0.0, 0.0));
        let second = Value::Vector(Vector::new(1.0, 0.0, moment));
        command(&mut vm, actor, TENSOR, [first, second]);
        command(&mut vm, actor, UPRIGHT, [Bool(upright), Bool(yaw)]);
        command(&mut vm, actor, TORQUE, [Value::Vector(Vector::new(0.0, 0.0, 120.0))]);
        let world = vm.karma.world.as_mut().unwrap();
        world.step(STEP);
        world.step(STEP);
        world.pose(id).unwrap().1[2].abs()
    };
    let [free, heavy, locked, yaw] = [(1.0, false, false), (2.0, false, false), (1.0, true, false), (1.0, true, true)]
        .map(|(moment, upright, allow_yaw)| turn(moment, upright, allow_yaw));
    assert!(free > 0.0 && (free / heavy - 2.0).abs() < 0.001);
    assert_eq!(locked, 0.0);
    assert!((yaw - free).abs() < 0.0001);
}

#[test]
fn collision_pair_switches_are_symmetric_and_independent_of_actor_blocking() {
    let (mut vm, first, params) = make_prop("body-pairs");
    let second = vm.duplicate_object(first);
    let other_params = vm.duplicate_object(params);
    vm.store.set(second, Actor::KParams, Object(Some(other_params)));
    vm.store.set_vector(second, Actor::Location, Vector::new(1.5, 0.0, 0.0));
    let ids = [first, second].map(|actor| activate_prop(&mut vm, actor));
    let contact = |vm: &mut TestVm| {
        let world = vm.karma.world.as_mut().unwrap();
        world.step(STEP);
        assert_eq!(world.is_constrained(ids[0]), world.is_constrained(ids[1]));
        world.is_constrained(ids[0])
    };
    for other in [None, Some(first)] {
        command(&mut vm, first, PAIR_OFF, [Object(other)]);
    }
    assert!(contact(&mut vm));
    command(&mut vm, first, PAIR_OFF, [Object(Some(second))]);
    assert!(!contact(&mut vm));
    for block in [false, false, true] {
        command(&mut vm, first, BLOCK, [Bool(block)]);
        assert_eq!(vm.store.get(first, Actor::bBlockKarma), Some(Bool(block)));
        assert_eq!(vm.karma.world.as_ref().unwrap().mass(ids[0]), Some(2.0));
        assert!(!contact(&mut vm));
    }
    command(&mut vm, second, PAIR_ON, [Object(Some(first))]);
    assert!(contact(&mut vm));
    command(&mut vm, first, BLOCK, [Bool(false)]);
    assert!(!contact(&mut vm));
    command(&mut vm, first, BLOCK, [Bool(true)]);
    assert!(contact(&mut vm));
    let class = vm.find_class(PACKAGE, CONSTRAINT).unwrap();
    let joint = vm.new_object(class, None);
    command(&mut vm, joint, BLOCK, [Bool(true)]);
    assert_eq!(vm.store.get(joint, Actor::bBlockKarma), Some(Bool(false)));
}
