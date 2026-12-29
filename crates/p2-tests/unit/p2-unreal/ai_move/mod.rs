use super::*;

mod jump;

#[test]
fn every_pending_latent_answers_with_its_number() {
    let actions = [
        (Latent::Move(LatentMove::MoveToward), 503),
        (Latent::Animation((), 0), 385),
        (Latent::Interpolation(()), 302),
        (Latent::Sleep(1.5), 384),
        (Latent::Sleep(0.0), 384),
        (Latent::Idle, 0),
    ];
    for (action, number) in actions {
        assert_eq!(action.number(), number);
    }
}

fn fixture(name: &str, build: impl FnOnce(&mut p2_test_package::PackageBuilder, i32)) -> Vm<std::sync::Arc<p2_package::Loader>> {
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, p2_test_package::PropertyType::Float, 0);
    }
    build(&mut package, vector);
    let dir = package.write_to_temp(name).unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(std::sync::Arc::new(loader))
}

#[test]
fn a_move_issued_while_waiting_for_a_mover_gets_two_more_seconds() {
    use p2_test_package::PropertyType;
    let mut vm = fixture("move-timer-mover", |package, _| {
        let actor = package.class("Actor", None);
        let pawn = package.class("Pawn", Some(actor));
        package.property(pawn, "DesiredSpeed", PropertyType::Float, 0);
        let controller = package.class("Controller", Some(actor));
        package.property(controller, "MoveTimer", PropertyType::Float, 0);
        package.property(controller, "bPreparingMove", PropertyType::Bool, 0);
        package.property(controller, "PendingMover", PropertyType::Object, 0);
    });
    let pawn = vm.find_class("Fixture", "Pawn").unwrap();
    let controller = vm.find_class("Fixture", "Controller").unwrap();
    let (pawn, controller) = (vm.new_object(pawn, None), vm.new_object(controller, None));
    let timer = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>| {
        vm.set_move_timer(pawn, controller, 500.0);
        vm.store.read_or(controller, classes::Controller::MoveTimer, 0.0)
    };
    assert_eq!(timer(&mut vm), 0.5);
    vm.store.set(controller, classes::Controller::bPreparingMove, Value::Bool(true));
    assert_eq!(timer(&mut vm), 0.5);
    vm.store.set(controller, classes::Controller::PendingMover, Value::Object(Some(pawn)));
    assert_eq!(timer(&mut vm), 2.5);
}

#[test]
fn a_ladder_is_reached_only_along_the_ladder_the_pawn_climbs() {
    use p2_test_package::PropertyType;
    let mut vm = fixture("ladder-reached", |package, vector| {
        let actor = package.class("Actor", None);
        package.property(actor, "Location", PropertyType::Struct(vector), 0);
        for name in ["CollisionRadius", "CollisionHeight"] {
            package.property(actor, name, PropertyType::Float, 0);
        }
        let navigation_point = package.class("NavigationPoint", Some(actor));
        package.class("Ladder", Some(navigation_point));
        let pawn = package.class("Pawn", Some(actor));
        package.property(pawn, "OnLadder", PropertyType::Object, 0);
        let volume = package.class("LadderVolume", Some(actor));
        package.property(volume, "ClimbDir", PropertyType::Struct(vector), 0);
    });
    let [pawn, ladder, volume] = ["Pawn", "Ladder", "LadderVolume"].map(|name| vm.find_class("Fixture", name).unwrap());
    let [pawn, ladder, volume] = [pawn, ladder, volume].map(|class| vm.new_object(class, None));
    vm.store.set(pawn, classes::Actor::CollisionHeight, Value::Float(40.0));
    assert!(!vm.reached_destination(pawn, Vector::ZERO, Vector::new(0.0, 0.0, 10.0), Some(ladder)));
    vm.store.set(pawn, classes::Pawn::OnLadder, Value::Object(Some(volume)));
    vm.store.set(volume, classes::LadderVolume::ClimbDir, Value::Vector(Vector::new(0.0, 0.0, 1.0)));
    assert!(vm.reached_destination(pawn, Vector::ZERO, Vector::new(500.0, 0.0, 30.0), Some(ladder)));
    assert!(!vm.reached_destination(pawn, Vector::ZERO, Vector::new(0.0, 0.0, 40.0), Some(ladder)));
}

#[test]
fn walking_levels_the_possession_focal_pitch_except_toward_a_pawn() {
    use crate::classes::{Actor, Controller, Pawn};
    use p2_math::Rotator;
    use p2_test_package::PropertyType;
    let mut vm = fixture("possession-focal-pitch", |package, vector| {
        let rotator = package.struct_type("Rotator");
        for member in ["Pitch", "Yaw", "Roll"] {
            package.property(rotator, member, PropertyType::Int, 0);
        }
        let actor = package.class("Actor", None);
        package.property(actor, Actor::Location.declared().name, PropertyType::Struct(vector), 0);
        for field in [Actor::Rotation, Actor::DesiredRotation] {
            package.property(actor, field.declared().name, PropertyType::Struct(rotator), 0);
        }
        package.property(actor, Actor::Physics.declared().name, PropertyType::Byte, 0);
        package.property(actor, Actor::bRotateToDesired.declared().name, PropertyType::Bool, 0);
        let pawn = package.class("Pawn", Some(actor));
        package.property(pawn, Pawn::Controller.declared().name, PropertyType::Object, 0);
        let controller = package.class("Controller", Some(actor));
        package.property(controller, Controller::FocalPoint.declared().name, PropertyType::Struct(vector), 0);
        for field in [Controller::Pawn, Controller::Focus, Controller::MoveTarget] {
            package.property(controller, field.declared().name, PropertyType::Object, 0);
        }
    });
    let [pawn, other_pawn, other_actor, controller] = ["Pawn", "Pawn", "Actor", "Controller"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    assert!(vm.store.set(pawn, Pawn::Controller, Value::Object(Some(controller))));
    assert!(vm.store.set(pawn, Actor::bRotateToDesired, Value::Bool(true)));
    assert!(vm.store.set(controller, Controller::Pawn, Value::Object(Some(pawn))));
    assert!(vm.store.set(controller, Controller::Focus, Value::Object(None)));

    let start = Vector::new(0.0, 0.0, -1664.0);
    let yaws = [(0, 0), (32768, 32767), (48888, 48889), (15872, 15871), (16152, 16151), (45716, 45717)];
    let drops = [(3.09, 62), (3.42, 69), (3.60, 73), (22.34, 454), (22.15, 450)];
    for ((yaw, desired_yaw), (drop, pitch)) in yaws.into_iter().flat_map(|yaw| drops.map(|drop| (yaw, drop))) {
        let rotation = Rotator::new(0, yaw, 0);
        let focal_point = start + crate::operators::axes(rotation)[0] * 512.0;
        let lowered = start - Vector::new(0.0, 0.0, drop);
        assert!(vm.store.set(pawn, Actor::Rotation, Value::Rotator(rotation)));
        assert!(vm.store.set(pawn, Actor::Location, Value::Vector(lowered)));
        assert!(vm.store.set(controller, Controller::FocalPoint, Value::Vector(focal_point)));
        for (physics, move_target, desired_pitch) in [
            (EPhysics::None, None, pitch),
            (EPhysics::Walking, None, 0),
            (EPhysics::Walking, Some(other_actor), 0),
            (EPhysics::Walking, Some(other_pawn), pitch),
        ] {
            let case = format!("yaw {yaw}, drop {drop}, {physics:?}, move target {move_target:?}");
            assert!(vm.store.set(pawn, Actor::Physics, Value::Byte(physics as u8)));
            assert!(vm.store.set(controller, Controller::MoveTarget, Value::Object(move_target)));
            assert!(vm.store.set(pawn, Actor::DesiredRotation, Value::Rotator(Rotator::new(1, 2, 3))));
            vm.controller_tick(controller, 0.1).unwrap();
            let desired = Rotator::new(desired_pitch, desired_yaw, 0);
            assert_eq!(vm.store.rotator_of(pawn, Actor::DesiredRotation), desired, "{case}");
            assert_eq!(vm.store.rotator_of(pawn, Actor::Rotation), rotation, "{case}");
            assert_eq!(vm.store.vector(controller, Controller::FocalPoint), focal_point, "{case}");
        }
    }
}

#[test]
fn a_goal_off_the_height_limit_counts_only_on_a_walkable_slope() {
    assert!(!slope_reaches(-60.0, 1.0, 20.0, 50.0, 40.0));
    assert!(!slope_reaches(-60.0, 0.5, 20.0, 50.0, 40.0));
    assert!(slope_reaches(-60.0, 0.8, 20.0, 50.0, 0.0));
    assert!(slope_reaches(-70.0, 0.8, 20.0, 50.0, 40.0));
    assert!(!slope_reaches(-70.0, 0.8, 20.0, 50.0, 10.0));
    assert!(slope_reaches(70.0, 0.8, 20.0, 50.0, 40.0));
    assert!(!slope_reaches(80.0, 0.8, 20.0, 50.0, 40.0));
}
