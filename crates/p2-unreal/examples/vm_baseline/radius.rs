use std::sync::Arc;

use p2_math::Vector;
use p2_package::Loader;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_OUT_PARM, CPF_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use p2_unreal::{ClassId, Value, Vm, classes::Actor};

use super::{CLASS, FIELD, PACKAGE, load};

pub(super) const WALK: &str = "Walk";
const ACTOR: &str = "Actor";
const RADIUS: f32 = 800.0;
const SIDE: i32 = 5;
const COUNT: i32 = SIDE * SIDE;
const VISIT: i32 = 1 << COUNT;
pub(super) const CHECKSUM: i32 = COUNT * VISIT + (VISIT - 1);

pub(super) fn loader() -> Arc<Loader> {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let actor = p.class(ACTOR, None);
    let signature = p.int_property(actor, FIELD, 0);
    p.property(actor, "Location", Ty::Struct(vector), 0);
    p.property(actor, "bCollideActors", Ty::Bool, 0);
    for field in ["CollisionRadius", "CollisionHeight"] {
        p.property(actor, field, Ty::Float, 0);
    }
    let each = p.native_function(actor, "CollidingActors", 321);
    p.property(each, "BaseClass", Ty::Object, CPF_PARM);
    p.property(each, ACTOR, Ty::Object, CPF_PARM | CPF_OUT_PARM);
    p.property(each, "Radius", Ty::Float, CPF_PARM);
    p.property(each, "Loc", Ty::Struct(vector), CPF_PARM | CPF_OPTIONAL_PARM);
    let add = p.native_function(actor, "AddEqual_IntInt", 161);
    p.int_property(add, "A", CPF_PARM | CPF_OUT_PARM);
    p.int_property(add, "B", CPF_PARM);
    let class = p.class(CLASS, Some(actor));
    let f = p.function(class, WALK, 0);
    let item = p.property(f, "Current", Ty::Object, 0);
    let sum = p.int_property(f, "Sum", 0);
    let code = Script::new().token(Token::Iterator).byte(0x61).byte(65)
        .token(Token::ObjectConst).object(class).token(Token::LocalVariable).object(item)
        .token(Token::FloatConst).int(RADIUS.to_bits() as i32)
        .token(Token::VectorConst).int(0).int(0).int(0).token(Token::EndFunctionParms);
    let pop = code.offset() as u16 + 24;
    let code = code.word(pop).byte(161).token(Token::LocalVariable).object(sum)
        .token(Token::Context).token(Token::LocalVariable).object(item).word(5).byte(4)
        .token(Token::InstanceVariable).object(signature).token(Token::EndFunctionParms)
        .token(Token::IteratorNext);
    assert_eq!(code.offset(), u32::from(pop));
    p.script(f, code.token(Token::IteratorPop).token(Token::Return).token(Token::LocalVariable).object(sum));
    load(&p, "vm-radius")
}

pub(super) fn populate(vm: &mut Vm<Arc<Loader>>, class: ClassId) {
    let actor = vm.find_class(PACKAGE, ACTOR).unwrap();
    let mut place = |ty, at, signature| {
        let id = vm.new_object(ty, None);
        assert!(vm.store.set(id, Actor::Location, Value::Vector(at)));
        assert!(vm.store.set(id, Actor::CollisionRadius, Value::Float(16.0)));
        assert!(vm.store.set(id, Actor::CollisionHeight, Value::Float(24.0)));
        assert!(vm.store.set(id, Actor::bCollideActors, Value::Bool(true)));
        assert!(vm.store.set(id, FIELD, Value::Int(signature)));
    };
    for i in 0..COUNT {
        let x = i % SIDE - SIDE / 2;
        let y = i / SIDE - SIDE / 2;
        let z = i % 3 - 1;
        let at = Vector::new(x as f32, y as f32, z as f32) * 256.0;
        place(class, at, VISIT + (1 << i));
    }
    place(actor, Vector::ZERO, VISIT);
    place(class, Vector::new(RADIUS, 0.0, 0.0), VISIT);
    place(class, Vector::new(0.0, 0.0, RADIUS + 100.0), VISIT);
}
