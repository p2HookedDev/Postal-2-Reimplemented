use p2_math::{Rotator, Vector};
use p2_physics::{HingeDrive, HingeMotor, JointCollision, JointFrame, JointKind, PlacedJoint, Steering, Suspension};

use super::{FORCE_SCALE, TORQUE_SCALE};
use crate::enums::{EHingeType, EPhysics};
use crate::states::Event;
use crate::native::Field;
use crate::{Error, LoaderRef, ObjectId, Value, Vm, classes};

/// Saved joint anchors are in Karma units, this many Unreal units each.
const KARMA_UNIT: f32 = p2_physics::UNITS_PER_METER;
/// Script angles and turn rates count 65536 to a full turn.
const ANGLE_UNIT: f32 = std::f32::consts::TAU / 65536.0;
/// Script hinge angles count the first body's turn against the second; ours count the second's against the first.
const HINGE_TURN: f32 = -ANGLE_UNIT;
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
        if second_body == Some(first_body) {
            return self.joint_failed(joint, "joins a body to itself");
        }
        self.karma.hinge_motors.remove(&joint);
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

    /// As retail only `HT_Motor` sets a hinge's motor, which then stays on under `HT_Normal` and `HT_Springy` too.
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
                    Some(EHingeType::Springy) if stiffness > 0.0 => {
                        let wanted = if self.store.read_or(joint, classes::KHinge::KUseAltDesired, false) { classes::KHinge::KAltDesiredAngle } else { classes::KHinge::KDesiredAngle };
                        HingeDrive::Spring { angle: self.store.read_or(joint, wanted, 0.0) * HINGE_TURN, stiffness, damping, motor }
                    }
                    Some(EHingeType::Normal | EHingeType::Springy | EHingeType::Motor) => motor.map_or(HingeDrive::Free, HingeDrive::Motor),
                    Some(EHingeType::Controlled) | None => HingeDrive::Free,
                })
            }
            JointClass::ConeLimit => JointKind::ConeLimit { half_angle: self.store.read_or(joint, classes::KConeLimit::KHalfAngle, 0.0) * ANGLE_UNIT, stiffness, damping },
            // A linear spring keeps Karma's numbers: its force and its length both scale by one Karma unit.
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

fn body_frame(anchor: Vector, axes: [Vector; 2], body: Option<(Vector, Rotator)>) -> JointFrame {
    let Some((origin, rotation)) = body else { return JointFrame { anchor, axes } };
    let [x, y, z] = rotation.axes();
    let local = |v: Vector| Vector::new(v.dot(x), v.dot(y), v.dot(z));
    JointFrame { anchor: local(anchor - origin), axes: axes.map(local) }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_hinge_keeps_its_last_motor_under_normal_and_springy_but_not_controlled() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        let constraint = package.class("KConstraint", Some(actor));
        let hinge = package.class("KHinge", Some(constraint));
        package.property(hinge, "KHingeType", PropertyType::Byte, 0);
        for name in ["KStiffness", "KDamping", "KDesiredAngle", "KDesiredAngVel", "KMaxTorque"] {
            package.property(hinge, name, PropertyType::Float, 0);
        }
        let dir = package.write_to_temp("karma-hinge-motor").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", "KHinge").unwrap();
        let joint = vm.new_object(class, None);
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
        assert_eq!(kind(EHingeType::Controlled), Some(JointKind::Hinge(HingeDrive::Free)));
    }
}
