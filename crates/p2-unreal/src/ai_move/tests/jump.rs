use p2_math::Vector;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PropertyType as Ty, Script, token::Token};

use crate::Value::{self, Float, Object};
use crate::classes::{Actor, Controller, Pawn, PhysicsVolume};

const PAWN: &str = "Pawn";
const CONTROLLER: &str = "Controller";
const VOLUME: &str = "PhysicsVolume";
const ENTRY: &str = "Jump";

#[test]
fn adjust_jump_returns_the_pawn_relative_velocity_without_applying_it() {
    let mut vm = super::fixture("adjust-jump", |p, vector| {
        let vector = Ty::Struct(vector);
        let volume = p.class(VOLUME, None);
        p.property(volume, PhysicsVolume::Gravity.declared().name, vector, 0);
        let pawn = p.class(PAWN, None);
        p.property(pawn, VOLUME, Ty::Object, 0);
        for field in [Actor::Location, Actor::Velocity, Actor::Acceleration] {
            p.property(pawn, field.declared().name, vector, 0);
        }
        for field in [Pawn::JumpZ, Pawn::GroundSpeed] {
            p.property(pawn, field.declared().name, Ty::Float, 0);
        }
        let controller = p.class(CONTROLLER, None);
        p.property(controller, PAWN, Ty::Object, 0);
        p.property(controller, Controller::Destination.declared().name, vector, 0);
        let native = p.native_function(controller, "EAdjustJump", 523);
        let caller = p.function(controller, ENTRY, 0);
        let mut code = Script::new().token(Token::Return).native(523);
        for arg in ["BaseZ", "XYSpeed"] {
            p.property(native, arg, Ty::Float, CPF_PARM);
            let local = p.property(caller, arg, Ty::Float, CPF_PARM);
            code = code.token(Token::LocalVariable).object(local);
        }
        for function in [native, caller] {
            p.property(function, "ReturnValue", vector, CPF_PARM | CPF_RETURN_PARM);
        }
        p.script(caller, code.token(Token::EndFunctionParms));
    });
    let [class, pawn, volume] = [CONTROLLER, PAWN, VOLUME].map(|name| vm.find_class("Fixture", name).unwrap());
    let [bot, pawn, volume] = [class, pawn, volume].map(|ty| vm.new_object(ty, None));
    let jump = vm.find_function(class, ENTRY).unwrap().unwrap();
    let velocity = Vector::new(1.0, 2.0, 90.0);
    let acceleration = Vector::new(3.0, 4.0, 5.0);
    vm.store.set_vector(bot, Controller::Destination, Vector::new(20.0, 16.0, 48.0));
    vm.store.set_vector(pawn, Actor::Location, Vector::new(20.0, 80.0, 32.0));
    vm.store.set_vector(pawn, Actor::Velocity, velocity);
    vm.store.set_vector(pawn, Actor::Acceleration, acceleration);
    assert!(vm.store.set(pawn, Pawn::JumpZ, Float(340.0)));
    assert!(vm.store.set(pawn, Pawn::GroundSpeed, Float(500.0)));
    let detached = vm.call(&jump, Some(bot), class, [Float(90.0), Float(128.0)]).unwrap();
    assert_eq!(detached, Some(Value::Vector(Vector::ZERO)));
    assert!(vm.store.set(bot, Controller::Pawn, Object(Some(pawn))));
    for (gravity, base, speed, y, z) in [
        (None, 90.0, 128.0, -128.0, 407.0),
        (Some(-512.0), 90.0, 128.0, -128.0, 160.0),
        (Some(-2048.0), 90.0, 128.0, -128.0, 430.0),
        (Some(-512.0), 320.0, 128.0, -500.0, 320.0),
        (Some(512.0), 90.0, 128.0, -128.0, 0.0),
        (Some(0.0), 90.0, 0.0, 0.0, 340.0),
    ] {
        if let Some(gravity) = gravity {
            assert!(vm.store.set(pawn, Actor::PhysicsVolume, Object(Some(volume))));
            vm.store.set_vector(volume, PhysicsVolume::Gravity, Vector::new(0.0, 0.0, gravity));
        }
        let result = vm.call(&jump, Some(bot), class, [Float(base), Float(speed)]).unwrap();
        assert_eq!(result, Some(Value::Vector(Vector::new(0.0, y, z))), "{gravity:?}, {base}, {speed}");
        assert_eq!(vm.store.vector(pawn, Actor::Velocity), velocity);
        assert_eq!(vm.store.vector(pawn, Actor::Acceleration), acceleration);
    }
}
