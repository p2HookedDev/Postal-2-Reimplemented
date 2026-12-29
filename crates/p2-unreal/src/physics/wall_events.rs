use std::sync::Arc;

use p2_math::Vector;
use p2_package::Loader;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use crate::ai_move::LatentMove;
use crate::classes::{AIController, Actor, Controller, Pawn};
use crate::enums::EPhysics;
use crate::states::probe_bit;
use crate::{FunctionProfiling, NameId, Value, Vm};

const PACKAGE: &str = "Fixture";
const PAWN: &str = "Pawn";
const BOT: &str = "AIController";
const WALL: &str = "Wall";
const MOVING: &str = "Moving";
const NOTIFY: &str = "NotifyHitWall";
const HIT: &str = "HitWall";
const NEXT: &str = "NextOwner";
const HANDLED: &str = "Handled";
const CONTACT: &str = "Contact";

#[test]
fn wall_adjustment_follows_the_pawn_after_the_notification_transfers_control() {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let pawn = p.class(PAWN, None);
    let owner = p.property(pawn, "Controller", Ty::Object, 0);
    for field in ["Location", "Acceleration"] {
        p.property(pawn, field, Ty::Struct(vector), 0);
    }
    p.property(pawn, "Physics", Ty::Byte, 0);
    p.property(pawn, "bMovable", Ty::Bool, 0);
    let contact = p.property(pawn, CONTACT, Ty::Object, 0);
    p.probe(pawn, probe_bit(HIT).unwrap());
    let hit = p.function(pawn, HIT, 0);
    p.property(hit, "HitNormal", Ty::Struct(vector), CPF_PARM);
    let obstacle = p.property(hit, WALL, Ty::Object, CPF_PARM);
    p.script(hit, Script::new().token(Token::Let).token(Token::InstanceVariable).object(contact)
        .token(Token::LocalVariable).object(obstacle).token(Token::Return).token(Token::Nothing));
    p.class(WALL, None);
    let bot = p.class(BOT, None);
    let body = p.property(bot, PAWN, Ty::Object, 0);
    let next = p.property(bot, NEXT, Ty::Object, 0);
    let handled = p.property(bot, HANDLED, Ty::Bool, 0);
    p.property(bot, "MoveTimer", Ty::Float, 0);
    for field in ["bAdjusting", "bAdjustFromWalls"] {
        p.property(bot, field, Ty::Bool, 0);
    }
    let moving = p.state(bot, MOVING);
    p.probe(moving, probe_bit(NOTIFY).unwrap());
    let notify = p.function(moving, NOTIFY, 0);
    p.property(notify, "Normal", Ty::Struct(vector), CPF_PARM);
    p.property(notify, WALL, Ty::Object, CPF_PARM);
    p.property(notify, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    p.script(notify, Script::new().token(Token::Let).token(Token::Context).token(Token::InstanceVariable).object(body)
        .word(5).byte(4).token(Token::InstanceVariable).object(owner).token(Token::InstanceVariable).object(next)
        .token(Token::Return).token(Token::InstanceVariable).object(handled));
    let dir = p.write_to_temp("wall-transfer").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [bot, pawn, wall] = [BOT, PAWN, WALL].map(|name| vm.find_class(PACKAGE, name).unwrap());
    let obstacle = vm.new_object(wall, None);
    let moving = vm.intern(MOVING);
    let normal = Vector::new(-1.0, 0.0, 0.0);
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (handled, physics) in [(false, EPhysics::Walking), (true, EPhysics::Walking), (false, EPhysics::Falling)] {
            let actor = vm.new_object(pawn, None);
            let [old, new] = [(); 2].map(|()| vm.new_object(bot, None));
            for controller in [old, new] {
                assert!(vm.store.set(controller, Controller::Pawn, Value::Object(Some(actor))));
                assert!(vm.store.set(controller, Controller::bAdjusting, Value::Bool(true)));
                assert!(vm.store.set(controller, AIController::bAdjustFromWalls, Value::Bool(true)));
                assert!(vm.store.set(controller, Controller::MoveTimer, Value::Float(5.0)));
                vm.goto_state(controller, moving, NameId::NONE).unwrap();
                vm.script.states.of_mut(controller).unwrap().latent = crate::states::Latent::Move(LatentMove::MoveToward);
            }
            assert!(vm.store.set(old, NEXT, Value::Object(Some(new))));
            assert!(vm.store.set(old, HANDLED, Value::Bool(handled)));
            assert!(vm.store.set(actor, Pawn::Controller, Value::Object(Some(old))));
            assert!(vm.store.set(actor, Actor::bMovable, Value::Bool(true)));
            assert!(vm.store.set(actor, Actor::Acceleration, Value::Vector(normal)));
            assert!(vm.store.set(actor, Actor::Physics, Value::Byte(physics as u8)));
            vm.process_hit_wall(actor, normal, Some(obstacle)).unwrap();
            let adjusts = !handled && physics == EPhysics::Walking;
            assert_eq!(vm.store.get(actor, Pawn::Controller), Some(Value::Object(Some(new))));
            assert_eq!(vm.store.get(actor, CONTACT), Some(Value::Object((!handled).then_some(obstacle))));
            assert_eq!(vm.store.vector(actor, Actor::Location), Vector::new(0.0, 0.0, if adjusts { -35.0 } else { 0.0 }));
            assert_eq!(vm.store.get(old, Controller::MoveTimer), Some(Value::Float(5.0)));
            assert_eq!(vm.store.get(new, Controller::MoveTimer), Some(Value::Float(if adjusts { -1.0 } else { 5.0 })));
        }
    }
}
