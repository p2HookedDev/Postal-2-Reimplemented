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
