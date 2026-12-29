use super::*;

fn statement(expr: Expr) -> Statement {
    Statement { offset: 0, expr }
}

#[test]
fn one_closure_per_statement_and_shared_tables() {
    let statements = [
        statement(Expr::Let { target: Box::new(Expr::LocalVariable(1)), value: Box::new(Expr::IntOne) }),
        statement(Expr::JumpIfNot { target: 0, condition: Box::new(Expr::True) }),
        statement(Expr::Switch { size: 4, value: Box::new(Expr::IntZero) }),
        statement(Expr::Return(Box::new(Expr::Nothing))),
    ];
    let code = Code::<&crate::Loader>::of(&statements);
    assert_eq!(code.statements.len(), statements.len());
    assert_eq!(code.exprs.len(), 3);
    assert_eq!(code.places.len(), 1);
}

#[test]
fn case_compiles_its_value_and_default_none() {
    let statements = [
        statement(Expr::Case { next: 8, value: Some(Box::new(Expr::IntOne)) }),
        statement(Expr::Case { next: 0xFFFF, value: None }),
    ];
    let code = Code::<&crate::Loader>::of(&statements);
    assert_eq!(code.statements.len(), 2);
    assert_eq!(code.exprs.len(), 1);
}

#[test]
fn casts_compile_their_value() {
    let mut code = Code::<&crate::Loader>::of(&[]);
    code.expr(&Expr::DynamicCast { class: 3, value: Box::new(Expr::SelfObject) });
    code.expr(&Expr::Linked { link: 0, expr: Box::new(Expr::MetaCast { class: 3, value: Box::new(Expr::NoObject) }) });
    code.expr(&Expr::PrimitiveCast { kind: 0x39, value: Box::new(Expr::IntOne) });
    assert_eq!(code.exprs.len(), 6, "three casts and their three values");
}

#[test]
fn script_calls_compile_values_and_variable_places() {
    let call = Expr::Call {
        callee: Callee::Virtual(5),
        args: vec![Expr::LocalVariable(0), Expr::Nothing, Expr::IntOne],
    };
    let mut code = Code::<&crate::Loader>::of(&[]);
    code.expr(&Expr::Linked { link: 0, expr: Box::new(call) });
    assert_eq!(code.exprs.len(), 3);
    assert_eq!(code.places.len(), 2);
}

#[test]
fn logical_operators_and_delegates_compile_their_operands() {
    let and = Expr::Call {
        callee: Callee::Final(7),
        args: vec![Expr::True, Expr::Skip { size: 1, value: Box::new(Expr::False) }],
    };
    let delegate = Expr::Call { callee: Callee::Delegate { property: 1, name: 2 }, args: vec![Expr::IntOne] };
    let mut code = Code::<&crate::Loader>::of(&[]);
    code.expr(&Expr::Linked { link: 0, expr: Box::new(and) });
    code.expr(&delegate);
    assert_eq!(code.exprs.len(), 5);
    assert!(code.places.is_empty());
}

#[test]
fn wrappers_compile_to_their_inner_node() {
    let mut code = Code::<&crate::Loader>::of(&[]);
    let inner = code.expr(&Expr::BoolVariable(Box::new(Expr::IntOne)));
    assert_eq!(inner, 0);
    assert_eq!(code.exprs.len(), 1);
}

#[test]
fn delegate_bytecode_binds_rebinds_and_clears_a_deleted_listener() {
    use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    package.property(class, "bDeleteMe", PropertyType::Bool, 0);
    let fallback = package.function(class, "OnPick", 0);
    package.script(fallback, Script::new().token(Token::Return).token(Token::IntZero));
    let callback = package.function(class, "Pick", 0);
    let value = package.int_property(class, "Number", 0);
    package.script(callback, Script::new().token(Token::Return).token(Token::InstanceVariable).object(value));
    let delegate = package.delegate_property(class, "Listener", fallback);
    let invoke = package.function(class, "Invoke", 0);
    let name = package.name("OnPick") as i32;
    package.script(invoke, Script::new().token(Token::Return).token(Token::DelegateFunction).object(delegate).object(name).token(Token::EndFunctionParms));
    let bind = package.function(class, "Bind", 0);
    let pick = package.name("Pick") as i32;
    package.script(bind, Script::new().token(Token::LetDelegate).token(Token::InstanceVariable).object(delegate).token(Token::DelegateProperty).object(pick));
    let dir = package.write_to_temp("delegate-dispatch").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Thing").unwrap();
    let owner = vm.new_object(class, None);
    let listener = vm.new_object(class, None);
    let bind = vm.find_function(class, "Bind").unwrap().unwrap();
    let invoke = vm.find_function(class, "Invoke").unwrap().unwrap();
    assert!(vm.store.set(owner, "Number", Value::Int(7)));
    assert!(vm.store.set(listener, "Number", Value::Int(42)));
    assert_eq!(vm.call(&invoke, Some(owner), class, []).unwrap(), Some(Value::Int(0)));
    vm.call(&bind, Some(owner), class, []).unwrap();
    assert_eq!(vm.call(&invoke, Some(owner), class, []).unwrap(), Some(Value::Int(7)));
    let function = vm.intern("Pick");
    assert!(vm.store.set(owner, "Listener", Value::Delegate { object: Some(listener), function }));
    assert_eq!(vm.call(&invoke, Some(owner), class, []).unwrap(), Some(Value::Int(42)));
    assert!(vm.store.set(listener, "bDeleteMe", Value::Bool(true)));
    assert_eq!(vm.call(&invoke, Some(owner), class, []).unwrap(), Some(Value::Int(0)));
    assert_eq!(vm.store.get(owner, "Listener"), Some(Value::Delegate { object: None, function: crate::NameId::NONE }));
}

#[test]
fn an_object_literal_answers_as_the_constant_map_and_asks_it_again_after_travel() {
    use p2_test_package::{PackageBuilder, Script, token::Token};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Thing", None);
    let pick = package.function(class, "Pick", 0);
    package.script(pick, Script::new().token(Token::Return).token(Token::ObjectConst).object(class));
    let dir = package.write_to_temp("object-literal").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Thing").unwrap();
    let thing = vm.new_object(class, None);
    let function = vm.find_function(class, "Pick").unwrap().unwrap();
    let first = vm.call(&function, Some(thing), class, []).unwrap();
    let key = *vm.script.lookups.object_consts.keys().next().unwrap();
    assert_eq!(first, Some(Value::Object(Some(vm.script.lookups.object_consts[&key]))));
    assert_eq!(vm.call(&function, Some(thing), class, []).unwrap(), first);

    vm.script.lookups.object_consts.clear();
    vm.script.lookups.object_const_generation += 1;
    vm.script.lookups.object_consts.insert(key, thing);
    assert_eq!(vm.call(&function, Some(thing), class, []).unwrap(), Some(Value::Object(Some(thing))));
}

#[test]
fn native_calls_compile_their_operands_linked_or_not() {
    let call = Expr::Call { callee: Callee::Native(0x90), args: vec![Expr::IntOne, Expr::IntZero] };
    let mut code = Code::<&crate::Loader>::of(&[]);
    code.expr(&call);
    assert_eq!(code.exprs.len(), 3);
    code.expr(&Expr::Linked { link: 0, expr: Box::new(call) });
    assert_eq!(code.exprs.len(), 6);
}
