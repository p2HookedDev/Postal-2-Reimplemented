use p2_script::flags::{CPF_OUT_PARM, CPF_PARM, CPF_RETURN_PARM, FUNC_NATIVE, FUNC_SINGULAR};
use p2_test_package::{PackageBuilder, PropertyType};
use crate::{Value, Vm};

#[test]
fn missing_native_reports_each_declaration_once_and_counts_every_call() {
    let mut package = PackageBuilder::new("Fixture");
    for name in ["First", "Second"] {
        let class = package.class(name, None);
        package.function(class, "Missing", FUNC_NATIVE);
    }
    let dir = package.write_to_temp("missing-native").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    for name in ["First", "Second"] {
        let class = vm.find_class("Fixture", name).unwrap();
        let function = vm.find_function(class, "Missing").unwrap().unwrap();
        let object = vm.new_object(class, None);
        for _ in 0..2 {
            assert_eq!(vm.call(&function, Some(object), class, []).unwrap(), None);
        }
        let expected = format!("unresolved native Fixture.{name}.Missing");
        assert_eq!(vm.diagnostics.log.iter().filter(|line| line.contains(&expected)).count(), 1);
    }
    assert_eq!(vm.diagnostics.missing_natives["Missing"], 4);
}

#[test]
fn singular_never_blocks_a_native() {
    let mut package = PackageBuilder::new("Fixture");
    let thing = package.class("Thing", None);
    let min = package.function(thing, "Min", FUNC_NATIVE | FUNC_SINGULAR);
    for name in ["A", "B"] {
        package.property(min, name, PropertyType::Int, CPF_PARM);
    }
    package.property(min, "ReturnValue", PropertyType::Int, CPF_PARM | CPF_OUT_PARM | CPF_RETURN_PARM);
    let dir = package.write_to_temp("singular-native").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", "Thing").unwrap();
    let object = vm.new_object(class, None);
    let min = vm.find_function(class, "Min").unwrap().unwrap();
    vm.script.in_singular.insert(object);
    assert_eq!(vm.call(&min, Some(object), class, [Value::Int(3), Value::Int(5)]).unwrap(), Some(Value::Int(3)));
}
