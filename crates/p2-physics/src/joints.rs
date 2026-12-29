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
mod tests {
    use super::*;
    use crate::{Blocks, BodyParams, Bounce, Shape};

    fn crate_at(location: [f32; 3]) -> BodyParams {
        BodyParams {
            shapes: vec![Shape::Box([10.0; 3].into())],
            location: location.into(),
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
            inertia: crate::Inertia::Shape,
            com_offset: p2_math::Vector::ZERO,
        }
    }

    fn frame(anchor: [f32; 3]) -> JointFrame {
        JointFrame { anchor: anchor.into(), axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()] }
    }

    fn pendulum(world: &mut World, height: f32, collision: JointCollision) -> BodyId {
        let body = world.add_body(&crate_at([100.0, 0.0, height]));
        let frames = [frame([-100.0, 0.0, 0.0]), frame([0.0, 0.0, height])];
        world.add_joint(&PlacedJoint { first: body, second: None, frames, kind: JointKind::BallSocket, collision });
        body
    }

    fn lowest(world: &mut World, body: BodyId) -> f32 {
        (0..90).fold(f32::MAX, |low, _| {
            world.step(1.0 / 60.0);
            low.min(world.pose(body).map_or(f32::MAX, |(at, _)| at.z))
        })
    }

    #[test]
    fn a_body_hung_from_the_world_swings_on_its_anchor() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let body = pendulum(&mut world, 200.0, JointCollision::Kept);
        let low = lowest(&mut world, body);
        let (at, _) = world.pose(body).expect("the body is in the world");
        let reach = (at - p2_math::Vector::new(0.0, 0.0, 200.0)).size();
        assert!((reach - 100.0).abs() < 2.0 && low < 150.0, "{reach} from the anchor, lowest {low}");
    }

    #[test]
    fn dropped_collision_lets_a_body_joined_to_the_world_swing_through_the_level() {
        let floor = [[-2000.0, -2000.0, 0.0], [2000.0, -2000.0, 0.0], [2000.0, 2000.0, 0.0], [-2000.0, 2000.0, 0.0]];
        let mut low = [0.0; 2];
        for (collision, low) in [JointCollision::Kept, JointCollision::Dropped].into_iter().zip(&mut low) {
            let mut world = World::new([0.0, 0.0, -950.0].into());
            world.add_static_mesh(&floor, vec![[0, 1, 2], [0, 2, 3]]).expect("a floor");
            let body = pendulum(&mut world, 20.0, collision);
            *low = lowest(&mut world, body);
        }
        assert!(low[0] > 0.0 && low[1] < -40.0, "lowest with the level {}, without {}", low[0], low[1]);
    }

    #[test]
    fn a_joined_body_swings_through_a_mesh_that_stops_loose_bodies() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let floor = Shape::Box([2000.0, 2000.0, 10.0].into());
        world.add_static_shape(&floor, [0.0, 0.0, -10.0].into(), [0.0, 0.0, 0.0, 1.0], Blocks::LooseBodies).expect("a floor");
        let hung = pendulum(&mut world, 20.0, JointCollision::Kept);
        let loose = world.add_body(&crate_at([300.0, 0.0, 50.0]));
        let low = lowest(&mut world, hung);
        let (at, _) = world.pose(loose).expect("the body is in the world");
        assert!(low < -40.0 && at.z > 0.0, "hung body lowest {low}, loose body at {at:?}");
    }

    #[test]
    fn a_springy_hinge_turns_the_world_the_wanted_way_against_its_body() {
        let mut world = World::new([0.0; 3].into());
        let body = world.add_body(&crate_at([0.0; 3]));
        let kind = JointKind::Hinge(HingeDrive::Spring { angle: 0.5, stiffness: 2.0e5, damping: 2.0e4, motor: None });
        world.add_joint(&PlacedJoint { first: body, second: None, frames: [frame([0.0; 3]); 2], kind, collision: JointCollision::Kept });
        for _ in 0..240 {
            world.step(1.0 / 60.0);
        }
        let [x, y, z, w] = world.pose(body).expect("the body is in the world").1;
        let angle = 2.0 * x.atan2(w);
        assert!((angle + 0.5).abs() < 0.05 && y.abs() < 1e-3 && z.abs() < 1e-3, "turned {angle} rad, off axis {y} {z}");
    }

    #[test]
    fn a_hinge_counts_its_angle_from_the_pose_it_was_joined_in() {
        let mut world = World::new([0.0; 3].into());
        let (sin, cos) = 0.15f32.sin_cos();
        let body = world.add_body(&BodyParams { rotation: [sin, 0.0, 0.0, cos], ..crate_at([0.0; 3]) });
        let kind = JointKind::Hinge(HingeDrive::Spring { angle: 0.0, stiffness: 2.0e5, damping: 2.0e4, motor: None });
        world.add_joint(&PlacedJoint { first: body, second: None, frames: [frame([0.0; 3]); 2], kind, collision: JointCollision::Kept });
        for _ in 0..120 {
            world.step(1.0 / 60.0);
        }
        let [x, _, _, w] = world.pose(body).expect("the body is in the world").1;
        let angle = 2.0 * x.atan2(w);
        assert!((angle - 0.3).abs() < 0.02, "turned {angle} rad");
    }

    #[test]
    fn a_motor_beside_a_hinge_spring_turns_the_body_until_dropped() {
        let mut world = World::new([0.0; 3].into());
        let body = world.add_body(&crate_at([0.0; 3]));
        let motor = Some(HingeMotor { speed: 1.0, max_torque: 1.0e6 });
        let kind = JointKind::Hinge(HingeDrive::Spring { angle: 0.0, stiffness: 1.0, damping: 0.0, motor });
        let id = world.add_joint(&PlacedJoint { first: body, second: None, frames: [frame([0.0; 3]); 2], kind, collision: JointCollision::Kept });
        for _ in 0..60 {
            world.step(1.0 / 60.0);
        }
        let [x, _, _, w] = world.pose(body).expect("the body is in the world").1;
        let angle = 2.0 * x.atan2(w);
        assert!(angle.abs() > 0.5, "turned {angle} rad");
        world.set_joint_kind(id, JointKind::Hinge(HingeDrive::Free));
        assert!(world.side_motors.is_empty() && world.impulse_joints.len() == 1);
    }

    #[test]
    fn a_hinge_reads_the_angle_its_rewritten_motor_turned_it_through() {
        let mut world = World::new([0.0; 3].into());
        let (sin, cos) = 0.2f32.sin_cos();
        let body = world.add_body(&BodyParams { rotation: [sin, 0.0, 0.0, cos], ..crate_at([0.0; 3]) });
        let kind = JointKind::Hinge(HingeDrive::Free);
        let id = world.add_joint(&PlacedJoint { first: body, second: None, frames: [frame([0.0; 3]); 2], kind, collision: JointCollision::Kept });
        assert!(world.hinge_angle(id).is_some_and(|angle| angle.abs() < 1e-4));
        world.set_hinge_motor(id, Some(HingeMotor { speed: 1.0, max_torque: 1.0e6 }));
        for _ in 0..60 {
            world.step(1.0 / 60.0);
        }
        let angle = world.hinge_angle(id).expect("a hinge");
        assert!((angle - 1.0).abs() < 0.1, "turned {angle} rad");
    }

    #[test]
    fn a_driven_wheel_steers_through_full_turns_coasts_brakes_and_reverses() {
        let mut world = World::new([0.0; 3].into());
        let mut chassis = crate_at([0.0; 3]);
        chassis.mass = 1000.0;
        let first = world.add_body(&chassis);
        let second = world.add_body(&crate_at([0.0; 3]));
        let suspension = Suspension { rest: 0.0, travel: [-1.0, 1.0], stiffness: 95.0, damping: 20.0 };
        let kind = JointKind::CarWheel { suspension, steering: Steering::Held };
        let id = world.add_joint(&PlacedJoint { first, second: Some(second), frames: [frame([0.0; 3]); 2], kind, collision: JointCollision::Dropped });
        let mut control = crate::WheelControl { torque: 5000.0, speed: 12.0, brake: 0.0, steer: 0.35, gap: 0.2, steer_speed: 1.0, steer_torque: 50000.0 };
        let mut run = |control, steps| {
            world.wake(second);
            world.set_wheel_control(id, control);
            for _ in 0..steps {
                world.step(1.0 / 60.0);
            }
            world.wheel_state(id).unwrap()
        };
        let state = run(control, 150);
        assert!((state.angle - 0.35).abs() < 0.04, "angle {}", state.angle);
        assert!((state.spin - 12.0).abs() < 0.5, "spin {}", state.spin);
        control.torque = 0.0;
        assert!(run(control, 30).spin > 10.0);
        control.torque = -5000.0;
        control.brake = 5000.0;
        control.steer = 0.0;
        let stopped = run(control, 90);
        assert!(stopped.spin.abs() < 0.2 && stopped.angle.abs() < 0.04);
        control.brake = 0.0;
        assert!(run(control, 60).spin < -10.0);
        world.remove_joint(id);
        assert!(world.wheel_state(id).is_none());
    }

    #[test]
    fn zero_tensor_tire_keeps_axle_inertia_and_resists_sideways_tipping() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let chassis = world.add_body(&crate_at([0.0; 3]));
        let tire = world.add_body(&BodyParams {
            shapes: vec![Shape::Sphere(p2_math::Vector::ZERO, 40.0)], mass: 3.0, ..crate_at([0.0; 3])
        });
        let suspension = Suspension { rest: 0.0, travel: [-1.0, 1.0], stiffness: 95.0, damping: 20.0 };
        let kind = JointKind::CarWheel { suspension, steering: Steering::Held };
        let mut rotated = frame([0.0; 3]);
        rotated.axes[1] = [0.0, 0.0, 1.0].into();
        let id = world.add_joint(&PlacedJoint { first: chassis, second: Some(tire), frames: [rotated; 2], kind, collision: JointCollision::Dropped });
        world.set_tire_material(id, Some(crate::TireMaterial::default()));
        let inertia = |world: &World| world.bodies[tire.0].mass_properties().local_mprops.reconstruct_inertia_matrix();
        world.set_inertia(tire, [0.0; 6], None);
        let m = inertia(&world);
        assert!((m.z_axis.z - 25.0).abs() < 0.01 && (m.x_axis.x - 1920.0).abs() < 0.01 && (m.y_axis.y - 1920.0).abs() < 0.01);
        world.set_inertia(tire, [100.0, 0.0, 0.0, 100.0, 0.0, 100.0], None);
        assert!((inertia(&world).x_axis.x - 300.0).abs() < 0.01);
    }

    #[test]
    fn four_wheels_drive_turn_and_brake_at_different_tick_rates() {
        check_drive(None);
        check_drive(Some([0.0; 6]));
    }

    fn check_drive(tensor: Option<[f32; 6]>) {
        let mut distances = Vec::new();
        for hz in [30, 60, 120] {
            let mut world = World::new([0.0, 0.0, -950.0].into());
            let floor = [[-3000.0, -3000.0, 0.0], [3000.0, -3000.0, 0.0], [3000.0, 3000.0, 0.0], [-3000.0, 3000.0, 0.0]];
            world.add_static_mesh(&floor, vec![[0, 1, 2], [0, 2, 3]]).unwrap();
            let curb = Shape::Box([5.0, 150.0, 1.0].into());
            world.add_static_shape(&curb, [110.0, 0.0, 1.0].into(), [0.0, 0.0, 0.0, 1.0], Blocks::AllBodies).unwrap();
            let chassis = world.add_body(&BodyParams {
                shapes: vec![Shape::Box([45.0, 20.0, 5.0].into())], mass: 10.0, ..crate_at([0.0, 0.0, 45.0])
            });
            let suspension = Suspension { rest: 0.0, travel: [-10.0, 10.0], stiffness: 800.0, damping: 45.0 };
            let up = |at: [f32; 3]| JointFrame { anchor: at.into(), axes: [p2_math::Vector::new(0.0, 0.0, 1.0), p2_math::Vector::new(0.0, 1.0, 0.0)] };
            let wheels = [(35.0, 30.0), (35.0, -30.0), (-35.0, 30.0), (-35.0, -30.0)].map(|(x, y)| {
                let tire = world.add_body(&BodyParams { shapes: vec![Shape::Sphere(p2_math::Vector::ZERO, 12.0)], ..crate_at([x, y, 30.0]) });
                let steering = if x > 0.0 { Steering::Held } else { Steering::Locked };
                let joint = world.add_joint(&PlacedJoint {
                    first: chassis, second: Some(tire), frames: [up([x, y, -15.0]), up([0.0; 3])],
                    kind: JointKind::CarWheel { suspension, steering }, collision: JointCollision::Dropped,
                });
                world.set_tire_material(joint, Some(crate::TireMaterial {
                    friction: [1.5, 1.25], max_slip: [0.06, 0.04], min_slip: 0.001, slip_rate: 0.0005, softness: 0.005, ..Default::default()
                }));
                if let Some(tensor) = tensor {
                    world.set_inertia(tire, tensor, None);
                }
                joint
            });
            for tick in 0..hz * 4 {
                for id in wheels {
                    world.set_wheel_control(id, crate::WheelControl {
                        torque: 12000.0, speed: 15.0, brake: if tick >= 3 * hz { 30000.0 } else { 0.0 },
                        steer: if tick >= 2 * hz { 0.25 } else { 0.0 }, gap: 0.1, steer_speed: 1.0, steer_torque: 50000.0,
                    });
                }
                world.step(1.0 / hz as f32);
                if tick == hz / 30 - 1 {
                    assert!(wheels.iter().all(|&id| world.wheel_state(id).unwrap().slip.is_none()));
                }
                if tick == 2 * hz - 1 {
                    let at = world.pose(chassis).unwrap().0;
                    assert!(at.x > 155.0 && at.y.abs() < 5.0, "{hz} Hz, {at:?}");
                    distances.push(at.x);
                    for id in wheels {
                        let s = world.wheel_state(id).unwrap();
                        assert!(s.slip.is_some() && s.spin > 5.0 && s.height.abs() < 10.0, "{hz} Hz, spin {}, height {}, slip {:?}", s.spin, s.height, s.slip);
                    }
                }
            }
            let at = world.pose(chassis).unwrap().0;
            let speed = world.velocity(chassis).unwrap().size();
            assert!(at.y > 5.0 && speed < 40.0, "{hz} Hz, {at:?}, speed {speed}");
        }
        assert!(distances.iter().all(|x| (x - distances[0]).abs() < 1.0), "{distances:?}");
    }

    #[test]
    fn a_car_wheel_sags_on_its_suspension_until_the_spring_carries_its_weight() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let body = world.add_body(&crate_at([0.0; 3]));
        let up = JointFrame { anchor: [0.0; 3].into(), axes: [[0.0, 0.0, 1.0].into(), [0.0, 1.0, 0.0].into()] };
        let suspension = Suspension { rest: 0.0, travel: [-50.0, 50.0], stiffness: 95.0, damping: 20.0 };
        let kind = JointKind::CarWheel { suspension, steering: Steering::Locked };
        world.add_joint(&PlacedJoint { first: body, second: None, frames: [up; 2], kind, collision: JointCollision::Kept });
        for _ in 0..180 {
            world.step(1.0 / 60.0);
        }
        let (at, _) = world.pose(body).expect("the body is in the world");
        assert!((at.z + 10.0).abs() < 1.0 && at.x.abs() < 0.1 && at.y.abs() < 0.1, "{at:?}");
    }

    #[test]
    fn a_dormant_body_wakes_with_the_body_it_is_joined_to() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let awake = world.add_body(&crate_at([0.0; 3]));
        let dormant = world.add_body(&BodyParams { asleep: true, ..crate_at([0.0, 0.0, -40.0]) });
        let frames = [frame([0.0, 0.0, -20.0]), frame([0.0, 0.0, 20.0])];
        world.add_joint(&PlacedJoint { first: awake, second: Some(dormant), frames, kind: JointKind::BallSocket, collision: JointCollision::Dropped });
        for _ in 0..30 {
            world.step(1.0 / 60.0);
        }
        let (at, _) = world.pose(dormant).expect("the body is in the world");
        assert!(at.z < -100.0, "{at:?}");
    }

    #[test]
    fn a_still_hanging_body_loads_its_joint_with_its_weight() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let body = world.add_body(&crate_at([0.0; 3]));
        let frames = [frame([0.0, 0.0, 100.0]); 2];
        let id = world.add_joint(&PlacedJoint { first: body, second: None, frames, kind: JointKind::BallSocket, collision: JointCollision::Kept });
        for _ in 0..60 {
            world.step(1.0 / 60.0);
        }
        let [force, _] = world.joint_load(id).expect("the joint is in the world");
        assert!((force.size() - 950.0).abs() < 50.0, "{force:?}");
    }

    #[test]
    fn a_body_resting_on_a_joint_limit_loads_the_joint_with_its_weight() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let body = world.add_body(&crate_at([0.0; 3]));
        let up = JointFrame { anchor: [0.0; 3].into(), axes: [[0.0, 0.0, 1.0].into(), [0.0, 1.0, 0.0].into()] };
        let suspension = Suspension { rest: 0.0, travel: [-5.0, 5.0], stiffness: 0.0, damping: 1.0 };
        let kind = JointKind::CarWheel { suspension, steering: Steering::Locked };
        let id = world.add_joint(&PlacedJoint { first: body, second: None, frames: [up; 2], kind, collision: JointCollision::Kept });
        for _ in 0..120 {
            world.step(1.0 / 60.0);
        }
        let [force, _] = world.joint_load(id).expect("the joint is in the world");
        assert!((force.z - 950.0).abs() < 50.0 && force.x.abs() < 1.0 && force.y.abs() < 1.0, "{force:?}");
    }
}
