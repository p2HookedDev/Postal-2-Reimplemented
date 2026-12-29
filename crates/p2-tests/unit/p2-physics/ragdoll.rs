use super::*;

#[path = "ragdoll/piles.rs"]
mod piles;

#[test]
fn inertia_from_shapes_is_the_shapes_at_the_parts_mass() {
    let inertia = shapes_inertia(&[Shape::Sphere(p2_math::Vector::ZERO, 10.0)], 2.0).expect("a sphere has inertia");
    for axis in [inertia[0], inertia[3], inertia[5]] {
        assert!((axis - 0.4 * 2.0 * 100.0).abs() < 1e-3, "{inertia:?}");
    }
    assert_eq!(shapes_inertia(&[], 2.0), None);
}

fn floor(world: &mut World) {
    let vertices = [[-2000.0, -2000.0, 0.0], [2000.0, -2000.0, 0.0], [2000.0, 2000.0, 0.0], [-2000.0, 2000.0, 0.0]];
    world.add_static_mesh(&vertices, vec![[0, 1, 2], [0, 2, 3]]).unwrap();
}

fn limb(location: p2_math::Vector, velocity: p2_math::Vector) -> PartParams {
    PartParams {
        shapes: vec![Shape::Capsule([0.0; 3].into(), [40.0, 0.0, 0.0].into(), 5.0)],
        location,
        rotation: [0.0, 0.0, 0.0, 1.0],
        mass: 0.07,
        center_of_mass: [20.0, 0.0, 0.0].into(),
        inertia: [2.0, 0.0, 0.0, 10.0, 0.0, 10.0],
        velocity,
    }
}

fn hinge(angles: [f32; 2]) -> JointLimit {
    JointLimit::Hinge(Some(AngularLimit { angles, stiffness: 100.0, damping: 0.0 }))
}

fn cone(angles: [f32; 2], twist: Option<f32>) -> JointLimit {
    JointLimit::Cone { swing: Some(AngularLimit { angles, stiffness: 100.0, damping: 1.0 }), twist }
}

fn chain(height: f32, limit: JointLimit, velocity: p2_math::Vector) -> RagdollParams {
    let parts = (0..3).map(|i| limb([i as f32 * 40.0, 0.0, height].into(), velocity)).collect();
    let joints = (1..3)
        .map(|i| JointParams {
            child: i,
            parent: i - 1,
            child_anchor: [0.0; 3].into(),
            child_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
            parent_anchor: [40.0, 0.0, 0.0].into(),
            parent_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
            limit,
        })
        .collect();
    RagdollParams {
        parts,
        joints,
        no_collision: vec![[0, 1], [1, 2]],
        linear_damping: 0.2,
        angular_damping: 0.2,
        friction: 0.8,
        restitution: 0.0,
        asleep: false,
    }
}

fn swing_between(world: &World, parent: BodyId, child: BodyId) -> f32 {
    let axis = |id: BodyId| {
        let [x, y, z, w] = world.pose(id).unwrap().1;
        Rotation::from_xyzw(x, y, z, w) * Vector::X
    };
    axis(parent).dot(axis(child)).clamp(-1.0, 1.0).acos()
}

#[test]
fn blanket_exclusions_keep_joint_neighbours_and_initial_overlap() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
    params.no_collision.push([2, 0]);
    let ids = world.add_ragdoll(&params);
    assert!(world.hooks.disabled.contains(&body_pair(ids[0].0, ids[1].0)));
    assert!(!world.hooks.disabled.contains(&body_pair(ids[0].0, ids[2].0)));
    params.parts[2].location = params.parts[0].location;
    let folded = world.add_ragdoll(&params);
    assert!(world.hooks.disabled.contains(&body_pair(folded[0].0, folded[2].0)));
}

#[test]
fn separated_parts_stop_at_each_other_even_with_blanket_exclusions() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
    params.no_collision.push([0, 2]);
    params.joints.clear();
    params.parts[2].location = params.parts[0].location;
    params.parts[1].location.y = 100.0;
    let ids = world.add_ragdoll(&params);
    let pair = body_pair(ids[0].0, ids[2].0);
    world.step(crate::STEP);
    assert!(world.hooks.disabled.contains(&pair));
    world.set_pose(ids[2], [80.0, 0.0, 0.0].into(), params.parts[2].rotation);
    world.step(crate::STEP);
    assert!(!world.hooks.disabled.contains(&pair));
    world.set_velocity(ids[2], [-200.0, 0.0, 0.0].into());
    for _ in 0..60 {
        world.step(crate::STEP);
        let gap = world.center_of_mass(ids[2]).unwrap().x - world.center_of_mass(ids[0]).unwrap().x;
        assert!(gap > 48.0, "capsules passed through each other, gap {gap}");
    }
    assert!(world.velocity(ids[0]).unwrap().x < -10.0);
}

#[test]
fn exclusions_are_local_to_each_rig_and_removed_with_it() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
    params.no_collision = vec![[0, 2]];
    let a = world.add_ragdoll(&params);
    let b = world.add_ragdoll(&params);
    let pair = |i: BodyId, j: BodyId| body_pair(i.0, j.0);
    assert!(world.hooks.disabled.contains(&pair(a[0], a[2])));
    assert!(!world.hooks.disabled.contains(&pair(a[0], a[1])));
    assert!(!world.hooks.disabled.contains(&pair(a[0], b[2])));
    world.remove_ragdoll(&a);
    assert_eq!(world.hooks.disabled.len(), 1);
    assert!(world.hooks.disabled.contains(&pair(b[0], b[2])));
}

#[test]
fn a_diagonal_swing_stops_at_the_ellipse_not_the_box_corner() {
    let mut world = World::new([0.0; 3].into());
    let limit = cone([0.5, 0.5], Some(0.1));
    let bodies = world.add_ragdoll(&chain(0.0, limit, [0.0; 3].into()));
    world.set_spin(bodies[2], [0.0, 6.0, 6.0].into());
    let mut widest = 0.0_f32;
    for _ in 0..90 {
        world.step(1.0 / 60.0);
        widest = widest.max(swing_between(&world, bodies[1], bodies[2]));
    }
    let last = swing_between(&world, bodies[1], bodies[2]);
    assert!(widest < 0.65 && last < 0.53, "swung {widest} rad, ended at {last}; the box corner is 0.7");
}

fn origin(world: &World, id: BodyId) -> p2_math::Vector {
    world.pose(id).unwrap().0
}

#[test]
fn flung_corpse_lands_on_one_sided_ground() {
    for spin in [200.0_f32, 600.0, 1000.0] {
        let mut world = World::new([0.0, 0.0, -1500.0].into());
        let vertices = [[-4000.0, -4000.0, 0.0], [4000.0, -4000.0, 0.0], [4000.0, 4000.0, 0.0], [-4000.0, 4000.0, 0.0]];
        world.add_static_mesh(&vertices, vec![[0, 1, 2], [0, 2, 3]]).unwrap();
        let cone = cone([1.55, 1.55], Some(0.1));
        let mut params = chain(250.0, cone, [0.0; 3].into());
        params.parts = (0..6)
            .map(|i| {
                let side = if i % 2 == 0 { spin } else { -spin };
                let mut part = limb([i as f32 * 40.0, 0.0, 250.0].into(), [side, side * 0.5, -1000.0].into());
                part.inertia = shapes_inertia(&part.shapes, part.mass).unwrap();
                part
            })
            .collect();
        params.joints = (1..6)
            .map(|i| JointParams { child: i, parent: i - 1, ..params.joints[0].clone() })
            .collect();
        let bodies = world.add_ragdoll(&params);
        for _ in 0..120 {
            world.step(1.0 / 60.0);
        }
        for &b in &bodies {
            let z = origin(&world, b).z;
            assert!(z > -2.0, "spin {spin}: part at height {z}");
        }
    }
}

#[test]
fn chain_falls_holds_together_and_sleeps() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let cone = cone([0.7, 0.7], Some(0.3));
    let bodies = world.add_ragdoll(&chain(150.0, cone, [0.0; 3].into()));
    let mut slept = None;
    for frame in 0..300 {
        world.step(1.0 / 30.0);
        if slept.is_none() && bodies.iter().all(|&b| world.is_sleeping(b)) {
            slept = Some(frame);
        }
    }
    for pair in bodies.windows(2) {
        let (a, b) = (world.pose(pair[0]).unwrap(), origin(&world, pair[1]));
        let end = rotate(a.1, [40.0, 0.0, 0.0].into());
        let gap = (0..3).map(|i| (a.0[i] + end[i] - b[i]).powi(2)).sum::<f32>().sqrt();
        assert!(gap < 1.0, "joint gap {gap}");
    }
    for &b in &bodies {
        let z = origin(&world, b).z;
        assert!((3.0..12.0).contains(&z), "part at height {z}");
    }
    assert!(slept.is_some_and(|f| f < 240), "slept at frame {slept:?}");
}

#[test]
fn a_removed_body_leaves_its_ragdoll() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let cone = cone([0.7, 0.7], Some(0.3));
    let mut bodies = world.add_ragdoll(&chain(150.0, cone, [0.0; 3].into()));
    let removed = bodies.pop().unwrap();
    world.remove_body(removed);
    assert!(!world.is_ragdoll_part(removed.0));
    assert!(bodies.iter().all(|b| world.is_ragdoll_part(b.0)));
    for b in bodies {
        world.remove_body(b);
    }
    assert!(world.ragdolls.is_empty());
}

#[test]
fn a_resting_corpse_keeps_its_ground_contacts_to_wake_from() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let cone = cone([0.7, 0.7], Some(0.3));
    let bodies = world.add_ragdoll(&chain(30.0, cone, [0.0; 3].into()));
    for _ in 0..600 {
        world.step(1.0 / 60.0);
    }
    assert!(bodies.iter().all(|b| world.dormant.contains(&b.0)), "the chain never came to rest");
    let held = bodies
        .iter()
        .flat_map(|b| world.bodies[b.0].colliders())
        .flat_map(|&c| world.narrow_phase.contact_pairs_with(c))
        .flat_map(|pair| pair.manifolds())
        .map(|manifold| manifold.points.len())
        .sum::<usize>();
    assert!(held > 0, "the resting chain lost the ground contacts it lies on");
}

fn midget_shoulders(neck_radius: f32) -> RagdollParams {
    let mass = 0.0647;
    let part = |shapes: Vec<Shape>, location: [f32; 3]| {
        let inertia = shapes_inertia(&shapes, mass).unwrap_or([32.35, 0.0, 0.0, 32.35, 0.0, 32.35]);
        PartParams { shapes, location: location.into(), rotation: [0.0, 0.0, 0.0, 1.0], mass, center_of_mass: [0.0; 3].into(), inertia, velocity: [0.0; 3].into() }
    };
    let arm = |side: f32| Shape::Capsule([0.0; 3].into(), [0.0, side * 11.5, 0.0].into(), 4.0);
    let parts = vec![
        part(vec![Shape::Sphere([0.0; 3].into(), 15.0)], [0.0, 0.0, 100.0]),
        part(vec![Shape::Sphere([0.0; 3].into(), neck_radius)], [0.0, 0.0, 115.3]),
        part(vec![Shape::Sphere([0.0; 3].into(), 7.5)], [0.0, 0.0, 121.6]),
        part(Vec::new(), [0.0, 3.4, 115.3]),
        part(Vec::new(), [0.0, -3.4, 115.3]),
        part(vec![arm(1.0)], [0.0, 13.9, 115.3]),
        part(vec![arm(-1.0)], [0.0, -13.9, 115.3]),
    ];
    let joint = |child: usize, parent: usize, limit: JointLimit| {
        let offset = [0, 1, 2].map(|k| parts[child].location[k] - parts[parent].location[k]);
        JointParams {
            child,
            parent,
            child_anchor: [0.0; 3].into(),
            child_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
            parent_anchor: offset.into(),
            parent_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
            limit,
        }
    };
    let cone = cone([1.4, 0.4], Some(0.1));
    let joints = vec![
        joint(1, 0, hinge([-0.4, 0.4])),
        joint(2, 1, hinge([-0.4, 0.4])),
        joint(3, 1, hinge([-0.1, 0.1])),
        joint(4, 1, hinge([-0.1, 0.1])),
        joint(5, 3, cone),
        joint(6, 4, cone),
    ];
    let no_collision = vec![[0, 1], [0, 2], [1, 2], [1, 3], [1, 4], [3, 5], [4, 6]];
    RagdollParams { parts, joints, no_collision, linear_damping: 0.2, angular_damping: 0.2, friction: 0.8, restitution: 0.0, asleep: false }
}

#[test]
fn a_tiny_part_between_heavy_ones_keeps_its_hinges() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let bodies = world.add_ragdoll(&midget_shoulders(1.7));
    world.set_spin(bodies[2], [0.0, 3.0, 2.0].into());
    let (mut bent, mut fastest) = (0.0_f32, 0.0_f32);
    for _ in 0..240 {
        world.step(1.0 / 60.0);
        for (parent, child) in [(0, 1), (1, 2), (1, 3), (1, 4)] {
            bent = bent.max(swing_between(&world, bodies[parent], bodies[child]));
        }
        fastest = fastest.max(world.bodies.get(bodies[1].0).map_or(0.0, |body| body.angvel().length()));
    }
    assert!(bent < 0.4 && fastest < 30.0, "a hinge's axes came {bent} rad apart, the neck spun at {fastest} rad/s; unheld it was 1.6 rad and 82");
}

#[test]
fn hinge_bends_one_way_within_its_limits() {
    let hinge = hinge([0.0, 0.5]);
    let mut params = chain(500.0, hinge, [0.0; 3].into());
    params.parts.truncate(2);
    params.joints.truncate(1);
    params.linear_damping = 0.0;
    params.angular_damping = 0.0;
    for (spin, expected) in [(4.0, 0.5), (-4.0, 0.0)] {
        let mut world = World::new([0.0; 3].into());
        let bodies = world.add_ragdoll(&params);
        if let Some(body) = world.bodies.get_mut(bodies[1].0) {
            body.set_angvel(Vector::new(spin, 0.0, 0.0), true);
        }
        for _ in 0..30 {
            world.step(1.0 / 30.0);
        }
        let relative = Rotation::from_array(world.pose(bodies[0]).unwrap().1).inverse() * Rotation::from_array(world.pose(bodies[1]).unwrap().1);
        let (axis, angle) = relative.to_axis_angle();
        let signed = if axis.x < 0.0 { -angle } else { angle };
        assert!((signed - expected).abs() < 0.1, "spin {spin}: angle {signed}, expected {expected}");
    }
}

#[test]
fn ragdolls_stack_on_each_other_and_carry_props() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let cone = cone([0.7, 0.7], None);
    let mut low = chain(5.0, cone, [0.0; 3].into());
    for (i, part) in low.parts.iter_mut().enumerate() {
        part.location = [60.0, i as f32 * 40.0 - 60.0, 5.0].into();
        part.rotation = [0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];
    }
    world.add_ragdoll(&low);
    let high = world.add_ragdoll(&chain(60.0, cone, [0.0; 3].into()));
    let prop = world.add_body(&crate::BodyParams {
        shapes: vec![Shape::Box([40.0, 40.0, 5.0].into())],
        location: [60.0, 0.0, 150.0].into(),
        rotation: [0.0, 0.0, 0.0, 1.0],
        mass: 0.1,
        linear_damping: 0.0,
        angular_damping: 0.0,
        friction: 0.8,
        restitution: 0.0,
        bounce: crate::Bounce::Multiplied,
        asleep: false,
        stay_upright: false,
        allow_yaw: false,
        inertia: crate::Inertia::Shape,
        com_offset: p2_math::Vector::ZERO,
    });
    for _ in 0..180 {
        world.step(1.0 / 60.0);
    }
    let middle = world.center_of_mass(high[1]).unwrap()[2];
    assert!(middle > 10.0, "middle part at {middle}");
    let plate = origin(&world, prop)[2];
    assert!(plate > 12.0, "prop at {plate}");
}

#[test]
fn authored_masses_survive_large_joint_ratios() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let bodies = world.add_ragdoll(&uneven_chain(0.0));
    for (id, (mass, _)) in bodies.into_iter().zip(UNEVEN) {
        assert!((world.mass(id).unwrap() - mass).abs() < 1e-6);
    }
}

const UNEVEN: [(f32, f32); 4] = [(0.43, 435.0), (0.005, 0.05), (0.43, 435.0), (0.0027, 0.03)];

fn uneven_chain(height: f32) -> RagdollParams {
    let cone = cone([0.7, 0.7], Some(0.3));
    let mut params = chain(height, cone, [0.0; 3].into());
    params.parts.push(limb([120.0, 0.0, height].into(), [0.0; 3].into()));
    params.no_collision.push([2, 3]);
    params.joints.push(JointParams { child: 3, parent: 2, ..params.joints[0].clone() });
    for (part, (mass, inertia)) in params.parts.iter_mut().zip(UNEVEN) {
        part.mass = mass;
        part.inertia = [inertia, 0.0, 0.0, inertia, 0.0, inertia];
    }
    params
}

fn max_gap(world: &World, bodies: &[BodyId]) -> f32 {
    bodies
        .windows(2)
        .map(|pair| {
            let (a, b) = (world.pose(pair[0]).unwrap(), origin(world, pair[1]));
            let end = rotate(a.1, [40.0, 0.0, 0.0].into());
            (0..3).map(|i| (a.0[i] + end[i] - b[i]).powi(2)).sum::<f32>().sqrt()
        })
        .fold(0.0, f32::max)
}

#[test]
fn a_moving_ragdoll_has_intermediate_poses_between_solves() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let mut params = chain(0.0, JointLimit::Hinge(None), [120.0, 0.0, 0.0].into());
    params.linear_damping = 0.0;
    let bodies = world.add_ragdoll(&params);
    world.step(crate::STEP);
    let mut last = origin(&world, bodies[0]).x;
    for _ in 0..8 {
        world.step(crate::STEP / 4.0);
        let x = origin(&world, bodies[0]).x;
        assert!((x - last - 0.5).abs() < 0.001, "step from {last} to {x}");
        last = x;
    }
}

#[test]
fn traced_impulses_turn_the_part_without_changing_linear_momentum() {
    let run = |offset| {
        let mut world = World::new(p2_math::Vector::ZERO);
        let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
        params.parts.truncate(1);
        params.joints.clear();
        params.no_collision.clear();
        params.linear_damping = 0.0;
        let ids = world.add_ragdoll(&params);
        let id = ids[0];
        let at = world.center_of_mass(id).unwrap() + p2_math::Vector::new(0.0, offset, 0.0);
        for _ in 0..2 {
            world.set_ragdoll_velocity(&ids, p2_math::Vector::ZERO, false);
            world.queue_ragdoll_impulse(id, [1.0, 0.0, 0.0].into(), Some(at));
        }
        world.step(crate::STEP);
        let (velocity, spin) = world.part_motion(id).unwrap();
        assert!((velocity.x * world.mass(id).unwrap() - 2.0).abs() < 0.001);
        spin.z
    };
    assert!(run(0.0).abs() < 0.001);
    let edge = run(5.0);
    assert!(edge < 0.0);
    assert!((run(-5.0) + edge).abs() < 0.001);
    assert!((run(500.0) - edge).abs() < 0.001);
}

#[test]
fn traced_followup_preserves_launch_until_the_first_solve() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
    params.linear_damping = 0.0;
    let ids = world.add_ragdoll(&params);
    let launch = p2_math::Vector::new(-139.08842, 56.164143, 0.0);
    let followup = p2_math::Vector::new(-20.0, 20.0, -20.0);
    world.set_ragdoll_velocity(&ids, launch, false);
    world.queue_ragdoll_impulse(ids[0], [-50.0, 50.0, 0.0].into(), None);
    world.step(crate::STEP * 0.5);
    world.set_ragdoll_velocity(&ids, followup, true);
    world.queue_ragdoll_impulse(ids[1], [-50.0, 50.0, -50.0].into(), None);
    world.step(crate::STEP * 0.5);
    let momentum = ids.iter().map(|&id| world.velocity(id).unwrap() * world.mass(id).unwrap()).fold(p2_math::Vector::ZERO, |a, b| a + b);
    let expected = launch * 0.21 + p2_math::Vector::new(-100.0, 100.0, -50.0);
    assert!((momentum - expected).size() < 0.01, "{momentum:?}");
    world.set_ragdoll_velocity(&ids, followup, true);
    assert_eq!(world.velocity(ids[0]), Some(followup));
}

#[test]
fn a_second_pellet_changes_base_velocity_without_erasing_the_first_impulse() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let mut params = uneven_chain(0.0);
    params.linear_damping = 0.0;
    let bodies = world.add_ragdoll(&params);
    let x = |v| p2_math::Vector::new(v, 0.0, 0.0);
    world.set_ragdoll_velocity(&bodies, x(150.0), false);
    world.queue_ragdoll_impulse(bodies[0], x(50.0), None);
    assert!(!world.step_into(crate::STEP * 0.5, &mut Vec::new()));
    world.set_ragdoll_velocity(&bodies, x(20.0), false);
    world.queue_ragdoll_impulse(bodies[1], x(25.0), None);
    world.queue_ragdoll_impulse(bodies[1], x(25.0), None);
    let expected = 20.0 * UNEVEN.iter().map(|p| p.0).sum::<f32>() + 100.0;
    let momentum = |w: &World| bodies.iter().map(|&id| w.part_motion(id).unwrap().0.x * w.mass(id).unwrap()).sum::<f32>();
    assert!((momentum(&world) - expected).abs() < 0.01);
    for dt in [crate::STEP * 0.5, crate::STEP] {
        world.step(dt);
        assert!((momentum(&world) - expected).abs() < 0.01, "momentum {}", momentum(&world));
    }
}

#[test]
fn a_light_limb_shares_the_same_impulse_at_high_frame_rates() {
    let run = |frames| {
        let mut world = World::new(p2_math::Vector::ZERO);
        let bodies = world.add_ragdoll(&uneven_chain(0.0));
        world.queue_ragdoll_impulse(bodies[1], [0.0, 50.0, 0.0].into(), None);
        let mut steps = 0;
        for _ in 0..frames {
            if world.step_into(crate::STEP / frames as f32, &mut Vec::new()) {
                steps += 1;
                for &id in &bodies {
                    world.limit_speed(id, 1000.0);
                }
            }
        }
        assert_eq!(steps, 1);
        bodies.iter().map(|&id| world.velocity(id).unwrap().y * world.mass(id).unwrap()).sum::<f32>()
    };
    let momentum = run(1);
    assert!(momentum > 49.0, "delivered {momentum}");
    for frames in [2, 4] {
        assert_eq!(run(frames), momentum);
    }
}

#[test]
fn a_script_impulse_wakes_once_and_only_accelerates_the_selected_part() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let bodies = world.add_ragdoll(&uneven_chain(0.0));
    for &id in &bodies {
        world.sleep(id);
    }
    let velocity = p2_math::Vector::new(6.0, 0.0, 0.0);
    world.set_ragdoll_velocity(&bodies, velocity, false);
    assert_eq!(world.part_motion(bodies[1]), Some((velocity, p2_math::Vector::ZERO)));
    world.queue_ragdoll_impulse(bodies[1], [1.0, 0.0, 0.0].into(), None);
    assert_eq!(world.wakes, 1);
    for (i, &id) in bodies.iter().enumerate() {
        let expected = if i == 1 { velocity.x + 1.0 / UNEVEN[i].0 } else { velocity.x };
        assert!((world.part_motion(id).unwrap().0.x - expected).abs() < 0.001);
        assert_eq!(world.bodies[id.0].angvel(), Vector::ZERO);
    }
}

#[test]
fn off_diagonal_inertia_keeps_the_authored_principal_frame() {
    let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
    params.parts[0].inertia = [24.0, 2.0, 0.0, 32.0, 0.0, 40.0];
    let tensor = mass_properties(&params)[0].reconstruct_inertia_matrix();
    assert!((tensor - crate::bodies::symmetric_matrix(params.parts[0].inertia)).to_cols_array().iter().all(|v| v.abs() < 0.001));
}

#[test]
fn impulse_on_a_new_ragdoll_changes_its_velocity_at_once() {
    let mut world = World::new([0.0; 3].into());
    let bodies = world.add_ragdoll(&uneven_chain(0.0));
    world.apply_impulse(bodies[0], [0.0, 43.0, 0.0].into(), None);
    let v = world.velocity(bodies[0]).unwrap();
    let expected = 43.0 / world.mass(bodies[0]).unwrap();
    assert!((v[1] - expected).abs() < 0.1, "velocity {v:?}, expected {expected}");
}

#[test]
fn light_part_impulse_keeps_joints_together() {
    let mut world = World::new([0.0; 3].into());
    let bodies = world.add_ragdoll(&uneven_chain(0.0));
    world.apply_impulse(bodies[1], [0.0, 50.0, 0.0].into(), None);
    let mut gap = 0.0f32;
    for _ in 0..60 {
        world.step(1.0 / 60.0);
        gap = gap.max(max_gap(&world, &bodies));
        for &b in &bodies {
            world.limit_speed(b, 1000.0);
        }
    }
    let momentum: f32 = bodies.iter().map(|&b| world.velocity(b).unwrap()[1] * world.mass(b).unwrap()).sum();
    assert!(gap < 4.0, "joint gap {gap}");
    assert!((momentum - 50.0 * (-0.2f32).exp()).abs() < 1.0, "momentum {momentum}");
}

#[test]
fn uneven_chain_falls_at_gravity_and_rests_together() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let mut params = uneven_chain(300.0);
    params.linear_damping = 0.0;
    let bodies = world.add_ragdoll(&params);
    for _ in 0..31 {
        world.step(1.0 / 60.0);
    }
    let drop = 300.0 - origin(&world, bodies[0])[2];
    assert!((drop - 118.75).abs() < 3.0, "fell {drop}");
    let mut gap = 0.0f32;
    for _ in 0..240 {
        world.step(1.0 / 60.0);
        gap = gap.max(max_gap(&world, &bodies));
        for &b in &bodies {
            world.limit_speed(b, 1000.0);
        }
    }
    assert!(gap < 8.0, "joint gap {gap}");
    for &b in &bodies {
        let z = origin(&world, b)[2];
        assert!((3.0..12.0).contains(&z), "part at height {z}");
    }
}

#[test]
fn material_updates_reach_all_ragdoll_parts_without_waking_them() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let mut params = chain(20.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
    params.asleep = true;
    params.restitution = 0.25;
    let parts = world.add_ragdoll(&params);
    for (friction, restitution) in [(0.8, 0.25), (0.3, 0.6)] {
        if friction != params.friction {
            world.set_ragdoll_material(&parts, friction, restitution);
        }
        for &id in &parts {
            assert!(world.is_sleeping(id));
            for &handle in world.bodies[id.0].colliders() {
                let c = &world.colliders[handle];
                assert_eq!((c.friction(), c.restitution()), (friction, restitution));
            }
        }
    }
}

#[test]
fn a_bone_without_a_shape_does_not_make_a_disabled_rig_part_of_a_pile() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let mut rig = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
    let resting = world.add_ragdoll(&rig);
    for &part in &resting {
        world.sleep(part);
    }
    rig.parts[1].shapes.clear();
    let held = world.add_ragdoll(&rig);
    world.disable_ragdoll(&held);
    world.wake(resting[0]);
    assert!(resting.iter().all(|&part| !world.is_sleeping(part)));
    assert!(held.iter().all(|&part| world.is_sleeping(part)));
    for &part in &resting {
        world.sleep(part);
    }
    world.wake_ragdoll(&held);
    assert!(held.iter().all(|&part| !world.is_sleeping(part)));
    assert!(resting.iter().all(|&part| world.is_sleeping(part)));
}

#[test]
fn a_disabled_ragdoll_holds_still_without_collision_until_a_wake() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let cone = cone([0.7, 0.7], Some(0.3));
    let disabled = world.add_ragdoll(&chain(14.0, cone, [0.0; 3].into()));
    world.disable_ragdoll(&disabled);
    let held: Vec<p2_math::Vector> = disabled.iter().map(|&b| origin(&world, b)).collect();
    let falling = world.add_ragdoll(&chain(60.0, cone, [0.0; 3].into()));
    for _ in 0..90 {
        world.step(1.0 / 30.0);
    }
    for &b in &falling {
        let z = origin(&world, b).z;
        assert!(z < 12.0, "part at height {z} landed on the disabled ragdoll");
    }
    world.wake_ragdoll(&falling);
    world.step(1.0 / 30.0);
    assert!(disabled.iter().all(|&b| world.is_sleeping(b)));
    assert_eq!(disabled.iter().map(|&b| origin(&world, b)).collect::<Vec<_>>(), held);
    world.wake_ragdoll(&disabled);
    assert!(disabled.iter().all(|&b| !world.is_sleeping(b)));
}

fn rotate(q: [f32; 4], v: p2_math::Vector) -> p2_math::Vector {
    (Rotation::from_array(q) * Vector::from_array(v.into())).to_array().into()
}

fn slab(world: &mut World, thickness: f32) {
    const CELL: f32 = 64.0;
    const SIDE: u32 = 41;
    let half = (SIDE - 1) as f32 * CELL / 2.0;
    let grid = move |z: f32| (0..SIDE * SIDE).map(move |k| [(k % SIDE) as f32 * CELL - half, (k / SIDE) as f32 * CELL - half, z]);
    let vertices: Vec<[f32; 3]> = grid(0.0).chain(grid(-thickness)).collect();
    let under = SIDE * SIDE;
    let mut triangles = Vec::new();
    for j in 0..SIDE - 1 {
        for i in 0..SIDE - 1 {
            let [a, b, c, d] = [j * SIDE + i, j * SIDE + i + 1, (j + 1) * SIDE + i + 1, (j + 1) * SIDE + i];
            triangles.extend([[a, b, c], [a, c, d], [under + a, under + c, under + b], [under + a, under + d, under + c]]);
        }
    }
    world.add_static_mesh(&vertices, triangles).unwrap();
}

fn lowest_on_a_one_unit_slab(speed: f32) -> f32 {
    let cone = cone([0.7, 0.7], Some(0.3));
    let mut world = World::new([0.0, 0.0, -950.0].into());
    slab(&mut world, 1.0);
    let bodies = world.add_ragdoll(&chain(100.0, cone, [0.0, 0.0, -speed].into()));
    for _ in 0..300 {
        world.step(1.0 / 60.0);
    }
    bodies
        .iter()
        .flat_map(|&b| {
            let (location, rotation) = world.pose(b).unwrap();
            [[0.0; 3], [40.0, 0.0, 0.0]].map(|end| location.z + rotate(rotation, end.into()).z)
        })
        .fold(f32::MAX, f32::min)
}

#[test]
fn a_corpse_started_under_a_slope_is_lifted_onto_it() {
    let rise = 15f32.to_radians().tan();
    let mut world = World::new([0.0, 0.0, -1500.0].into());
    let vertices = [-2000.0f32, 2000.0].map(|x| [[x, -2000.0, x * rise], [x, 2000.0, x * rise]]);
    world.add_static_mesh(&[vertices[0][0], vertices[1][0], vertices[1][1], vertices[0][1]], vec![[0, 1, 2], [0, 2, 3]]).unwrap();
    let cone = cone([0.7, 0.7], Some(0.3));
    let bodies = world.add_ragdoll(&chain(10.0, cone, [0.0; 3].into()));
    for &b in &bodies {
        let (location, rotation) = world.pose(b).unwrap();
        for end in [[0.0; 3], [40.0, 0.0, 0.0]] {
            let p = location + rotate(rotation, end.into());
            assert!(p.z >= p.x * rise, "an axis end starts {} under the slope", p.x * rise - p.z);
        }
    }
}

#[test]
fn light_limbs_dropped_on_a_one_unit_slab_stay_on_top() {
    let lowest = lowest_on_a_one_unit_slab(0.0);
    assert!(lowest >= 0.0, "an axis end rests {lowest} under the top face");
}

#[test]
fn light_limbs_thrown_onto_a_one_unit_slab_stay_on_top() {
    for speed in [600.0, 1200.0] {
        let lowest = lowest_on_a_one_unit_slab(speed);
        assert!(lowest >= 0.0, "thrown at {speed}: an axis end rests {lowest} under the top face");
    }
}
