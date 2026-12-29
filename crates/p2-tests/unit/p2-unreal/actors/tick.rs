use super::*;

#[test]
fn autonomous_physics_truncates_acceleration_to_tenths() {
    let rounded = quantized_acceleration([12.345, -0.07, -99.99].into());
    assert_eq!([rounded[0], rounded[1], rounded[2]], [123.0 * ACCELERATION_STEP, 0.0, -999.0 * ACCELERATION_STEP]);
}

#[test]
fn autonomous_physics_without_physics_leaves_the_touch_queue() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let class = package.class("Actor", None);
    package.property(class, "Physics", PropertyType::Byte, 0);
    package.property(class, "Acceleration", PropertyType::Struct(vector), 0);
    package.property(class, "PendingTouch", PropertyType::Object, 0);
    let dir = package.write_to_temp("autonomous-no-physics").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [actor, waiting] = [(); 2].map(|()| vm.new_object(class, None));
    vm.store.set(actor, classes::Actor::Acceleration, Value::Vector([12.345, 0.0, 0.0].into()));
    vm.store.set(actor, classes::Actor::PendingTouch, Value::Object(Some(waiting)));
    vm.autonomous_physics(actor, 0.1).unwrap();
    assert_eq!(vm.store.read_or(actor, classes::Actor::PendingTouch, None), Some(waiting));
    assert_eq!(vm.store.vector(actor, classes::Actor::Acceleration)[0], 123.0 * ACCELERATION_STEP);
}

#[test]
fn a_pawn_that_fell_out_of_the_world_gives_no_pending_touch() {
    use p2_test_package::token::Token;
    use p2_test_package::{PackageBuilder, PropertyType, Script};
    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let actor = package.class("Actor", None);
    package.property(actor, "Location", PropertyType::Struct(vector), 0);
    package.property(actor, "Physics", PropertyType::Byte, 0);
    let deleted = package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
    package.property(actor, "PendingTouch", PropertyType::Object, 0);
    let touched = package.int_property(actor, "Touched", 0);
    let post_touch = package.function(actor, "PostTouch", 0);
    package.script(post_touch, Script::new().token(Token::Let).token(Token::InstanceVariable).object(touched).token(Token::IntConst).int(1).token(Token::Return).token(Token::Nothing));
    let pawn = package.class("Pawn", Some(actor));
    package.property(pawn, "Controller", PropertyType::Object, 0);
    let fell = package.function(pawn, "FellOutOfWorld", 0);
    package.script(fell, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(deleted).token(Token::True).token(Token::Return).token(Token::Nothing));
    let level = package.class("LevelInfo", Some(actor));
    package.property(level, "KillZ", PropertyType::Float, 0);
    let dir = package.write_to_temp("fell-out-post-touch").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [actor, pawn, level] = ["Actor", "Pawn", "LevelInfo"].map(|name| vm.find_class("Fixture", name).unwrap());
    let (toucher, faller, level) = (vm.new_object(actor, None), vm.new_object(pawn, None), vm.new_object(level, None));
    vm.store.set(level, classes::ZoneInfo::KillZ, Value::Float(-50.0));
    vm.level = Some(level);
    vm.store.set(faller, classes::Pawn::Controller, Value::Object(Some(toucher)));
    vm.store.set(faller, classes::Actor::Physics, Value::Byte(EPhysics::Walking as u8));
    vm.store.set(faller, classes::Actor::Location, Value::Vector([0.0, 0.0, -100.0].into()));
    vm.store.set(faller, classes::Actor::PendingTouch, Value::Object(Some(toucher)));
    vm.autonomous_physics(faller, 0.1).unwrap();
    assert!(vm.store.is_deleted(faller));
    assert_eq!(vm.store.get(toucher, "Touched"), Some(Value::Int(0)));
}

#[test]
fn timer_keeps_only_the_part_of_a_period_after_a_hitch() {
    assert!((timer_left(0.43, 0.1) - 0.03).abs() < 1e-5);
    assert!((timer_left(0.125, 0.1) - 0.025).abs() < 1e-5);
    assert!(timer_left(0.5, 0.5).abs() < 1e-6);
}
