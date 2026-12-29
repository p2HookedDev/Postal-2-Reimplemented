use rapier3d::prelude::*;

use crate::ragdoll::{Cone, axes_rotation};
use crate::{BodyId, World, body_pair, from_rapier, to_rapier};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct JointId(pub(super) ImpulseJointHandle);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointFrame {
    pub anchor: p2_math::Vector,
    pub axes: [p2_math::Vector; 2],
}

/// Radians from the pose the hinge was joined in; stiffness per radian, damping per radian per second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HingeDrive {
    Free,
    Spring { angle: f32, stiffness: f32, damping: f32, motor: Option<HingeMotor> },
    Motor(HingeMotor),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HingeMotor {
    pub speed: f32,
    pub max_torque: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Steering {
    Locked,
    Held,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Suspension {
    pub rest: f32,
    pub travel: [f32; 2],
    pub stiffness: f32,
    pub damping: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JointKind {
    BallSocket,
    Hinge(HingeDrive),
    ConeLimit { half_angle: f32, stiffness: f32, damping: f32 },
    CarWheel { suspension: Suspension, steering: Steering },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JointCollision {
    Kept,
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedJoint {
    pub first: BodyId,
    pub second: Option<BodyId>,
    pub frames: [JointFrame; 2],
    pub kind: JointKind,
    pub collision: JointCollision,
}

const MOTOR_GRIP: f32 = 1.0e4;

impl World {
    pub fn add_joint(&mut self, joint: &PlacedJoint) -> JointId {
        let first = joint.first.0;
        let second = match joint.second {
            Some(body) => body.0,
            None => *self.ground.get_or_insert_with(|| self.bodies.insert(RigidBodyBuilder::fixed().build())),
        };
        let frame = |f: &JointFrame| Pose::from_parts(to_rapier(f.anchor), axes_rotation(to_rapier(f.axes[0]), to_rapier(f.axes[1])));
        let [frame1, mut frame2] = joint.frames.each_ref().map(frame);
        if let JointKind::Hinge(_) = joint.kind {
            let turn = |body: RigidBodyHandle, frame: &Pose| self.bodies.get(body).map_or(Rotation::IDENTITY, |b| b.position().rotation) * frame.rotation;
            let between = turn(first, &frame1).inverse() * turn(second, &frame2);
            frame2.rotation *= Rotation::from_axis_angle(Vector::X, -2.0 * between.x.atan2(between.w));
        }
        let locked = match joint.kind {
            JointKind::BallSocket => JointAxesMask::LIN_AXES,
            JointKind::Hinge(_) => JointAxesMask::LIN_AXES | JointAxesMask::ANG_Y | JointAxesMask::ANG_Z,
            JointKind::ConeLimit { .. } => JointAxesMask::empty(),
            JointKind::CarWheel { .. } => JointAxesMask::LIN_Y | JointAxesMask::LIN_Z | JointAxesMask::ANG_Z,
        };
        let data = GenericJointBuilder::new(locked).local_frame1(frame1).local_frame2(frame2).build();
        let id = JointId(self.impulse_joints.insert(first, second, data, true));
        self.hooks.ever_joined.extend(joint.second.map(|body| body.0).into_iter().chain([first]));
        if joint.collision == JointCollision::Dropped {
            match joint.second {
                Some(_) => self.hooks.disabled.insert(body_pair(first, second)),
                None => self.hooks.no_level.insert(first),
            };
        }
        self.set_joint_kind(id, joint.kind);
        id
    }

    pub fn set_joint_kind(&mut self, id: JointId, kind: JointKind) {
        let Some(joint) = self.impulse_joints.get(id.0) else { return };
        let bodies = [joint.body1(), joint.body2()];
        let frames = [joint.data.local_frame1.rotation, joint.data.local_frame2.rotation];
        let softness = match kind {
            JointKind::ConeLimit { stiffness, damping, .. } => Some(self.limit_softness(bodies, stiffness, damping)),
            _ => None,
        };
        self.cones.retain(|cone| [cone.parent, cone.child] != bodies);
        let side_motor = match kind {
            JointKind::Hinge(HingeDrive::Spring { motor, .. }) => motor,
            _ => None,
        };
        self.set_side_motor(id, side_motor);
        let Some(joint) = self.impulse_joints.get_mut(id.0, true) else { return };
        let data = &mut joint.data;
        match (kind, softness) {
            (JointKind::Hinge(HingeDrive::Free), _) => data.motor_axes.remove(JointAxesMask::ANG_X),
            (JointKind::Hinge(HingeDrive::Spring { angle, stiffness, damping, .. }), _) => {
                data.set_motor_model(JointAxis::AngX, MotorModel::ForceBased)
                    .set_motor_position(JointAxis::AngX, angle, stiffness, damping)
                    .set_motor_max_force(JointAxis::AngX, f32::MAX);
            }
            (JointKind::Hinge(HingeDrive::Motor(motor)), _) => drive(data, motor),
            (JointKind::ConeLimit { half_angle, stiffness, .. }, Some(softness)) if stiffness > 0.0 && half_angle > 0.0 => {
                _ = data.set_limits(JointAxis::AngY, [-half_angle, half_angle]).set_limits(JointAxis::AngZ, [-half_angle, half_angle]).set_softness(softness);
                let [parent_frame, child_frame] = frames;
                self.cones.push(Cone { parent: bodies[0], child: bodies[1], parent_frame, child_frame, half_angles: [half_angle; 2] });
            }
            (JointKind::ConeLimit { .. }, _) => data.limit_axes.remove(JointAxesMask::ANG_Y | JointAxesMask::ANG_Z),
            (JointKind::CarWheel { suspension, steering }, _) => {
                self.wheels.entry(id.0).or_insert_with(|| super::wheels::Wheel::new(frames));
                let [low, high] = suspension.travel;
                data.locked_axes.set(JointAxesMask::ANG_X, steering == Steering::Locked);
                data.set_limits(JointAxis::LinX, [low, high.max(low)])
                    .set_motor_model(JointAxis::LinX, MotorModel::ForceBased)
                    .set_motor_position(JointAxis::LinX, suspension.rest, suspension.stiffness, suspension.damping)
                    .set_motor_max_force(JointAxis::LinX, f32::MAX)
                    .set_motor_model(JointAxis::AngX, MotorModel::AccelerationBased)
                    .set_motor_velocity(JointAxis::AngX, 0.0, MOTOR_GRIP)
                    .set_motor_max_force(JointAxis::AngX, f32::MAX);
            }
            (JointKind::BallSocket, _) => {}
        }
    }

    fn set_side_motor(&mut self, id: JointId, motor: Option<HingeMotor>) {
        if let Some(side) = self.side_motors.remove(&id.0) {
            self.impulse_joints.remove(side, true);
        }
        let (Some(motor), Some(joint)) = (motor, self.impulse_joints.get(id.0)) else { return };
        let (first, second) = (joint.body1(), joint.body2());
        let mut data = GenericJointBuilder::new(JointAxesMask::empty()).local_frame1(joint.data.local_frame1).local_frame2(joint.data.local_frame2).build();
        drive(&mut data, motor);
        let side = self.impulse_joints.insert(first, second, data, true);
        self.side_motors.insert(id.0, side);
    }

    pub fn hinge_angle(&self, id: JointId) -> Option<f32> {
        let joint = self.impulse_joints.get(id.0)?;
        let turn = |body: RigidBodyHandle, frame: &Pose| Some(self.bodies.get(body)?.position().rotation * frame.rotation);
        let between = turn(joint.body1(), &joint.data.local_frame1)?.inverse() * turn(joint.body2(), &joint.data.local_frame2)?;
        Some(2.0 * between.x.atan2(between.w))
    }

    pub fn set_hinge_motor(&mut self, id: JointId, motor: Option<HingeMotor>) {
        let Some(joint) = self.impulse_joints.get_mut(id.0, false) else { return };
        match motor {
            Some(motor) => drive(&mut joint.data, motor),
            None => joint.data.motor_axes.remove(JointAxesMask::ANG_X),
        }
    }

    pub fn remove_joint(&mut self, id: JointId) {
        self.wheels.remove(&id.0);
        self.set_side_motor(id, None);
        if let Some(joint) = self.impulse_joints.remove(id.0, true) {
            if self.hooks.tires.get(&joint.body2()).is_some_and(|t| t.joint == id) {
                self.hooks.tires.remove(&joint.body2());
            }
            let bodies = [joint.body1(), joint.body2()];
            self.cones.retain(|cone| [cone.parent, cone.child] != bodies);
        }
    }

    pub fn joint_load(&self, id: JointId) -> Option<[p2_math::Vector; 2]> {
        let joint = self.impulse_joints.get(id.0)?;
        let body1 = self.bodies.get(joint.body1())?;
        let frame1 = body1.position() * joint.data.local_frame1;
        let frame2 = self.bodies.get(joint.body2())?.position() * joint.data.local_frame2;
        let data = &joint.data;
        let locked = data.locked_axes.bits();
        let row = |axis: usize| {
            let free = locked & (1 << axis) == 0;
            let limit = if free && data.limit_axes.bits() & (1 << axis) != 0 { data.limits[axis].impulse } else { 0.0 };
            let motor = if free && data.motor_axes.bits() & (1 << axis) != 0 { data.motors[axis].impulse } else { 0.0 };
            joint.impulses[axis] + limit + motor
        };
        let per_second = self.parameters.num_solver_iterations as f32 / self.parameters.dt;
        let force = frame1.rotation * Vector::new(row(0), row(1), row(2)) * per_second;
        // A spring and its retained motor share the hinge axis but occupy separate Rapier joints.
        let side = self.side_motors.get(&id.0).and_then(|&handle| self.impulse_joints.get(handle));
        let motor = side.map_or(0.0, |joint| joint.data.motors[JointAxis::AngX as usize].impulse);
        let spin = frame1.rotation * Vector::new(row(3) + motor, row(4), row(5)) * per_second;
        let gap = frame2.translation - frame1.translation;
        let anchor = (0..3).filter(|&axis| locked & (1 << axis) != 0).fold(frame2.translation, |at, axis| {
            let along = frame1.rotation * Vector::AXES[axis];
            at - along * gap.dot(along)
        });
        let torque = spin + (anchor - body1.center_of_mass()).cross(force);
        Some([force, torque].map(from_rapier))
    }

    pub(super) fn limit_softness(&self, bodies: [RigidBodyHandle; 2], stiffness: f32, damping: f32) -> SpringCoefficients<Real> {
        let inertia = |body: &RigidBody| body.mass_properties().local_mprops.principal_inertia().element_sum() / 3.0;
        let ease: f32 = bodies.iter().filter_map(|&b| self.bodies.get(b)).map(inertia).filter(|&i| i > 0.0).map(f32::recip).sum();
        SpringCoefficients::new((stiffness * ease).sqrt() / std::f32::consts::TAU, damping * (ease / stiffness).sqrt() / 2.0)
    }
}

fn drive(data: &mut GenericJoint, HingeMotor { speed, max_torque }: HingeMotor) {
    data.set_motor_model(JointAxis::AngX, MotorModel::AccelerationBased)
        .set_motor_velocity(JointAxis::AngX, speed, MOTOR_GRIP)
        .set_motor_max_force(JointAxis::AngX, max_torque);
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-physics/joints.rs"]
mod tests;
