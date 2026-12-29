use std::{collections::HashMap, hint::black_box, sync::Arc};

use p2_package::{Loader, flags::RF_NATIVE};
use p2_script::flags::{CPF_PARM, STATE_SIMULATED};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use p2_unreal::{NameId, Value, Vm, classes::{Actor, Object}, native::{NativeClass, NativeLayout}};

use super::{BATCH, SAMPLES, WARMUP, load, measure};

const ORDINARY: &str = "Ordinary";
const SIMULATED: &str = "Simulated";
const AUTHORITY: u8 = 4;
const PROXY: u8 = 2;
const SECONDS: f32 = (WARMUP + SAMPLES * BATCH + 1) as f32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    RoleRead,
    OrdinaryPoll,
    SimulatedPoll,
}

fn declare_fields(p: &mut PackageBuilder, owner: i32, header: &NativeClass) {
    let mut structs = HashMap::new();
    for (i, field) in header.fields.iter().enumerate() {
        let element = field.ty.strip_prefix("array<").and_then(|s| s.strip_suffix('>'));
        let ty = match element.unwrap_or(field.ty) {
            "byte" => Ty::Byte,
            "bool" => Ty::Bool,
            "float" => Ty::Float,
            "int" => Ty::Int,
            "name" => Ty::Name,
            "object" => Ty::Object,
            "class" => Ty::Class,
            "str" => Ty::Str,
            other => {
                let name = other.strip_prefix("struct ").expect("unsupported actor property");
                Ty::Struct(*structs.entry(name).or_insert_with(|| {
                    let id = p.struct_type(name);
                    if element.is_none() {
                        let words = header.fields[i + 1].word - field.word;
                        let storage = p.int_property(id, "Storage", 0);
                        p.array_dim(storage, words as i32);
                    }
                    id
                }))
            }
        };
        let property = if element.is_some() {
            p.array_property(owner, field.name, ty, 0)
        } else {
            p.property(owner, field.name, ty, 0)
        };
        p.array_dim(property, field.dim as i32);
    }
}

fn role_loader() -> Arc<Loader> {
    let root = Object::ObjectInternal.class();
    let header = Actor::Role.class();
    let mut p = PackageBuilder::new(header.package);
    let object = p.class(root.name, None);
    declare_fields(&mut p, object, root);
    let actor = p.class(header.name, Some(object));
    p.object_flags(actor, RF_NATIVE);
    declare_fields(&mut p, actor, header);
    let sleep = p.native_function(actor, "Sleep", 256);
    p.property(sleep, "Seconds", Ty::Float, CPF_PARM);
    let begin = p.name("Begin");
    for (name, flags) in [(ORDINARY, 0), (SIMULATED, STATE_SIMULATED)] {
        let state = p.state(actor, name);
        p.state_flags(state, flags);
        p.script(state, Script::new().sleep(SECONDS).token(Token::Stop).label_table(&[(begin, 0)]));
    }
    load(&p, "vm-roles")
}

fn prepare_role(loader: Arc<Loader>, layout: NativeLayout, case: Case) -> impl FnMut(usize) -> i64 {
    let mut vm = Vm::new(loader);
    vm.options.native_layout = layout;
    let header = Actor::Role.class();
    let class = vm.find_class(header.package, header.name).unwrap();
    let id = vm.new_object(class, None);
    assert_eq!(vm.store.native_words(id, None).is_some(), layout == NativeLayout::Checked);
    let simulated = case == Case::SimulatedPoll;
    let state = vm.intern(if simulated { SIMULATED } else { ORDINARY });
    assert!(vm.store.set(id, Actor::Role, Value::Byte(PROXY)));
    vm.goto_state(id, state, NameId::NONE).unwrap();
    vm.tick(id, 1.0).unwrap();
    assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Value::Float(if simulated { SECONDS } else { 0.0 })));
    assert!(vm.store.set(id, Actor::Role, Value::Byte(AUTHORITY)));
    assert_eq!(vm.store.get(id, Actor::Role.declared().name), Some(Value::Byte(AUTHORITY)));
    vm.goto_state(id, state, NameId::NONE).unwrap();
    vm.tick(id, 1.0).unwrap();
    let mut left = SECONDS;
    move |n| {
        if case == Case::RoleRead {
            return (0..n).map(|_| i64::from(vm.store.read_or(black_box(id), Actor::Role, AUTHORITY))).sum();
        }
        for _ in 0..n {
            vm.tick(id, 1.0).unwrap();
        }
        let previous = left;
        left = vm.store.read_or(id, Actor::LatentFloat, f32::NAN);
        (previous - left) as i64
    }
}

pub(super) fn measure_roles() {
    let loader = role_loader();
    for case in [Case::RoleRead, Case::OrdinaryPoll, Case::SimulatedPoll] {
        for layout in [NativeLayout::Checked, NativeLayout::Unchecked] {
            let prepare = || prepare_role(loader.clone(), layout, case);
            let unit = if case == Case::RoleRead { i64::from(AUTHORITY) } else { 1 };
            let allocations = measure(format_args!("{layout:?}{case:?}"), prepare, unit, unit * (SAMPLES * BATCH) as i64);
            assert_eq!(allocations, 0, "{layout:?}{case:?} allocated after warmup");
        }
    }
}
