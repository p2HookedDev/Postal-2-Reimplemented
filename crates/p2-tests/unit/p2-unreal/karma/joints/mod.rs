use super::*;
mod feedback;

#[test]
fn wheel_units_and_dead_band_follow_the_actor_tick() {
    let c = wheel_control(-2.0, 0.01, 65535.0, 16383.75, 0.0, 65535.0, 3.0);
    assert_eq!((c.torque, c.brake, c.steer_torque), (-5000.0, 0.0, 7500.0));
    assert!((c.speed - std::f32::consts::TAU).abs() < 1e-5);
    assert!((c.steer + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    let c = wheel_control(-0.01, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    assert_eq!((c.torque, c.brake), (0.0, 2500.0));
}

fn near(a: Vector, b: [f32; 3]) -> bool {
    (a - Vector::from(b)).size() < 1e-3
}

#[test]
fn a_world_anchor_lands_in_a_turned_body_frame() {
    let quarter_turn = Rotator { pitch: 0, yaw: 16384, roll: 0 };
    let axes = [Vector::new(1.0, 0.0, 0.0), Vector::new(0.0, 1.0, 0.0)];
    let frame = body_frame(Vector::new(100.0, 50.0, 10.0), axes, Some((Vector::new(100.0, 0.0, 0.0), quarter_turn)));
    assert!(near(frame.anchor, [50.0, 0.0, 10.0]) && near(frame.axes[0], [0.0, -1.0, 0.0]) && near(frame.axes[1], [1.0, 0.0, 0.0]), "{frame:?}");
    let world = body_frame(Vector::new(1.0, 2.0, 3.0), axes, None);
    assert!(near(world.anchor, [1.0, 2.0, 3.0]) && near(world.axes[0], [1.0, 0.0, 0.0]), "{world:?}");
}

fn hinge_vm(tag: &str) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId) {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    let constraint = package.class("KConstraint", Some(actor));
    let hinge = package.class("KHinge", Some(constraint));
    package.property(hinge, "KHingeType", PropertyType::Byte, 0);
    package.property(hinge, "KUseAltDesired", PropertyType::Bool, 0);
    for name in ["KStiffness", "KDamping", "KDesiredAngle", "KDesiredAngVel", "KMaxTorque", "KProportionalGap", "KAltDesiredAngle", "KCurrentAngle"] {
        package.property(hinge, name, PropertyType::Float, 0);
    }
    feedback::declare_calls(&mut package, constraint, hinge);
    let dir = package.write_to_temp(tag).unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", "KHinge").unwrap();
    let joint = vm.new_object(class, None);
    (vm, joint)
}

#[test]
fn a_hinge_keeps_its_last_motor_under_normal_springy_and_controlled() {
    let (mut vm, joint) = hinge_vm("karma-hinge-modes");
    for (field, value) in [(classes::KHinge::KDesiredAngVel, 16384.0), (classes::KHinge::KMaxTorque, -2.0), (classes::KHinge::KStiffness, -3.0), (classes::KHinge::KDamping, -4.0)] {
        vm.store.set(joint, field, Value::Float(value));
    }
    let mut kind = |hinge_type: EHingeType| {
        vm.store.set(joint, classes::KHinge::KHingeType, Value::Byte(hinge_type as u8));
        vm.joint_kind(joint)
    };
    let motor = HingeMotor { speed: 16384.0 * HINGE_TURN, max_torque: 2.0 * TORQUE_SCALE };
    assert_eq!(kind(EHingeType::Normal), Some(JointKind::Hinge(HingeDrive::Free)));
    assert_eq!(kind(EHingeType::Motor), Some(JointKind::Hinge(HingeDrive::Motor(motor))));
    assert_eq!(kind(EHingeType::Normal), Some(JointKind::Hinge(HingeDrive::Motor(motor))));
    let spring = HingeDrive::Spring { angle: 0.0, stiffness: 3.0 * TORQUE_SCALE, damping: 4.0 * TORQUE_SCALE, motor: Some(motor) };
    assert_eq!(kind(EHingeType::Springy), Some(JointKind::Hinge(spring)));
    assert_eq!(kind(EHingeType::Controlled), Some(JointKind::Hinge(HingeDrive::Motor(motor))));
}

fn test_body() -> p2_physics::BodyParams {
    use p2_physics::{BodyParams, Bounce, Inertia, Shape};
    BodyParams {
        shapes: vec![Shape::Box([10.0; 3].into())],
        location: Vector::ZERO,
        rotation: [0.0, 0.0, 0.0, 1.0],
        mass: 1.0,
        linear_damping: 0.0,
        angular_damping: 0.0,
        friction: 0.5,
        restitution: 0.0,
        bounce: Bounce::Multiplied,
        asleep: false,
        stay_upright: false,
        allow_yaw: false,
        inertia: Inertia::Shape,
        com_offset: Vector::ZERO,
    }
}

#[test]
fn live_wheel_fields_drive_the_tire_without_a_constraint_refresh() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    let constraint = package.class("KConstraint", Some(actor));
    package.property(constraint, "KConstraintActor2", PropertyType::Object, 0);
    let wheel = package.class("KCarWheelJoint", Some(constraint));
    for field in ["KMotorTorque", "KMaxSpeed", "KBraking", "KWheelHeight"] {
        package.property(wheel, field, PropertyType::Float, 0);
    }
    package.property(wheel, "KWheelOnGround", PropertyType::Bool, 0);
    let tire = package.class("KTire", Some(actor));
    package.property(tire, "WheelJoint", PropertyType::Object, 0);
    for field in ["SpinSpeed", "GroundSlipVel"] {
        package.property(tire, field, PropertyType::Float, 0);
    }
    let dir = package.write_to_temp("karma-wheel-drive").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [joint, tire] = ["KCarWheelJoint", "KTire"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    vm.store.set(joint, classes::KConstraint::KConstraintActor2, Value::Object(Some(tire)));
    vm.store.set(tire, KTire::WheelJoint, Value::Object(Some(joint)));
    let mut world = p2_physics::World::new(Vector::new(0.0, 0.0, -950.0));
    world.add_static_mesh(&[[-100.0, -100.0, 0.0], [100.0, -100.0, 0.0], [0.0, 100.0, 0.0]], vec![[0, 1, 2]]).unwrap();
    let first = world.add_body(&p2_physics::BodyParams { location: Vector::new(0.0, 0.0, 35.0), ..test_body() });
    let second = world.add_body(&p2_physics::BodyParams {
        shapes: vec![p2_physics::Shape::Sphere(Vector::ZERO, 10.0)], location: Vector::new(0.0, 0.0, 15.0), ..test_body()
    });
    let frame = |z| JointFrame { anchor: Vector::new(0.0, 0.0, z), axes: [Vector::new(0.0, 0.0, 1.0), Vector::new(0.0, 1.0, 0.0)] };
    let suspension = Suspension { rest: 0.0, travel: [-5.0, 5.0], stiffness: 500.0, damping: 30.0 };
    let kind = JointKind::CarWheel { suspension, steering: Steering::Locked };
    let id = world.add_joint(&PlacedJoint { first, second: Some(second), frames: [frame(-20.0), frame(0.0)], kind, collision: JointCollision::Dropped });
    vm.karma.world = Some(world);
    vm.karma.joints.insert(joint, id);
    vm.store.set(joint, Wheel::KMaxSpeed, Value::Float(65535.0));
    for torque in [1.0, -1.0] {
        vm.store.set(joint, Wheel::KMotorTorque, Value::Float(torque));
        for _ in 0..45 {
            vm.karma.world.as_mut().unwrap().set_inertia(second, [0.0; 6], None);
            vm.karma_wheel_controls();
            vm.karma.world.as_mut().unwrap().step(1.0 / 60.0);
            vm.karma_joint_feedback();
        }
        assert!(vm.store.read_or(joint, Wheel::KWheelOnGround, false));
        assert!(vm.store.read_or(tire, KTire::SpinSpeed, 0.0) > 10000.0);
        assert!(vm.karma.world.as_ref().unwrap().wheel_state(id).unwrap().spin * torque > 0.0);
    }
}

#[test]
fn every_hinge_writes_its_angle_through_whole_turns_and_a_controlled_one_drives_back_toward_the_wanted_angle() {
    let (mut vm, joint) = hinge_vm("karma-hinge-servo");
    let mut world = p2_physics::World::new(Vector::ZERO);
    let body = world.add_body(&test_body());
    let frame = JointFrame { anchor: Vector::ZERO, axes: [Vector::new(1.0, 0.0, 0.0), Vector::new(0.0, 1.0, 0.0)] };
    let kind = JointKind::Hinge(HingeDrive::Free);
    let id = world.add_joint(&PlacedJoint { first: body, second: None, frames: [frame; 2], kind, collision: JointCollision::Kept });
    vm.karma.world = Some(world);
    vm.karma.joints.insert(joint, id);
    vm.store.set(joint, classes::KHinge::KHingeType, Value::Byte(EHingeType::Controlled as u8));
    for (field, value) in [(classes::KHinge::KProportionalGap, 8192.0), (classes::KHinge::KDesiredAngVel, 16384.0), (classes::KHinge::KMaxTorque, -2.0)] {
        vm.store.set(joint, field, Value::Float(value));
    }
    let turned_to = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, angle: f32, sign: f32| {
        let (sin, cos) = (angle * ANGLE_UNIT / 2.0).sin_cos();
        vm.karma.world.as_mut().unwrap().set_pose(body, Vector::ZERO, [sign * sin, 0.0, 0.0, sign * cos]);
        vm.karma_joint_feedback();
        (vm.store.read_or(joint, classes::KHinge::KCurrentAngle, 0.0), vm.karma.hinge_motors.get(&joint).copied())
    };
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let (angle, motor) = turned_to(&mut vm, 4096.0, -1.0);
    assert!(near(angle, 4096.0 * CURRENT_ANGLE), "{angle}");
    let motor = motor.expect("a servo motor");
    assert!((motor.speed - 8192.0 * ANGLE_UNIT).abs() < 1e-3 && motor.max_torque == 2.0 * TORQUE_SCALE, "{motor:?}");
    let (angle, motor) = turned_to(&mut vm, -12288.0, 1.0);
    assert!(near(angle, -12288.0 * CURRENT_ANGLE), "{angle}");
    assert!(motor.is_some_and(|motor| (motor.speed - 16384.0 * HINGE_TURN).abs() < 1e-3), "{motor:?}");
    assert!(near(turned_to(&mut vm, -20480.0, 1.0).0, -20480.0 * CURRENT_ANGLE));
    assert!(near(turned_to(&mut vm, -36864.0, 1.0).0, -36864.0 * CURRENT_ANGLE));
    vm.store.set(joint, classes::KHinge::KHingeType, Value::Byte(EHingeType::Normal as u8));
    let before = vm.karma.hinge_motors.get(&joint).copied();
    let (angle, motor) = turned_to(&mut vm, 0.0, 1.0);
    assert!(near(angle, -65536.0 * CURRENT_ANGLE) && motor == before, "{angle} {motor:?}");
}
