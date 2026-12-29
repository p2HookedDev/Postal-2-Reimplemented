use std::sync::Arc;

use p2_math::Vector;
use p2_package::Loader;
use p2_script::flags::{CPF_OUT_PARM, CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use p2_unreal::{ClassId, ObjectId, Value, Vm, classes::{Actor, Controller, LevelInfo}};

use super::{CLASS, FIELD, PACKAGE, load};

pub(super) const COUNT: i32 = 32;
pub(super) const SEPARATE: &str = "Separate";
pub(super) const SHARED: &str = "Shared";
const LEVEL: &str = "LevelInfo";
const PAWN: &str = "Pawn";
const HEALTH: &str = "Health";
const AIM: &str = "BestAim";
const DISTANCE: &str = "BestDist";
const PICK: u16 = 531;

pub(super) fn loader() -> Arc<Loader> {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let actor = p.class("Actor", None);
    let rank = p.int_property(actor, FIELD, 0);
    p.property(actor, "Location", Ty::Struct(vector), 0);
    p.property(actor, "bProjTarget", Ty::Bool, 0);
    let pawn = p.class(PAWN, Some(actor));
    p.int_property(pawn, HEALTH, 0);
    let level = p.class(LEVEL, Some(actor));
    p.property(level, "ControllerList", Ty::Object, 0);
    let controller = p.class("Controller", Some(actor));
    p.property(controller, PAWN, Ty::Object, 0);
    p.property(controller, "nextController", Ty::Object, 0);
    let pick = p.native_function(controller, "PickTarget", PICK);
    for field in [AIM, DISTANCE] {
        p.property(pick, field, Ty::Float, CPF_PARM | CPF_OUT_PARM);
    }
    for field in ["FireDir", "ProjStart"] {
        p.property(pick, field, Ty::Struct(vector), CPF_PARM);
    }
    p.property(pick, "ReturnValue", Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    let class = p.class(CLASS, Some(controller));
    let aim = p.property(class, AIM, Ty::Float, 0);
    let distance = p.property(class, DISTANCE, Ty::Float, 0);
    for (name, second) in [(SEPARATE, distance), (SHARED, aim)] {
        let f = p.function(class, name, 0);
        p.script(f, Script::new()
            .token(Token::Let).token(Token::InstanceVariable).object(aim).token(Token::FloatConst).int(0.95f32.to_bits() as i32)
            .token(Token::Let).token(Token::InstanceVariable).object(distance).token(Token::FloatConst).int((-1.0f32).to_bits() as i32)
            .token(Token::Return).token(Token::Context).byte(0x60 + (PICK >> 8) as u8).byte(PICK as u8)
            .token(Token::InstanceVariable).object(aim).token(Token::InstanceVariable).object(second)
            .token(Token::VectorConst).int(1.0f32.to_bits() as i32).int(0).int(0)
            .token(Token::VectorConst).int(0).int(0).int(0).token(Token::EndFunctionParms)
            .word(5).byte(4).token(Token::InstanceVariable).object(rank));
    }
    load(&p, "vm-targets")
}

pub(super) fn populate(vm: &mut Vm<Arc<Loader>>, this: ObjectId, class: ClassId) {
    let body = vm.find_class(PACKAGE, PAWN).unwrap();
    let info = vm.find_class(PACKAGE, LEVEL).unwrap();
    let level = vm.new_object(info, None);
    vm.set_level(level);
    let mine = vm.new_object(body, None);
    assert!(vm.store.set(this, Controller::Pawn, Value::Object(Some(mine))));
    let mut head = None;
    for rank in (1..=COUNT).rev() {
        let pawn = vm.new_object(body, None);
        let controller = vm.new_object(class, None);
        let at = Vector::new(744.0, (7 * (COUNT - rank)) as f32, 0.0);
        assert!(vm.store.set(pawn, Actor::Location, Value::Vector(at)));
        assert!(vm.store.set(pawn, Actor::bProjTarget, Value::Bool(true)));
        assert!(vm.store.set(pawn, HEALTH, Value::Int(100)));
        assert!(vm.store.set(pawn, FIELD, Value::Int(rank)));
        assert!(vm.store.set(controller, Controller::Pawn, Value::Object(Some(pawn))));
        assert!(vm.store.set(controller, Controller::nextController, Value::Object(head)));
        head = Some(controller);
    }
    assert!(vm.store.set(level, LevelInfo::ControllerList, Value::Object(head)));
}

pub(super) fn verify(loader: Arc<Loader>) {
    let mut vm = Vm::new(loader);
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let this = vm.new_object(class, None);
    populate(&mut vm, this, class);
    vm.diagnostics.count_work = true;
    for (entry, winner, aim, distance, traces) in [(SEPARATE, COUNT, 1.0, 744.0, COUNT), (SHARED, 1, 775.0, -1.0, 1)] {
        let f = vm.find_function(class, entry).unwrap().unwrap();
        assert_eq!(vm.call(&f, Some(this), class, []).unwrap(), Some(Value::Int(winner)));
        assert_eq!(vm.store.get(this, AIM), Some(Value::Float(aim)));
        assert_eq!(vm.store.get(this, DISTANCE), Some(Value::Float(distance)));
        assert!(vm.take_work_counts().contains(&("trace", traces as u64)));
        println!("{entry}: {COUNT} candidates, {traces} visibility traces, winner {winner}, aim {aim}, distance {distance}");
    }
}
