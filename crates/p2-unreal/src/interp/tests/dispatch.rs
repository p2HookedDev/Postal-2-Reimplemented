use super::*;
use crate::FunctionProfiling::{Off, On};

const PACKAGE: &str = "Fixture";
const OWNER: &str = "Thing";
const BASE: &str = "Actor";
const CHILD: &str = "ModActor";
const GRANDCHILD: &str = "Derived";
const INHERITS: &str = "Inherited";
const RECEIVER: &str = "Receiver";
const PICK: &str = "Pick";
const ACTIVE: &str = "Active";
const NESTED: &str = "Alert";
const VIRTUAL: &str = "ByName";
const GLOBAL: &str = "ByClass";
const FINAL: &str = "ByReference";
const LISTENER: &str = "Listener";
const FALLBACK: &str = "OnPick";
const INVOKE: &str = "Invoke";
const DELETED: &str = "bDeleteMe";
const NEXT: &str = "NextMap";
const INSTANCE: &str = "Instance";
const READ: &str = "Read";
const NUMBER: &str = "Number";

type TestVm = Vm<Arc<Loader>>;

#[test]
fn native_and_event_lookups_keep_each_owner_and_numbered_slot() {
    use crate::native::FUNCTIONS;
    use crate::native_id::Native;
    let dir = crate::test_dir::TestDir::new("declaration-lookup");
    let mut packages = std::collections::BTreeMap::new();
    let mut classes = std::collections::BTreeMap::new();
    for row in FUNCTIONS {
        let package = packages.entry(row.package).or_insert_with(|| PackageBuilder::new(row.package));
        let owner = *classes.entry((row.package, row.class)).or_insert_with(|| package.class(row.class, None));
        let function = if row.index == 0 {
            package.function(owner, row.name, row.flags & (FUNC_NATIVE | p2_script::flags::FUNC_EVENT))
        } else {
            package.native_function(owner, row.name, row.index)
        };
        for i in 0..row.params {
            package.int_property(function, &format!("Arg{i}"), CPF_PARM);
        }
    }
    for (name, package) in packages {
        std::fs::write(dir.join(format!("{name}.u")), package.bytes()).unwrap();
    }
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(&loader);
    for row in FUNCTIONS {
        let owner = vm.find_class(row.package, row.class).unwrap();
        let found = vm.find_function(owner, &row.name.to_ascii_lowercase()).unwrap().unwrap();
        let label = format!("{}.{}.{}", row.package, row.class, row.name);
        assert_eq!(found.params.len(), usize::from(row.params), "{label}");
        assert_eq!(found.native, row.index, "{label}");
        let expected = if is_native_declaration(row.index, row.flags) { Native::of(row.class, row.name) } else { None };
        assert_eq!(found.native_id, expected, "{label}");
        if row.index != 0 {
            let (package, export) = vm.native_function(row.index).unwrap();
            assert!(Arc::ptr_eq(&found, &vm.load_function(package, export).unwrap()), "{label}");
        }
    }
    assert!(vm.native_function(0).is_none());
}

fn answer(p: &mut PackageBuilder, owner: i32, name: &str, parent: i32, value: i32) -> i32 {
    let f = p.override_function(owner, name, 0, parent);
    p.script(f, Script::new().token(Token::Return).token(Token::IntConst).int(value));
    f
}

fn hierarchy() -> PackageBuilder {
    let mut p = PackageBuilder::new(PACKAGE);
    let owner = p.class(OWNER, None);
    let receiver = p.property(owner, RECEIVER, PropertyType::Object, 0);
    let base = p.class(BASE, None);
    p.property(base, DELETED, PropertyType::Bool, 0);
    let number = p.int_property(base, NUMBER, 0);
    let pick = answer(&mut p, base, PICK, 0, 10);
    let active = p.state(base, ACTIVE);
    answer(&mut p, active, PICK, pick, 30);
    let child = p.class(CHILD, Some(base));
    answer(&mut p, child, PICK, pick, 20);
    p.derived_state(child, NESTED, active);
    p.class(GRANDCHILD, Some(child));
    p.class(INHERITS, Some(base));
    let name = p.name(PICK) as i32;
    for (entry, token, operand) in [
        (VIRTUAL, Token::VirtualFunction, name),
        (GLOBAL, Token::GlobalFunction, name),
        (FINAL, Token::FinalFunction, pick),
    ] {
        let f = p.function(owner, entry, 0);
        p.script(f, Script::new().token(Token::Return).token(Token::Context).token(Token::InstanceVariable)
            .object(receiver).word(6).byte(4).token(token).object(operand).token(Token::EndFunctionParms));
    }
    let fallback = answer(&mut p, owner, FALLBACK, 0, -1);
    let listener = p.delegate_property(owner, LISTENER, fallback);
    let invoke = p.function(owner, INVOKE, 0);
    let name = p.name(FALLBACK) as i32;
    p.script(invoke, Script::new().token(Token::Return).token(Token::DelegateFunction)
        .object(listener).object(name).token(Token::EndFunctionParms));
    let read = p.function(base, READ, 0);
    p.script(read, Script::new().token(Token::Return).token(Token::InstanceVariable).object(number));
    p
}

fn result(vm: &mut TestVm, owner: ObjectId, class: ClassId, name: &str) -> Value {
    let f = vm.find_function(class, name).unwrap().unwrap();
    vm.call(&f, Some(owner), class, []).unwrap().unwrap()
}

#[test]
fn one_site_alternates_classes_and_states_beyond_the_four_cached_targets() {
    let (mut vm, class, owner) = fixture(hierarchy(), "dispatch-matrix");
    let [base, child, derived, inherited] = [BASE, CHILD, GRANDCHILD, INHERITS].map(|name| {
        let ty = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(ty, None)
    });
    let active = vm.intern(ACTIVE);
    let nested = vm.intern(NESTED);
    let off = NameId::NONE;
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (target, state, by_name, by_class) in [
            (base, off, 10, 10), (child, off, 20, 20), (derived, off, 20, 20), (inherited, off, 10, 10),
            (child, nested, 30, 20), (base, active, 30, 10), (derived, nested, 30, 20),
            (base, off, 10, 10), (child, off, 20, 20), (derived, active, 30, 20),
        ] {
            vm.goto_state(target, state, off).unwrap();
            assert!(vm.store.set(owner, RECEIVER, Object(Some(target))));
            for _ in 0..2 {
                assert_eq!(result(&mut vm, owner, class, VIRTUAL), Int(by_name));
                assert_eq!(result(&mut vm, owner, class, GLOBAL), Int(by_class));
                assert_eq!(result(&mut vm, owner, class, FINAL), Int(10));
            }
        }
    }
}

#[test]
fn replacing_an_overlay_invalidates_warm_inherited_calls_but_preserves_super_and_state() {
    let mut p = hierarchy();
    let layers = [("FirstLayer", 50), ("SecondLayer", 60)];
    for (name, value) in layers {
        let layer = p.class(name, None);
        answer(&mut p, layer, PICK, 0, value);
    }
    let (mut vm, class, owner) = fixture(p, "dispatch-overlay");
    let ty = vm.find_class(PACKAGE, INHERITS).unwrap();
    let target = vm.new_object(ty, None);
    let active = vm.intern(ACTIVE);
    assert!(vm.store.set(owner, RECEIVER, Object(Some(target))));
    let binding = Value::Delegate { object: Some(target), function: vm.intern(PICK) };
    assert!(vm.store.set(owner, LISTENER, binding));
    for name in [VIRTUAL, GLOBAL, INVOKE, FINAL] {
        assert_eq!(result(&mut vm, owner, class, name), Int(10));
    }
    for (layer, value) in layers {
        assert!(vm.overlay_function((PACKAGE, BASE, PICK), (PACKAGE, layer, PICK)));
        for state in [NameId::NONE, active, NameId::NONE] {
            vm.goto_state(target, state, NameId::NONE).unwrap();
            let expected = if state == active { 30 } else { value };
            assert_eq!(result(&mut vm, owner, class, VIRTUAL), Int(expected));
            assert_eq!(result(&mut vm, owner, class, GLOBAL), Int(value));
            assert_eq!(result(&mut vm, owner, class, INVOKE), Int(expected));
            assert_eq!(result(&mut vm, owner, class, FINAL), Int(10));
        }
    }
}

#[test]
fn travel_unbinds_a_stateful_actor_and_rebinding_uses_the_new_instance() {
    let (mut vm, class, owner) = fixture(hierarchy(), "dispatch-travel");
    let child = vm.find_class(PACKAGE, CHILD).unwrap();
    let active = vm.intern(ACTIVE);
    let pick = vm.intern(PICK);
    let read = vm.intern(READ);
    for (mode, number) in [(Off, 17), (On, 42)] {
        vm.profile_functions(mode);
        let target = vm.new_object(child, Some(INSTANCE));
        assert!(vm.store.set(target, NUMBER, Int(number)));
        assert!(vm.store.set(owner, RECEIVER, Object(Some(target))));
        assert_eq!(result(&mut vm, owner, class, VIRTUAL), Int(20));
        assert_eq!(result(&mut vm, owner, class, INVOKE), Int(-1));
        for (function, state, expected) in [(read, NameId::NONE, number), (pick, NameId::NONE, 20), (pick, active, 30)] {
            vm.goto_state(target, state, NameId::NONE).unwrap();
            assert!(vm.store.set(owner, LISTENER, Value::Delegate { object: Some(target), function }));
            assert_eq!(result(&mut vm, owner, class, INVOKE), Int(expected));
        }
        assert_eq!(result(&mut vm, owner, class, VIRTUAL), Int(30));
        vm.leave_level(NEXT).unwrap();
        vm.set_loader(Arc::new((*vm.loader).clone()));
        assert!(vm.store.is_deleted(target));
        assert_eq!(vm.state_name(target), NameId::NONE);
        assert_eq!(vm.store.get(owner, RECEIVER), Some(Object(None)));
        assert_eq!(vm.store.get(owner, LISTENER), Some(Value::Delegate { object: None, function: NameId::NONE }));
        assert_eq!(result(&mut vm, owner, class, VIRTUAL), Int(0));
        assert_eq!(result(&mut vm, owner, class, INVOKE), Int(-1));
    }
}

#[test]
fn a_warm_object_literal_refreshes_after_leaving_its_map() {
    let mut p = PackageBuilder::new(PACKAGE);
    let owner_class = p.class(OWNER, None);
    let actor = p.class(BASE, None);
    p.property(actor, DELETED, PropertyType::Bool, 0);
    let placed = p.object(actor, INSTANCE);
    let f = p.function(owner_class, PICK, 0);
    p.script(f, Script::new().token(Token::Return).token(Token::ObjectConst).object(placed));
    let (mut vm, class, owner) = fixture(p, "dispatch-literal");
    let package = vm.store.class(class).package;
    vm.level_url.map = PACKAGE.into();
    let old = vm.load_object(package, placed as usize - 1).unwrap();
    assert_eq!(result(&mut vm, owner, class, PICK), Object(Some(old)));
    assert_eq!(result(&mut vm, owner, class, PICK), Object(Some(old)));
    vm.leave_level(NEXT).unwrap();
    vm.set_loader(Arc::new((*vm.loader).clone()));
    let new = vm.load_object(package, placed as usize - 1).unwrap();
    assert_ne!(old, new);
    assert_eq!(result(&mut vm, owner, class, PICK), Object(Some(new)));
}

#[test]
fn rebinding_in_an_argument_affects_the_next_delegate_call() {
    const INPUT: &str = "Input";
    let mut p = PackageBuilder::new(PACKAGE);
    let owner = p.class(OWNER, None);
    let receiver = p.property(owner, RECEIVER, PropertyType::Object, 0);
    let number = p.int_property(owner, NUMBER, 0);
    let fallback = answer(&mut p, owner, FALLBACK, 0, -1);
    p.int_property(fallback, INPUT, CPF_PARM);
    let pick = p.function(owner, PICK, 0);
    p.int_property(pick, INPUT, CPF_PARM);
    p.script(pick, Script::new().token(Token::Return).token(Token::InstanceVariable).object(number));
    let listener = p.delegate_property(owner, LISTENER, fallback);
    let bind = p.function(owner, "Bind", 0);
    let callback = p.name(PICK) as i32;
    p.script(bind, Script::new().token(Token::LetDelegate).token(Token::InstanceVariable).object(listener)
        .token(Token::Context).token(Token::InstanceVariable).object(receiver).word(5).byte(8)
        .token(Token::DelegateProperty).object(callback).token(Token::Return).token(Token::IntOne));
    let invoke = p.function(owner, INVOKE, 0);
    let name = p.name(FALLBACK) as i32;
    p.script(invoke, Script::new().token(Token::Return).token(Token::DelegateFunction).object(listener).object(name)
        .token(Token::FinalFunction).object(bind).token(Token::EndFunctionParms).token(Token::EndFunctionParms));
    let (mut vm, class, owner) = fixture(p, "delegate-argument");
    let first = vm.new_object(class, None);
    let second = vm.new_object(class, None);
    assert!(vm.store.set(first, NUMBER, Int(17)));
    assert!(vm.store.set(second, NUMBER, Int(42)));
    let pick = vm.intern(PICK);
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (next, answer) in [(Some(first), -1), (Some(second), 17), (None, 42), (None, -1)] {
            assert!(vm.store.set(owner, RECEIVER, Object(next)));
            assert_eq!(result(&mut vm, owner, class, INVOKE), Int(answer));
            let function = if next.is_some() { pick } else { NameId::NONE };
            assert_eq!(vm.store.get(owner, LISTENER), Some(Value::Delegate { object: next, function }));
        }
    }
}
