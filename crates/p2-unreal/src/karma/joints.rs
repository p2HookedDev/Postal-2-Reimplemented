use p2_math::{Rotator, Vector};
use p2_physics::{HingeDrive, HingeMotor, JointCollision, JointFrame, JointKind, PlacedJoint, Steering, Suspension};

use super::{FORCE_SCALE, TORQUE_SCALE};
use crate::classes::{KCarWheelJoint as Wheel, KTire};
use p2_physics::{TireMaterial, WheelControl};
use crate::enums::{EHingeType, EPhysics};
use crate::states::Event;
use crate::native::Field;
use crate::{Error, LoaderRef, ObjectId, ObjectStore, Value, Vm, classes};

/// Saved joint anchors are in Karma units, this many Unreal units each.
const KARMA_UNIT: f32 = p2_physics::UNITS_PER_METER;
/// Script angles and turn rates count 65536 to a full turn.
const ANGLE_UNIT: f32 = std::f32::consts::TAU / 65536.0;
const WHEEL_UNIT: f32 = std::f32::consts::TAU / 65535.0;

fn wheel_control(torque: f32, brake: f32, speed: f32, steer: f32, gap: f32, steer_speed: f32, steer_torque: f32) -> WheelControl {
    let active = |t: f32| if t.abs() > 0.01 { t * TORQUE_SCALE } else { 0.0 };
    WheelControl {
        torque: active(torque),
        brake: active(brake.max(0.0)),
        speed: speed * WHEEL_UNIT,
        // Retail projects the axle onto the negative third frame axis.
        steer: -steer * WHEEL_UNIT,
        gap: gap * WHEEL_UNIT,
        steer_speed: steer_speed * WHEEL_UNIT,
        steer_torque: steer_torque.abs() * TORQUE_SCALE,
    }
}
/// Script hinge angles count the first body's turn against the second; ours count the second's against the first.
const HINGE_TURN: f32 = -ANGLE_UNIT;
const HALF_TURN: f32 = 32768.0;
/// Retail writes a hinge's current angle at 65535 to a turn, though it reads every other angle at 65536.
const CURRENT_ANGLE: f32 = 65535.0 / 65536.0;
const FRAME_PROPS: [[Field<Vector>; 3]; 2] = [[classes::KConstraint::KPos1, classes::KConstraint::KPriAxis1, classes::KConstraint::KSecAxis1], [classes::KConstraint::KPos2, classes::KConstraint::KPriAxis2, classes::KConstraint::KSecAxis2]];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JointClass {
    BallSocket,
    Hinge,
    ConeLimit,
    CarWheel,
}

impl JointClass {
    const ALL: [Self; 4] = [Self::BallSocket, Self::Hinge, Self::ConeLimit, Self::CarWheel];

    fn name(self) -> &'static str {
        match self {
            Self::BallSocket => "KBSJoint",
            Self::Hinge => "KHinge",
            Self::ConeLimit => "KConeLimit",
            Self::CarWheel => "KCarWheelJoint",
        }
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(super) fn karma_joints_tick(&mut self, constraints: Vec<ObjectId>) {
        let gone: Vec<ObjectId> =
            self.karma.joints.keys().filter(|&&j| self.store.is_deleted(j) || self.store.physics_of(j) != Some(EPhysics::Karma)).copied().collect();
        for joint in gone {
            if let Some(id) = self.karma.joints.remove(&joint)
                && let Some(world) = &mut self.karma.world
            {
                world.remove_joint(id);
            }
        }
        for joint in constraints {
            if !self.karma.joints.contains_key(&joint) && !self.karma.failed.contains(&joint) {
                self.start_joint(joint);
            }
        }
    }

    pub(super) fn end_joints_of(&mut self, actor: ObjectId) {
        let ended: Vec<ObjectId> = self
            .karma
            .joints
            .keys()
            .filter(|&&joint| [classes::KConstraint::KConstraintActor1, classes::KConstraint::KConstraintActor2].into_iter().any(|prop| self.store.read_or(joint, prop, None) == Some(actor)))
            .copied()
            .collect();
        for joint in ended {
            if let Some(id) = self.karma.joints.remove(&joint)
                && let Some(world) = &mut self.karma.world
            {
                world.remove_joint(id);
            }
            self.store.set(joint, classes::Actor::Physics, Value::Byte(EPhysics::None as u8));
        }
    }

    pub(crate) fn karma_update_joint(&mut self, joint: ObjectId) {
        let Some(&id) = self.karma.joints.get(&joint) else { return };
        let Some(kind) = self.joint_kind(joint) else { return };
        if let Some(world) = &mut self.karma.world {
            world.set_joint_kind(id, kind);
        }
    }

    fn start_joint(&mut self, joint: ObjectId) {
        let [first, second] = [classes::KConstraint::KConstraintActor1, classes::KConstraint::KConstraintActor2].map(|prop| self.store.read_or(joint, prop, None));
        let destroyed = [first, second].into_iter().flatten().any(|actor| self.store.is_deleted(actor));
        let refused = match (first, second) {
            (None, Some(_)) => Some("joins the world, so its second actor must be empty"),
            (Some(_), _) if destroyed => Some("joins a destroyed actor"),
            _ => None,
        };
        let Some(first) = first.filter(|_| refused.is_none()) else {
            if let Some(reason) = refused {
                self.joint_log(joint, reason);
            }
            if let Err(e) = self.set_physics(joint, EPhysics::None, None) {
                self.joint_log(joint, &e.to_string());
            }
            return;
        };
        let Some(first_body) = self.karma_body(first) else { return self.joint_failed(joint, "has no valid bodies") };
        let second_body = second.and_then(|actor| self.karma_body(actor));
        if second.is_some() && second_body.is_none() && self.store.is_a(joint, JointClass::CarWheel.name()) {
            return self.joint_failed(joint, "has no valid wheel body");
        }
        if second_body == Some(first_body) {
            return self.joint_failed(joint, "joins a body to itself");
        }
        self.karma.hinge_motors.remove(&joint);
        self.karma.hinge_angles.remove(&joint);
        let Some(kind) = self.joint_kind(joint) else { return self.joint_failed(joint, "is a joint kind we do not build") };
        if self.store.read_or(joint, classes::KConstraint::bKForceFrameUpdate, false) {
            self.place_joint_frames(joint, [Some(first), second.filter(|_| second_body.is_some())]);
        }
        let frames = FRAME_PROPS.map(|[anchor, primary, secondary]| JointFrame {
            anchor: self.store.vector(joint, anchor) * KARMA_UNIT,
            axes: [self.store.vector(joint, primary), self.store.vector(joint, secondary)],
        });
        let dropped = self.store.read_or(joint, classes::KConstraint::bKDisableCollision, false) && (second.is_none() || second_body.is_some());
        let collision = if dropped { JointCollision::Dropped } else { JointCollision::Kept };
        let Some(world) = &mut self.karma.world else { return };
        self.karma.joints.insert(joint, world.add_joint(&PlacedJoint { first: first_body, second: second_body, frames, kind, collision }));
    }

    fn joint_log(&mut self, joint: ObjectId, reason: &str) {
        self.diagnostics.log.push(format!("(Karma): joint {} {reason}", self.store.object(joint).path));
    }

    fn joint_failed(&mut self, joint: ObjectId, reason: &str) {
        self.karma.failed.insert(joint);
        self.joint_log(joint, reason);
    }

    fn place_joint_frames(&mut self, joint: ObjectId, actors: [Option<ObjectId>; 2]) {
        let [x, y, _] = self.store.rotator_of(joint, classes::Actor::Rotation).axes();
        let anchor = self.store.vector(joint, classes::Actor::Location);
        for (actor, props) in actors.into_iter().zip(FRAME_PROPS) {
            let body = actor.map(|actor| (self.store.vector(actor, classes::Actor::Location), self.store.rotator_of(actor, classes::Actor::Rotation)));
            let frame = body_frame(anchor, [x, y], body);
            for (prop, value) in props.into_iter().zip([frame.anchor / KARMA_UNIT, frame.axes[0], frame.axes[1]]) {
                self.store.set_vector(joint, prop, value);
            }
        }
        self.store.set(joint, classes::KConstraint::bKForceFrameUpdate, Value::Bool(false));
    }

    fn joint_kind(&mut self, joint: ObjectId) -> Option<JointKind> {
        let stiffness = self.store.read_or(joint, (classes::KHinge::KStiffness, classes::KConeLimit::KStiffness), 0.0) * TORQUE_SCALE;
        let damping = self.store.read_or(joint, (classes::KHinge::KDamping, classes::KConeLimit::KDamping), 0.0) * TORQUE_SCALE;
        let kind = match JointClass::ALL.into_iter().find(|class| self.store.is_a(joint, class.name()))? {
            JointClass::BallSocket => JointKind::BallSocket,
            JointClass::Hinge => {
                let (stiffness, damping) = (stiffness.abs(), damping.abs());
                let hinge_type = EHingeType::from_byte(self.store.read_or(joint, classes::KHinge::KHingeType, 0u8));
                if hinge_type == Some(EHingeType::Motor) {
                    let speed = self.store.read_or(joint, classes::KHinge::KDesiredAngVel, 0.0) * HINGE_TURN;
                    let max_torque = self.store.read_or(joint, classes::KHinge::KMaxTorque, 0.0).abs() * TORQUE_SCALE;
                    self.karma.hinge_motors.insert(joint, HingeMotor { speed, max_torque });
                }
                let motor = self.karma.hinge_motors.get(&joint).copied().filter(|motor| motor.max_torque != 0.0);
                JointKind::Hinge(match hinge_type {
                    Some(EHingeType::Springy) if stiffness > 0.0 => HingeDrive::Spring { angle: wanted_angle(&self.store, joint) * HINGE_TURN, stiffness, damping, motor },
                    Some(_) => motor.map_or(HingeDrive::Free, HingeDrive::Motor),
                    None => HingeDrive::Free,
                })
            }
            JointClass::ConeLimit => JointKind::ConeLimit { half_angle: self.store.read_or(joint, classes::KConeLimit::KHalfAngle, 0.0) * ANGLE_UNIT, stiffness, damping },
            JointClass::CarWheel => JointKind::CarWheel {
                suspension: Suspension {
                    rest: self.store.read_or(joint, classes::KCarWheelJoint::KSuspRef, 0.0) * KARMA_UNIT,
                    travel: [classes::KCarWheelJoint::KSuspLowLimit, classes::KCarWheelJoint::KSuspHighLimit].map(|prop| self.store.read_or(joint, prop, 0.0) * KARMA_UNIT),
                    stiffness: self.store.read_or(joint, classes::KCarWheelJoint::KSuspStiffness, 0.0),
                    damping: self.store.read_or(joint, classes::KCarWheelJoint::KSuspDamping, 0.0),
                },
                steering: if self.store.read_or(joint, classes::KCarWheelJoint::bKSteeringLocked, false) { Steering::Locked } else { Steering::Held },
            },
        };
        Some(kind)
    }

    pub(crate) fn karma_joint_load(&self, joint: ObjectId) -> Option<[Vector; 2]> {
        let [force, torque] = self.karma.world.as_ref()?.joint_load(*self.karma.joints.get(&joint)?)?;
        Some([force, torque * (KARMA_UNIT / TORQUE_SCALE)])
    }

    pub(super) fn karma_wheel_controls(&mut self) {
        let Some(world) = &mut self.karma.world else { return };
        for (&joint, &id) in &self.karma.joints {
            if !self.store.is_a(joint, JointClass::CarWheel.name()) {
                continue;
            }
            let [torque, brake, speed, steer, gap, rate, limit] = [
                Wheel::KMotorTorque, Wheel::KBraking, Wheel::KMaxSpeed, Wheel::KSteerAngle,
                Wheel::KProportionalGap, Wheel::KMaxSteerSpeed, Wheel::KMaxSteerTorque,
            ].map(|field| self.store.read_or(joint, field, 0.0));
            world.set_wheel_control(id, wheel_control(torque, brake, speed, steer, gap, rate, limit));
            let tire = wheel_tire(&self.store, joint);
            world.set_tire_material(id, tire.map(|actor| {
                let [roll, lateral, roll_slip, lateral_slip, min_slip, slip_rate, restitution] = [
                    KTire::RollFriction, KTire::LateralFriction, KTire::RollSlip, KTire::LateralSlip,
                    KTire::MinSlip, KTire::SlipRate, KTire::Restitution,
                ].map(|field| self.store.read_or(actor, field, 0.0));
                TireMaterial {
                    friction: [roll, lateral], max_slip: [roll_slip, lateral_slip], min_slip, slip_rate, restitution,
                    softness: self.store.read_or(actor, KTire::Softness, 0.0),
                    adhesion: self.store.read_or(actor, KTire::Adhesion, 0.0) * FORCE_SCALE,
                }
            }));
        }
    }

    pub(super) fn karma_joint_feedback(&mut self) {
        let super::Karma { world: Some(world), joints, hinge_motors, hinge_angles, .. } = &mut self.karma else { return };
        for (&joint, &id) in joints.iter() {
            if let Some(state) = world.wheel_state(id) {
                self.store.set(joint, Wheel::KWheelHeight, Value::Float(state.height));
                self.store.set(joint, Wheel::KWheelOnGround, Value::Bool(state.slip.is_some()));
                let Some(tire) = wheel_tire(&self.store, joint) else { continue };
                self.store.set(tire, KTire::GroundSlipVel, Value::Float(state.slip.map_or(0.0, |v| v.size())));
                if let Some(slip) = state.slip {
                    self.store.set_vector(tire, KTire::GroundSlipVec, slip);
                    self.store.set(tire, KTire::SpinSpeed, Value::Float(state.spin.abs() / WHEEL_UNIT));
                }
                continue;
            }
            if !self.store.is_a(joint, JointClass::Hinge.name()) {
                continue;
            }
            let Some(turned) = world.hinge_angle(id) else { continue };
            let last = hinge_angles.get(&joint).copied().unwrap_or(0.0);
            let angle = last + (turned / HINGE_TURN - last + HALF_TURN).rem_euclid(2.0 * HALF_TURN) - HALF_TURN;
            hinge_angles.insert(joint, angle);
            self.store.set(joint, classes::KHinge::KCurrentAngle, Value::Float(angle * CURRENT_ANGLE));
            if EHingeType::from_byte(self.store.read_or(joint, classes::KHinge::KHingeType, 0u8)) != Some(EHingeType::Controlled) {
                continue;
            }
            let [gap, speed, max_torque] = [classes::KHinge::KProportionalGap, classes::KHinge::KDesiredAngVel, classes::KHinge::KMaxTorque].map(|prop| self.store.read_or(joint, prop, 0.0));
            let motor = HingeMotor { speed: servo_speed(angle - wanted_angle(&self.store, joint), gap, speed) * HINGE_TURN, max_torque: max_torque.abs() * TORQUE_SCALE };
            hinge_motors.insert(joint, motor);
            world.set_hinge_motor(id, Some(motor).filter(|motor| motor.max_torque != 0.0));
        }
    }

    pub(super) fn karma_joint_forces(&mut self) -> Vec<(String, Error)> {
        let exceeded: Vec<(ObjectId, f32)> = self
            .karma
            .joints
            .keys()
            .filter_map(|&joint| Some((joint, self.karma_joint_load(joint)?[0].size() / FORCE_SCALE)))
            .filter(|&(joint, force)| force > self.store.read_or(joint, classes::KConstraint::KForceThreshold, 0.0))
            .collect();
        let mut errors = Vec::new();
        for (joint, force) in exceeded {
            if !self.store.is_deleted(joint)
                && let Err(e) = self.event(joint, Event::KForceExceed, [Value::Float(force)])
            {
                errors.push((self.store.object(joint).path.clone(), e));
            }
        }
        errors
    }
}

fn wheel_tire(store: &ObjectStore, joint: ObjectId) -> Option<ObjectId> {
    let tire = store.read_or(joint, classes::KConstraint::KConstraintActor2, None)?;
    (store.is_a(tire, "KTire") && store.read_or(tire, KTire::WheelJoint, None) == Some(joint)).then_some(tire)
}

fn wanted_angle(store: &ObjectStore, joint: ObjectId) -> f32 {
    let wanted = if store.read_or(joint, classes::KHinge::KUseAltDesired, false) { classes::KHinge::KAltDesiredAngle } else { classes::KHinge::KDesiredAngle };
    store.read_or(joint, wanted, 0.0)
}

fn servo_speed(error: f32, gap: f32, speed: f32) -> f32 {
    if error < -gap {
        speed
    } else if error > gap {
        -speed
    } else if gap != 0.0 {
        -(speed / gap) * error
    } else {
        0.0
    }
}

fn body_frame(anchor: Vector, axes: [Vector; 2], body: Option<(Vector, Rotator)>) -> JointFrame {
    let Some((origin, rotation)) = body else { return JointFrame { anchor, axes } };
    let [x, y, z] = rotation.axes();
    let local = |v: Vector| Vector::new(v.dot(x), v.dot(y), v.dot(z));
    JointFrame { anchor: local(anchor - origin), axes: axes.map(local) }
}

#[cfg(test)]
mod tests {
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
}
