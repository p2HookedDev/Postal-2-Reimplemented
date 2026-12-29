use std::sync::Arc;

use p2_math::Vector;
use p2_package::Loader;
use p2_script::flags::CPF_PARM;
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use crate::classes::{Actor, LevelInfo};
use crate::enums::ENetMode;
use crate::states::probe_bit;
use crate::{FunctionProfiling, NameId, ObjectId, Value, Vm};

const PACKAGE: &str = "Fixture";
const BODY: &str = "Fixture.Body";
const ACTOR: &str = "Actor";
const HOLDER: &str = "Holder";
const ITEM: &str = "Item";
const LEVEL: &str = "LevelInfo";
const SEEN: &str = "SeenBase";
const BONE: &str = "SeenBone";
const COUNT: &str = "SeenCount";
const ATTACH: &str = "AttachToBone";
const DETACH: &str = "DetachFromBone";
const BASE: &str = "SetBase";

fn fixture(tag: &str) -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let actor = p.class(ACTOR, None);
    let base = p.property(actor, "Base", Ty::Object, 0);
    let bone = p.property(actor, "AttachmentBone", Ty::Name, 0);
    let attached = p.array_property(actor, "Attached", Ty::Object, 0);
    for field in ["Mesh", "Owner", "StaticMesh"] {
        p.property(actor, field, Ty::Object, 0);
    }
    for field in ["bBlockActors", "bCollideActors", "bBlockPlayers", "bWorldGeometry"] {
        p.property(actor, field, Ty::Bool, 0);
    }
    for field in ["DrawScale", "CollisionRadius", "CollisionHeight"] {
        p.property(actor, field, Ty::Float, 0);
    }
    p.property(actor, "DrawType", Ty::Byte, 0);
    p.property(actor, "DrawScale3D", Ty::Struct(vector), 0);
    let holder = p.class(HOLDER, Some(actor));
    let item = p.class(ITEM, Some(actor));
    let level = p.class(LEVEL, Some(actor));
    p.property(level, "NetMode", Ty::Byte, 0);
    let count = p.int_property(holder, COUNT, 0);
    let seen = p.property(holder, SEEN, Ty::Object, 0);
    for event in ["Attach", "Detach"] {
        p.probe(holder, probe_bit(event).unwrap());
        let f = p.function(holder, event, 0);
        let child = p.property(f, "Child", Ty::Object, CPF_PARM);
        p.script(f, Script::new().token(Token::Let).token(Token::InstanceVariable).object(count)
            .token(Token::DynArrayLength).token(Token::InstanceVariable).object(attached)
            .token(Token::Let).token(Token::InstanceVariable).object(seen)
            .token(Token::Context).token(Token::LocalVariable).object(child).word(5).byte(4)
            .token(Token::InstanceVariable).object(base).token(Token::Return).token(Token::Nothing));
    }
    let observed = p.property(item, BONE, Ty::Name, 0);
    let seen = p.property(item, SEEN, Ty::Object, 0);
    const CHANGE: &str = "BaseChange";
    p.probe(item, probe_bit(CHANGE).unwrap());
    let f = p.function(item, CHANGE, 0);
    p.script(f, Script::new().token(Token::Let).token(Token::InstanceVariable).object(observed)
        .token(Token::InstanceVariable).object(bone).token(Token::Let).token(Token::InstanceVariable).object(seen)
        .token(Token::InstanceVariable).object(base).token(Token::Return).token(Token::Nothing));
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

fn spawn(vm: &mut Vm<Arc<Loader>>, name: &str) -> ObjectId {
    let class = vm.find_class(PACKAGE, name).unwrap();
    vm.new_object(class, None)
}

#[test]
fn attachment_callbacks_observe_list_edits_before_the_base_and_bone_are_cleared() {
    let mut vm = fixture("attachment-events");
    let mesh = vm.stub(BODY, p2_assets::SKELETAL_MESH_CLASS);
    let bone = Value::Name(vm.intern("Hand"));
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        let [holder, item, other] = [HOLDER, ITEM, ACTOR].map(|name| spawn(&mut vm, name));
        let child = Value::Object(Some(item));
        let parent = Value::Object(Some(holder));
        let sibling = Value::Object(Some(other));
        assert!(vm.store.set(holder, Actor::Mesh, Value::Object(Some(mesh))));
        let mut args = [child.clone(), bone.clone()];
        assert_eq!(vm.call_native(ATTACH, Some(holder), &mut args).unwrap(), Some(Value::Bool(true)));
        assert_eq!(vm.store.get(holder, COUNT), Some(Value::Int(1)));
        assert_eq!(vm.store.get(holder, SEEN), Some(parent.clone()));
        assert_eq!(vm.store.get(item, SEEN), Some(parent.clone()));
        assert_eq!(vm.store.get(item, BONE), Some(bone.clone()));
        assert!(vm.store.set(holder, Actor::Attached, Value::Array(vec![child.clone(), sibling.clone(), child, Value::Object(None)])));
        assert!(vm.store.set(holder, SEEN, Value::Object(None)));
        assert!(vm.store.set(item, BONE, Value::Name(NameId::NONE)));
        assert_eq!(vm.call_native(DETACH, Some(holder), &mut args[..1]).unwrap(), Some(Value::Bool(true)));
        assert_eq!(vm.store.get(holder, COUNT), Some(Value::Int(2)));
        assert_eq!(vm.store.get(holder, SEEN), Some(parent));
        assert_eq!(vm.store.get(holder, Actor::Attached), Some(Value::Array(vec![sibling, Value::Object(None)])));
        assert_eq!(vm.store.get(item, SEEN), Some(Value::Object(None)));
        assert_eq!(vm.store.get(item, BONE), Some(bone.clone()));
        assert_eq!(vm.store.get(item, Actor::AttachmentBone), Some(Value::Name(NameId::NONE)));
    }
}

#[test]
fn attachment_rejects_an_empty_bone_even_without_decoded_bone_data() {
    let mut vm = fixture("attachment-empty");
    let [holder, item] = [HOLDER, ITEM].map(|name| spawn(&mut vm, name));
    let mesh = vm.stub(BODY, p2_assets::SKELETAL_MESH_CLASS);
    assert!(vm.store.set(holder, Actor::Mesh, Value::Object(Some(mesh))));
    let mut args = [Value::Object(Some(item)), Value::Name(NameId::NONE)];
    assert_eq!(vm.call_native(ATTACH, Some(holder), &mut args).unwrap(), Some(Value::Bool(false)));
    assert_eq!(vm.store.get(item, Actor::Base), Some(Value::Object(None)));
    assert_eq!(vm.store.get(holder, COUNT), Some(Value::Int(0)));
}

#[test]
fn attachment_bone_survives_client_set_base_but_not_explicit_detach() {
    let mut vm = fixture("attachment-client");
    let [level, holder, item, world] = [LEVEL, HOLDER, ITEM, ACTOR].map(|name| spawn(&mut vm, name));
    vm.level = Some(level);
    let mesh = vm.stub(BODY, p2_assets::SKELETAL_MESH_CLASS);
    assert!(vm.store.set(holder, Actor::Mesh, Value::Object(Some(mesh))));
    assert!(vm.store.set(world, Actor::bWorldGeometry, Value::Bool(true)));
    let bone = Value::Name(vm.intern("Grip"));
    for mode in [ENetMode::Client, ENetMode::Standalone, ENetMode::ListenServer] {
        assert!(vm.store.set(level, LevelInfo::NetMode, Value::Byte(mode as u8)));
        let mut args = [Value::Object(Some(item)), bone.clone()];
        for base in [None, Some(world)] {
            assert_eq!(vm.call_native(ATTACH, Some(holder), &mut args).unwrap(), Some(Value::Bool(true)));
            vm.call_native(BASE, Some(item), &mut [Value::Object(base)]).unwrap();
            let expected = if mode == ENetMode::Client { bone.clone() } else { Value::Name(NameId::NONE) };
            assert_eq!(vm.store.get(item, Actor::AttachmentBone), Some(expected));
            assert_eq!(vm.store.get(item, Actor::Base), Some(Value::Object(base)));
            assert_eq!(vm.call_native(DETACH, Some(holder), &mut args[..1]).unwrap(), Some(Value::Bool(true)));
            assert_eq!(vm.store.get(item, Actor::AttachmentBone), Some(Value::Name(NameId::NONE)));
        }
    }
}

#[test]
fn placement_setters_only_return_a_value_for_collision_size() {
    let mut vm = fixture("placement-returns");
    let [item, holder] = [ACTOR, ACTOR].map(|name| spawn(&mut vm, name));
    let parent = Value::Object(Some(holder));
    let mesh = Value::Object(Some(vm.stub("Fixture.Prop", crate::bones::STATIC_MESH)));
    let scale = Vector::new(2.0, 3.0, 4.0);
    for (name, value) in [
        (BASE, parent.clone()), ("SetOwner", parent.clone()), ("SetCollision", Value::Bool(true)),
        ("SetDrawScale", Value::Float(1.5)), ("SetDrawScale3D", Value::Vector(scale)),
        ("SetStaticMesh", mesh.clone()), ("SetDrawType", Value::Byte(2)),
    ] {
        assert_eq!(vm.call_native(name, Some(item), &mut [value]).unwrap(), None, "{name}");
    }
    assert_eq!(vm.store.get(item, Actor::Base), Some(parent.clone()));
    assert_eq!(vm.store.get(item, Actor::Owner), Some(parent));
    assert_eq!(vm.store.get(item, Actor::bCollideActors), Some(Value::Bool(true)));
    assert_eq!(vm.store.get(item, Actor::DrawScale), Some(Value::Float(1.5)));
    assert_eq!(vm.store.vector(item, Actor::DrawScale3D), scale);
    assert_eq!(vm.store.get(item, Actor::StaticMesh), Some(mesh));
    assert_eq!(vm.store.get(item, Actor::DrawType), Some(Value::Byte(2)));
    let mut args = [Value::Float(6.0), Value::Float(7.0)];
    assert_eq!(vm.call_native("SetCollisionSize", Some(item), &mut args).unwrap(), Some(Value::Bool(true)));
    assert_eq!(vm.store.collision_size(item), (6.0, 7.0));
}

#[test]
#[ignore = "opt-in CPU timing"]
#[expect(clippy::print_stdout, reason = "Report the opt-in benchmark")]
fn measure_attachment_edits() {
    let mut vm = fixture("attachment-timing");
    let [item, left, right] = [(); 3].map(|()| spawn(&mut vm, ACTOR));
    let others = (0..16).map(|_| Value::Object(Some(spawn(&mut vm, ACTOR)))).collect::<Vec<_>>();
    for parent in [left, right] {
        assert!(vm.store.set(parent, Actor::Attached, Value::Array(others.clone())));
    }
    let mut batch = || {
        for _ in 0..500 {
            for parent in [left, right] {
                vm.call_native(BASE, Some(item), &mut [Value::Object(Some(parent))]).unwrap();
            }
        }
        assert_eq!(vm.store.array_words(left, Actor::Attached).unwrap().len(), 16);
        assert_eq!(vm.store.objects_of(right, Actor::Attached).last(), Some(Some(item)));
    };
    batch();
    let mut samples = [0; 51];
    let mut allocations = 0;
    for sample in &mut samples {
        allocations += allocation_counter::measure(|| {
            let start = std::time::Instant::now();
            batch();
            *sample = start.elapsed().as_nanos() / 1000;
        }).count_total;
    }
    samples.sort_unstable();
    println!("SetBase median {} ns, p95 {} ns, {} allocations / 51000", samples[25], samples[48], allocations);
}
