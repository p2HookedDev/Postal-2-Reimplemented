use std::{hint::black_box, sync::Arc};

use p2_math::Vector;
use p2_package::Loader;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_OUT_PARM, CPF_PARM};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType as Ty, Script, token::Token};
use p2_unreal::{ClassId, ObjectId, Value, Vm, classes::Actor};

use super::{BATCH, CLASS, FIELD, PACKAGE, SAMPLES, load, measure};

pub(super) const WALK: &str = "Walk";
const ACTOR: &str = "Actor";
const RADIUS: f32 = 800.0;
const SIDE: usize = 5;
const COUNT: usize = SIDE * SIDE;
const CURRENT: &str = "Current";
const RECORD: &str = "Record";
const SEEN: &str = "Seen";
const FILLER: &str = "Filler";
const GAP: usize = 256;
const VISIT: i32 = 1 << COUNT;
pub(super) const CHECKSUM: i32 = COUNT as i32 * VISIT + (VISIT - 1);

pub(super) fn loaders() -> (Arc<Loader>, Arc<Loader>) {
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
    let item = p.property(f, CURRENT, Ty::Object, 0);
    let sum = p.int_property(f, "Sum", 0);
    let head = |item| Script::new().token(Token::Iterator).byte(0x61).byte(65)
        .token(Token::ObjectConst).object(class).token(Token::LocalVariable).object(item)
        .token(Token::FloatConst).int(RADIUS.to_bits() as i32)
        .token(Token::VectorConst).int(0).int(0).int(0).token(Token::EndFunctionParms);
    let code = head(item);
    let pop = code.offset() as u16 + 24;
    let code = code.word(pop).byte(161).token(Token::LocalVariable).object(sum)
        .token(Token::Context).token(Token::LocalVariable).object(item).word(5).byte(4)
        .token(Token::InstanceVariable).object(signature).token(Token::EndFunctionParms)
        .token(Token::IteratorNext);
    assert_eq!(code.offset(), u32::from(pop));
    p.script(f, code.token(Token::IteratorPop).token(Token::Return).token(Token::LocalVariable).object(sum));
    let stationary = load(&p, "vm-radius");

    p.class(FILLER, None);
    let region = p.struct_type("PointRegion");
    p.property(region, "Zone", Ty::Object, 0);
    p.int_property(region, "iLeaf", 0);
    p.property(region, "ZoneNumber", Ty::Byte, 0);
    p.property(actor, "Region", Ty::Struct(region), 0);
    let movable = "bMovable";
    p.property(class, movable, Ty::Bool, 0);
    p.default_value(class, movable, DefaultValue::Bool(true));
    let seen = p.array_property(class, SEEN, Ty::Object, 0);
    let record = p.function(class, RECORD, 0);
    let item = p.property(record, CURRENT, Ty::Object, 0);
    let append = |s: Script| s.token(Token::Let).token(Token::DynArrayElement)
        .token(Token::DynArrayLength).token(Token::InstanceVariable).object(seen)
        .token(Token::InstanceVariable).object(seen).token(Token::LocalVariable).object(item)
        .token(Token::IteratorNext);
    let code = head(item);
    let pop = code.offset() + 2 + append(Script::new()).offset();
    p.script(record, append(code.word(pop as u16)).token(Token::IteratorPop).token(Token::Return).token(Token::Nothing));
    (stationary, load(&p, "vm-moving"))
}

fn position(i: usize, shift: usize) -> Vector {
    let x = (i % SIDE + shift) % SIDE;
    let centre = (SIDE / 2) as f32;
    Vector::new(x as f32 - centre, (i / SIDE) as f32 - centre, (i % 3) as f32 - 1.0) * 256.0
}

pub(super) fn populate(vm: &mut Vm<Arc<Loader>>, class: ClassId, gap: usize) -> [ObjectId; COUNT] {
    let actor = vm.find_class(PACKAGE, ACTOR).unwrap();
    let filler = (gap != 0).then(|| vm.find_class(PACKAGE, FILLER).unwrap());
    let mut place = |ty, at, signature| {
        if let Some(empty) = filler.filter(|_| signature != VISIT) {
            for _ in 0..gap {
                vm.new_object(empty, None);
            }
        }
        let id = vm.new_object(ty, None);
        assert!(vm.store.set(id, Actor::Location, Value::Vector(at)));
        assert!(vm.store.set(id, Actor::CollisionRadius, Value::Float(16.0)));
        assert!(vm.store.set(id, Actor::CollisionHeight, Value::Float(24.0)));
        assert!(vm.store.set(id, Actor::bCollideActors, Value::Bool(true)));
        assert!(vm.store.set(id, FIELD, Value::Int(signature)));
        id
    };
    let ids = std::array::from_fn(|i| place(class, position(i, 0), VISIT + (1 << i)));
    place(actor, Vector::ZERO, VISIT);
    place(class, Vector::new(RADIUS, 0.0, 0.0), VISIT);
    place(class, Vector::new(0.0, 0.0, RADIUS + 100.0), VISIT);
    ids
}

#[derive(Clone, Copy, Debug)]
enum Motion {
    Relink,
    MovingActors,
    SparseActors,
}

fn move_row(vm: &mut Vm<Arc<Loader>>, ids: &[ObjectId; COUNT], shift: usize) {
    for (i, &id) in ids[..SIDE].iter().enumerate() {
        let mut args = [Value::Vector(position(i, shift)), Value::Bool(true)];
        assert_eq!(vm.call_native("SetLocation", Some(id), &mut args).unwrap(), Some(Value::Bool(true)));
    }
}

fn moving_walk(loader: Arc<Loader>, motion: Motion) -> impl FnMut(usize) -> i64 {
    let mut vm = Vm::new(loader);
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let caller = vm.new_object(class, None);
    let gap = if matches!(motion, Motion::SparseActors) { GAP } else { 0 };
    let ids = populate(&mut vm, class, gap);
    let walk = vm.find_function(class, WALK).unwrap().unwrap();
    if matches!(motion, Motion::Relink) {
        assert_eq!(vm.call(&walk, Some(caller), class, []).unwrap(), Some(Value::Int(CHECKSUM)));
    }
    let mut shift = 0;
    move |n| {
        let mut sum = 0;
        for _ in 0..n {
            shift ^= 1;
            move_row(&mut vm, &ids, shift);
            if matches!(motion, Motion::Relink) {
                sum += SIDE as i64;
            } else {
                let Some(Value::Int(value)) = black_box(vm.call(&walk, Some(caller), class, []).unwrap()) else { panic!("missing walk result") };
                sum += i64::from(value);
            }
        }
        sum
    }
}

fn verify_order(loader: Arc<Loader>, gap: usize) {
    let mut vm = Vm::new(loader);
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let caller = vm.new_object(class, None);
    let ids = populate(&mut vm, class, gap);
    let record = vm.find_function(class, RECORD).unwrap().unwrap();
    for shift in [0, 1, 0] {
        move_row(&mut vm, &ids, shift);
        assert!(vm.store.set(caller, SEEN, Value::Array(Vec::new())));
        vm.call(&record, Some(caller), class, []).unwrap();
        let mut grid = ids;
        grid[..SIDE].rotate_right(shift);
        let mut expected = Vec::new();
        for x in (0..SIDE).rev() {
            for y in (0..SIDE).rev() {
                expected.push(Value::Object(Some(grid[y * SIDE + x])));
            }
        }
        assert_eq!(vm.store.get(caller, SEEN), Some(Value::Array(expected)));
    }
    println!("Radius order checked for {COUNT} actors with {} fillers and {SIDE} moves per walk", gap * COUNT);
}

pub(super) fn measure_movement(loader: Arc<Loader>) {
    for motion in [Motion::Relink, Motion::MovingActors, Motion::SparseActors] {
        let initial = if matches!(motion, Motion::Relink) { SIDE as i64 } else { i64::from(CHECKSUM) };
        measure(motion, || moving_walk(loader.clone(), motion), initial, initial * (BATCH * SAMPLES) as i64);
    }
    verify_order(loader.clone(), 0);
    verify_order(loader, GAP);
}
