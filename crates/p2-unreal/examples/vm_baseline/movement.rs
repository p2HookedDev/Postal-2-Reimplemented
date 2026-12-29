use std::sync::Arc;

use p2_math::Vector;
use p2_package::Loader;
use p2_script::flags::CPF_PARM;
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use p2_unreal::{NameId, Value, Vm, classes::{Actor, Controller, Pawn}};

use super::{FIELD, PACKAGE, SAMPLES, load, measure};

const ACTOR: &str = "Actor";
const PAWN: &str = "Pawn";
const CONTROLLER: &str = "Controller";
const POINT: &str = "ToPoint";
const TARGET: &str = "ToActor";

#[derive(Clone, Copy, Debug)]
enum Poll {
    MoveTo,
    MoveToward,
    Adjusting,
    Preparing,
}

fn movement_loader() -> Arc<Loader> {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let vector = Ty::Struct(vector);
    let actor = p.class(ACTOR, None);
    p.property(actor, Actor::Role.declared().name, Ty::Byte, 0);
    p.property(actor, Actor::Location.declared().name, vector, 0);
    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, Actor::Acceleration.declared().name, vector, 0);
    p.property(pawn, Pawn::AccelRate.declared().name, Ty::Float, 0);
    p.property(pawn, CONTROLLER, Ty::Object, 0);
    let controller = p.class(CONTROLLER, Some(actor));
    p.property(controller, PAWN, Ty::Object, 0);
    p.property(controller, Controller::MoveTimer.declared().name, Ty::Float, 0);
    for field in [Controller::bPreparingMove, Controller::bAdjusting] {
        p.property(controller, field.declared().name, Ty::Bool, 0);
    }
    p.property(controller, Controller::AdjustLoc.declared().name, vector, 0);
    let point = p.property(controller, Controller::Destination.declared().name, vector, 0);
    let target = p.property(controller, Controller::MoveTarget.declared().name, Ty::Object, 0);
    let resumed = p.int_property(controller, FIELD, 0);
    let begin = p.name("Begin");
    for (state, name, index, input, ty) in [
        (POINT, "MoveTo", 500, point, vector),
        (TARGET, "MoveToward", 502, target, Ty::Object),
    ] {
        let native = p.native_function(controller, name, index);
        p.property(native, "Goal", ty, CPF_PARM);
        let active = p.state(controller, state);
        p.script(active, Script::new().native(index).token(Token::InstanceVariable).object(input)
            .token(Token::EndFunctionParms).set_instance_int(resumed, 1).token(Token::Stop).label_table(&[(begin, 0)]));
    }
    load(&p, "vm-movement")
}

fn prepare_poll(loader: Arc<Loader>, poll: Poll) -> impl FnMut(usize) -> i64 {
    let mut vm = Vm::new(loader);
    let [id, pawn, goal] = [CONTROLLER, PAWN, ACTOR].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    assert!(vm.store.set(id, Actor::Role, Value::Byte(4)));
    assert!(vm.store.set(id, Controller::Pawn, Value::Object(Some(pawn))));
    assert!(vm.store.set(pawn, Pawn::Controller, Value::Object(Some(id))));
    assert!(vm.store.set(pawn, Pawn::AccelRate, Value::Float(128.0)));
    let start = Value::Vector(Vector::new(512.0, 0.0, 0.0));
    assert!(vm.store.set(goal, Actor::Location, start.clone()));
    assert!(vm.store.set(id, Controller::Destination, start));
    assert!(vm.store.set(id, Controller::MoveTarget, Value::Object(Some(goal))));
    let point = matches!(poll, Poll::MoveTo);
    let state = vm.intern(if point { POINT } else { TARGET });
    vm.goto_state(id, state, NameId::NONE).unwrap();
    vm.tick(id, 1.0 / 60.0).unwrap();
    let action = if point { 501 } else { 503 };
    assert_eq!(vm.call_native("InLatentExecution", Some(id), &mut [Value::Int(action)]).unwrap(), Some(Value::Bool(true)));
    assert!(vm.store.set(goal, Actor::Location, Value::Vector(Vector::new(0.0, 512.0, 0.0))));
    assert!(vm.store.set(id, Controller::AdjustLoc, Value::Vector(Vector::new(-512.0, 0.0, 0.0))));
    assert!(vm.store.set(id, Controller::bAdjusting, Value::Bool(matches!(poll, Poll::Adjusting))));
    assert!(vm.store.set(id, Controller::bPreparingMove, Value::Bool(matches!(poll, Poll::Preparing))));
    move |n| {
        assert!(vm.store.set(pawn, Actor::Acceleration, Value::Vector(Vector::ZERO)));
        for _ in 0..n {
            vm.tick(id, 1.0 / 60.0).unwrap();
        }
        assert_eq!(vm.store.get(id, FIELD), Some(Value::Int(0)));
        let acceleration = vm.store.vector(pawn, Actor::Acceleration);
        (acceleration.x + 2.0 * acceleration.y) as i64
    }
}

pub(super) fn measure_polls() {
    let loader = movement_loader();
    for (poll, expected) in [(Poll::MoveTo, 128), (Poll::MoveToward, 256), (Poll::Adjusting, -128), (Poll::Preparing, 0)] {
        let allocations = measure(poll, || prepare_poll(loader.clone(), poll), expected, expected * SAMPLES as i64);
        assert_eq!(allocations, 0, "{poll:?} allocated after warmup");
    }
}
