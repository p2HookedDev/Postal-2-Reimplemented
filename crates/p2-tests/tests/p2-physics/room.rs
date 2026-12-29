use p2_physics::{BodyId, BodyParams, Bounce, JointLimit, JointParams, PartParams, RagdollParams, Shape, World};

const GRAVITY: [f32; 3] = [0.0, 0.0, -950.0];
const HALF: [f32; 3] = [300.0, 300.0, 150.0];
const MAX_SPEED: f32 = 1000.0;
const STEP: f32 = 1.0 / 60.0;

fn room() -> World {
    let mut world = World::new(GRAVITY.into());
    let [x, y, z] = HALF;
    let walls: [[[f32; 3]; 4]; 6] = [
        [[-x, -y, -z], [x, -y, -z], [x, y, -z], [-x, y, -z]],
        [[-x, -y, z], [-x, y, z], [x, y, z], [x, -y, z]],
        [[-x, -y, -z], [-x, y, -z], [-x, y, z], [-x, -y, z]],
        [[x, -y, -z], [x, -y, z], [x, y, z], [x, y, -z]],
        [[-x, -y, -z], [-x, -y, z], [x, -y, z], [x, -y, -z]],
        [[-x, y, -z], [x, y, -z], [x, y, z], [-x, y, z]],
    ];
    let vertices: Vec<[f32; 3]> = walls.iter().flatten().copied().collect();
    let triangles = (0..6u32).flat_map(|w| [[w * 4, w * 4 + 1, w * 4 + 2], [w * 4, w * 4 + 2, w * 4 + 3]]).collect();
    world.add_static_mesh(&vertices, triangles).unwrap();
    world
}

fn add_slab(world: &mut World, near: f32, far: f32) {
    let (y, z) = (HALF[1], HALF[2]);
    let vertices = [[near, -y, -z], [near, -y, z], [near, y, z], [near, y, -z], [far, -y, -z], [far, y, -z], [far, y, z], [far, -y, z]];
    world.add_static_mesh(&vertices, vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]]).unwrap();
}

fn outside(p: p2_math::Vector) -> f32 {
    (0..3).map(|i| p[i].abs() - HALF[i]).fold(f32::MIN, f32::max)
}

fn test_part(shape: Shape, location: p2_math::Vector, rotation: [f32; 4], length: f32) -> PartParams {
    let mass = 0.05;
    let inertia = p2_physics::shapes_inertia(std::slice::from_ref(&shape), mass).unwrap();
    PartParams { shapes: vec![shape], location, rotation, mass, center_of_mass: [length / 2.0, 0.0, 0.0].into(), inertia, velocity: [0.0; 3].into() }
}

fn corpse(at: [f32; 3]) -> RagdollParams {
    const BONES: [(usize, [f32; 3], f32, f32); 10] = [
        (0, [0.0; 3], 12.0, 9.0),
        (0, [12.0, 0.0, 0.0], 18.0, 8.0),
        (1, [18.0, 0.0, 0.0], 0.0, 6.0),
        (1, [15.0, 10.0, 0.0], 13.0, 3.5),
        (3, [13.0, 0.0, 0.0], 13.0, 3.0),
        (1, [15.0, -10.0, 0.0], 13.0, 3.5),
        (5, [13.0, 0.0, 0.0], 13.0, 3.0),
        (0, [0.0, 6.0, 0.0], -20.0, 5.0),
        (7, [-20.0, 0.0, 0.0], -20.0, 4.0),
        (0, [0.0, -6.0, 0.0], -20.0, 5.0),
    ];
    let mut origins = [[0.0f32; 3]; 10];
    let mut parts = Vec::new();
    let mut joints = Vec::new();
    for (i, &(parent, offset, length, radius)) in BONES.iter().enumerate() {
        origins[i] = [0, 1, 2].map(|k| origins[parent][k] + offset[k]);
        let shape = if length == 0.0 { Shape::Sphere([0.0; 3].into(), radius) } else { Shape::Capsule([0.0; 3].into(), [length, 0.0, 0.0].into(), radius) };
        parts.push(test_part(shape, [0, 1, 2].map(|k| at[k] + origins[i][k]).into(), [0.0, 0.0, 0.0, 1.0], length));
        if i > 0 {
            joints.push(JointParams {
                child: i,
                parent,
                child_anchor: [0.0; 3].into(),
                child_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
                parent_anchor: offset.into(),
                parent_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
                limit: JointLimit::Cone { swing: Some(p2_physics::AngularLimit { angles: [1.3, 1.3], stiffness: 100.0, damping: 1.0 }), twist: Some(0.4) },
            });
        }
    }
    let no_collision = joints.iter().map(|j| [j.child, j.parent]).collect();
    RagdollParams { parts, joints, no_collision, linear_damping: 0.2, angular_damping: 0.2, friction: 0.3, restitution: 0.0, asleep: false }
}

struct Lcg(u32);

impl Lcg {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
        ((self.0 >> 16) & 0x7fff) as f32 / 16383.5 - 1.0
    }
}

fn step(world: &mut World, bodies: &[BodyId], frame: f32) {
    world.step(frame);
    for &id in bodies {
        world.limit_speed(id, MAX_SPEED);
    }
}

fn centres(world: &World, bodies: &[BodyId]) -> Vec<p2_math::Vector> {
    bodies.iter().map(|&b| world.center_of_mass(b).unwrap()).collect()
}

fn deepest(world: &World, bodies: &[BodyId]) -> f32 {
    centres(world, bodies).into_iter().map(outside).fold(f32::MIN, f32::max)
}

fn length(v: p2_math::Vector) -> f32 {
    v.dot(v).sqrt()
}

#[test]
fn limbs_started_through_a_wall_come_back() {
    for frame in [STEP, 0.05] {
        let mut world = room();
        let bodies = world.add_ragdoll(&corpse([HALF[0] - 25.0, 0.0, -HALF[2] + 30.0]));
        for _ in 0..(3.0 / frame) as u32 {
            step(&mut world, &bodies, frame);
        }
        let depth = deepest(&world, &bodies);
        assert!(depth < 0.0, "frame {frame}: a part is {depth} outside");
    }
}

#[test]
fn limbs_started_through_a_thin_wall_come_back_without_a_fling() {
    for thickness in [64.0, 0.0] {
        let (near, far) = (100.0 - thickness, 100.0);
        let mut world = room();
        add_slab(&mut world, near, far);
        let bodies = world.add_ragdoll(&corpse([near - 20.0, 0.0, -HALF[2] + 30.0]));
        let mut top = 0.0f32;
        for _ in 0..240 {
            step(&mut world, &bodies, STEP);
            top = bodies.iter().map(|&b| length(world.velocity(b).unwrap())).fold(top, f32::max);
        }
        let past = centres(&world, &bodies).into_iter().map(|p| p[0] - near).fold(f32::MIN, f32::max);
        assert!(past < 0.0, "thickness {thickness}: a part is {past} past the wall");
        assert!(top < 600.0, "thickness {thickness}: top speed {top}");
    }
}

#[test]
fn hard_kicks_in_a_corner_stay_in_the_room() {
    for seed in 1..=20 {
        let mut rng = Lcg(seed * 7919);
        let mut world = room();
        let bodies = world.add_ragdoll(&corpse([HALF[0] - 60.0, HALF[1] - 40.0, -HALF[2] + 20.0]));
        for frame in 0..240 {
            if frame % 12 == 0 && frame < 120 {
                let body = bodies[(rng.unit().abs() * 9.0) as usize];
                world.apply_impulse(body, [300.0, 300.0 * rng.unit().abs(), -300.0 * rng.unit().abs()].into(), None);
            }
            step(&mut world, &bodies, STEP);
        }
        let depth = deepest(&world, &bodies);
        assert!(depth < 0.0, "seed {seed}: a part is {depth} outside");
    }
}

#[test]
fn a_corpse_fired_at_a_thin_wall_stays_on_its_side() {
    for frame in [STEP, 0.05] {
        let (near, far) = (92.0, 100.0);
        let mut world = room();
        add_slab(&mut world, near, far);
        let bodies = world.add_ragdoll(&corpse([near - 60.0, 0.0, 0.0]));
        for &b in &bodies {
            world.set_velocity(b, [20000.0, 0.0, 0.0].into());
        }
        for _ in 0..(1.0 / frame) as u32 {
            world.step(frame);
        }
        let past = centres(&world, &bodies).into_iter().map(|p| p[0] - near).fold(f32::MIN, f32::max);
        assert!(past < 0.0, "frame {frame}: a part is {past} past the wall");
    }
}

fn settled_pile(world: &mut World, count: usize) -> Vec<BodyId> {
    let all: Vec<_> = dropped_corpses(world, count, -HALF[2]).into_iter().flatten().collect();
    for _ in 0..1200 {
        world.step(STEP);
    }
    all
}

#[test]
fn a_passing_mover_only_wakes_a_corpse_when_it_reaches_it() {
    let mut world = room();
    let parts = settled_pile(&mut world, 1);
    assert!(asleep(&world, &parts));
    let before = centres(&world, &parts);
    let top = before.iter().map(|p| p.z).fold(f32::MIN, f32::max);
    let rotation = [0.0, 0.0, 0.0, 1.0];
    let start = [before[0].x, before[0].y, top + 36.0];
    let mover = world.add_mover(&[Shape::Sphere([0.0; 3].into(), 16.0)], start.into(), rotation).unwrap();
    let mut peak = 0.0f32;
    for frame in 0..180 {
        world.move_mover(mover, [start[0] + (frame as f32 * 0.1).sin(), start[1], start[2]].into(), rotation);
        world.step(STEP);
        for (&part, &at) in parts.iter().zip(&before) {
            peak = peak.max((world.center_of_mass(part).unwrap() - at).size());
        }
    }
    assert!(asleep(&world, &parts) && peak == 0.0, "peak displacement {peak}, wakes {}", world.wakes);
    world.move_mover(mover, [start[0], start[1], before[0].z + 23.0].into(), rotation);
    world.step(STEP);
    assert!(!asleep(&world, &parts));
}

#[test]
fn a_pile_of_corpses_goes_to_sleep() {
    for count in [2, 3, 5, 8] {
        let mut world = room();
        let all = settled_pile(&mut world, count);
        let awake = all.iter().filter(|&&b| !world.is_sleeping(b)).count();
        assert_eq!(awake, 0, "{count} corpses: {awake} of {} parts awake", all.len());
    }
}

#[test]
fn a_kick_moves_a_sleeping_pile_at_full_strength() {
    let mut world = room();
    let all = settled_pile(&mut world, 8);
    let before = centres(&world, &all);
    world.apply_impulse(all[0], [0.0, 0.0, 60.0].into(), None);
    world.step(STEP);
    assert!(!world.is_sleeping(all[0]));
    for _ in 0..10 {
        world.step(STEP);
    }
    let moved = centres(&world, &all).into_iter().zip(before).map(|(now, then)| length(now - then)).fold(0.0, f32::max);
    assert!(moved > 10.0, "the most any part moved is {moved}");
}

fn q_axis(axis: [f32; 3], angle: f32) -> [f32; 4] {
    let (s, c) = (angle / 2.0).sin_cos();
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}

fn kneeling(sink: f32) -> RagdollParams {
    let floor = -HALF[2];
    let upright = q_axis([0.0, 1.0, 0.0], -std::f32::consts::FRAC_PI_2);
    let flat = [0.0, 0.0, 0.0, 1.0];
    let (knee, hip) = (floor - sink, floor - sink + 36.0);
    let bones: [(usize, [f32; 3], [f32; 3], [f32; 4], f32, f32); 11] = [
        (0, [0.0; 3], [0.0, 0.0, hip], upright, 20.0, 12.0),
        (0, [20.0, 0.0, 0.0], [0.0, 0.0, hip + 20.0], upright, 30.0, 12.0),
        (1, [30.0, 0.0, 0.0], [0.0, 0.0, hip + 50.0], upright, 0.0, 9.0),
        (1, [26.0, 16.0, 0.0], [0.0, 16.0, hip + 46.0], upright, 22.0, 5.0),
        (3, [22.0, 0.0, 0.0], [0.0, 16.0, hip + 68.0], upright, 22.0, 4.0),
        (1, [26.0, -16.0, 0.0], [0.0, -16.0, hip + 46.0], upright, 22.0, 5.0),
        (5, [22.0, 0.0, 0.0], [0.0, -16.0, hip + 68.0], upright, 22.0, 4.0),
        (0, [0.0, 9.0, 0.0], [0.0, 9.0, hip], upright, -36.0, 7.0),
        (7, [-36.0, 0.0, 0.0], [0.0, 9.0, knee], flat, -36.0, 5.0),
        (0, [0.0, -9.0, 0.0], [0.0, -9.0, hip], upright, -36.0, 7.0),
        (9, [-36.0, 0.0, 0.0], [0.0, -9.0, knee], flat, -36.0, 5.0),
    ];
    let mut parts = Vec::new();
    let mut joints = Vec::new();
    for (i, &(parent, anchor, location, rotation, length, radius)) in bones.iter().enumerate() {
        let shape = if length == 0.0 { Shape::Sphere([0.0; 3].into(), radius) } else { Shape::Capsule([0.0; 3].into(), [length, 0.0, 0.0].into(), radius) };
        parts.push(test_part(shape, location.into(), rotation, length));
        if i > 0 {
            joints.push(JointParams {
                child: i,
                parent,
                child_anchor: [0.0; 3].into(),
                child_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
                parent_anchor: anchor.into(),
                parent_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
                limit: JointLimit::Cone { swing: Some(p2_physics::AngularLimit { angles: [1.8, 1.8], stiffness: 100.0, damping: 1.0 }), twist: Some(0.4) },
            });
        }
    }
    let no_collision = joints.iter().map(|j| [j.child, j.parent]).collect();
    RagdollParams { parts, joints, no_collision, linear_damping: 0.2, angular_damping: 0.2, friction: 0.3, restitution: 0.0, asleep: false }
}

#[test]
fn a_kneeling_corpse_is_not_thrown() {
    for sink in [-6.0, -2.0, 0.0, 2.0, 4.0, 6.0, 8.0, 12.0, 20.0] {
        let mut world = room();
        let bodies = world.add_ragdoll(&kneeling(sink));
        let start = centres(&world, &bodies);
        let (mut top, mut rise) = (0.0f32, 0.0f32);
        for _ in 0..240 {
            step(&mut world, &bodies, STEP);
            top = bodies.iter().map(|&b| length(world.velocity(b).unwrap())).fold(top, f32::max);
            rise = centres(&world, &bodies).iter().zip(&start).map(|(now, then)| now[2] - then[2]).fold(rise, f32::max);
        }
        let lowest = centres(&world, &bodies).iter().map(|p| p[2] + HALF[2]).fold(f32::MAX, f32::min);
        assert!(top < 600.0, "sink {sink}: top speed {top}");
        assert!(rise < 60.0, "sink {sink}: a part rose {rise}");
        assert!(lowest > 0.0, "sink {sink}: a part is {lowest} above the floor");
    }
}

#[test]
fn a_prop_with_its_origin_under_the_floor_stays_on_it() {
    let floor = -HALF[2];
    let mut world = room();
    let corners: Vec<[f32; 3]> = (0..8).map(|i| [if i & 1 == 0 { -20.0 } else { 20.0 }, if i & 2 == 0 { -20.0 } else { 20.0 }, if i & 4 == 0 { 10.0 } else { 50.0 }]).collect();
    let prop = world.add_body(&BodyParams {
        shapes: vec![Shape::Hull(corners)],
        location: [0.0, 0.0, floor - 9.0].into(),
        rotation: [0.0, 0.0, 0.0, 1.0],
        mass: 1.0,
        linear_damping: 0.1,
        angular_damping: 0.1,
        friction: 0.7,
        restitution: 0.0,
        bounce: Bounce::Multiplied,
        asleep: false,
        stay_upright: false,
        allow_yaw: false,
        inertia: p2_physics::Inertia::Shape,
        com_offset: p2_math::Vector::ZERO,
    });
    for _ in 0..180 {
        world.step(STEP);
    }
    let origin = world.pose(prop).unwrap().0[2] - floor;
    assert!((-14.0..0.0).contains(&origin), "the origin ended {origin} from the floor");
}

#[test]
fn a_ball_dropped_into_an_open_cabin_mover_lands_inside() {
    let (r, h) = (100.0, 120.0);
    let quad = |q: [[f32; 3]; 4]| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]];
    let triangles: Vec<[[f32; 3]; 3]> = [
        [[-r, -r, 0.0], [r, -r, 0.0], [r, r, 0.0], [-r, r, 0.0]],
        [[-r, -r, 0.0], [-r, r, 0.0], [-r, r, h], [-r, -r, h]],
        [[r, -r, 0.0], [r, -r, h], [r, r, h], [r, r, 0.0]],
        [[-r, -r, 0.0], [-r, -r, h], [r, -r, h], [r, -r, 0.0]],
        [[-r, r, 0.0], [r, r, 0.0], [r, r, h], [-r, r, h]],
    ]
    .into_iter()
    .flat_map(quad)
    .collect();
    let mut world = World::new(GRAVITY.into());
    world.add_mover(&[Shape::Mesh(triangles)], [0.0; 3].into(), [0.0, 0.0, 0.0, 1.0]).unwrap();
    let ball = world.add_body(&BodyParams {
        shapes: vec![Shape::Sphere([0.0; 3].into(), 10.0)],
        location: [0.0, 0.0, 200.0].into(),
        rotation: [0.0, 0.0, 0.0, 1.0],
        mass: 1.0,
        linear_damping: 0.1,
        angular_damping: 0.1,
        friction: 0.7,
        restitution: 0.0,
        bounce: Bounce::Multiplied,
        asleep: false,
        stay_upright: false,
        allow_yaw: false,
        inertia: p2_physics::Inertia::Shape,
        com_offset: p2_math::Vector::ZERO,
    });
    for _ in 0..120 {
        world.step(STEP);
    }
    let z = world.pose(ball).unwrap().0[2];
    assert!((5.0..20.0).contains(&z), "the ball rests at {z}, not on the cabin floor");
}

#[test]
fn a_body_with_half_gravity_falls_half_as_far() {
    let mut world = World::new(GRAVITY.into());
    let ball = |world: &mut World, x: f32| {
        world.add_body(&BodyParams {
            shapes: vec![Shape::Sphere([0.0; 3].into(), 10.0)],
            location: [x, 0.0, 0.0].into(),
            rotation: [0.0, 0.0, 0.0, 1.0],
            mass: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            friction: 0.0,
            restitution: 0.0,
            bounce: Bounce::Multiplied,
            asleep: false,
            stay_upright: false,
            allow_yaw: false,
            inertia: p2_physics::Inertia::Shape,
            com_offset: p2_math::Vector::ZERO,
        })
    };
    let (full, half) = (ball(&mut world, 0.0), ball(&mut world, 100.0));
    world.set_gravity_scale(half, 0.5);
    for _ in 0..30 {
        world.step(STEP);
    }
    let drop = |id: BodyId| -world.pose(id).unwrap().0[2];
    assert!((drop(half) / drop(full) - 0.5).abs() < 0.02, "{} {}", drop(full), drop(half));
}

#[test]
fn a_pile_goes_to_sleep_when_the_frame_times_vary() {
    let mut world = room();
    let all: Vec<_> = dropped_corpses(&mut world, 5, -HALF[2]).into_iter().flatten().collect();
    let mut random = Lcg(7);
    let mut time = 0.0;
    while time < 15.0 {
        let frame = 0.010 + random.unit() * 0.002;
        step(&mut world, &all, frame);
        time += frame;
    }
    let awake = all.iter().filter(|&&b| !world.is_sleeping(b)).count();
    assert_eq!(awake, 0, "{awake} of {} parts awake", all.len());
}

fn dropped_corpses(world: &mut World, count: usize, floor: f32) -> Vec<Vec<BodyId>> {
    (0..count).map(|i| world.add_ragdoll(&corpse([(i % 3) as f32 * 8.0, (i / 3) as f32 * 8.0, floor + 30.0 + i as f32 * 25.0]))).collect()
}

fn asleep(world: &World, corpse: &[BodyId]) -> bool {
    corpse.iter().all(|&b| world.is_sleeping(b))
}

#[test]
fn a_pile_rides_a_lift_settles_again_and_takes_a_hit() {
    for hz in [30, 60, 144, 267] {
        for incline in [0.0, 0.06] {
            check_lift_pile(hz, incline);
        }
    }
}

fn check_lift_pile(hz: usize, incline: f32) {
    use p2_math::Vector;

    let mut world = World::with_threads(GRAVITY.into(), 1);
    let dt = 1.0 / hz as f32;
    let rise = 60.0;
    let normal = Vector::new(incline.sin(), 0.0, incline.cos());
    let rotation = q_axis([0.0, 1.0, 0.0], incline);
    let start = normal * -20.0;
    let lift = world.add_mover(&[Shape::Box([400.0, 400.0, 20.0].into())], start, rotation).unwrap();
    let pile: Vec<_> = dropped_corpses(&mut world, 5, 0.0).into_iter().flatten().collect();
    let advance = |world: &mut World| {
        step(world, &pile, dt);
        let platform = world.pose(lift).unwrap().0;
        for &part in &pile {
            let centre = world.center_of_mass(part).unwrap();
            assert!((centre - platform).dot(normal) >= 20.0, "{hz} Hz, slope {incline}, centre below the lift at {centre:?}");
        }
    };
    for _ in 0..15 * hz {
        advance(&mut world);
    }
    assert!(asleep(&world, &pile), "{hz} Hz, slope {incline}, before lift");
    let base = centres(&world, &pile);
    let mut previous: Vec<_> = pile.iter().map(|&id| world.pose(id).unwrap().0).collect();
    for frame in 1..=hz {
        world.move_mover(lift, start + Vector::new(0.0, 0.0, rise * frame as f32 / hz as f32), rotation);
        advance(&mut world);
        for (&part, last) in pile.iter().zip(&mut previous) {
            let shown = world.pose(part).unwrap().0;
            let travel = (shown - *last).size();
            assert!(travel < 3.0 * rise * dt, "{hz} Hz, slope {incline}, frame {frame}, jump {travel}");
            *last = shown;
        }
    }
    assert!(!asleep(&world, &pile), "{hz} Hz, slope {incline}, moving");
    for _ in 0..15 * hz {
        advance(&mut world);
    }
    assert!(asleep(&world, &pile), "{hz} Hz, slope {incline}, after lift");
    for (from, to) in base.into_iter().zip(centres(&world, &pile)) {
        assert!((to.z - from.z - rise).abs() < rise * 0.5, "{hz} Hz, slope {incline}, from {from:?} to {to:?}");
    }

    let above = world.center_of_mass(pile[0]).unwrap() + Vector::new(0.0, 0.0, 170.0);
    let ray = Vector::new(0.0, 0.0, -340.0);
    let hit = world.parts(&pile).segment_hit(above, above + ray).unwrap();
    let from = world.center_of_mass(hit.body).unwrap();
    world.queue_ragdoll_impulse(hit.body, Vector::new(0.0, 0.0, 12.0), Some(above + ray * hit.time));
    assert!(!world.is_sleeping(hit.body));
    let mut peak = 0.0f32;
    for _ in 0..hz {
        step(&mut world, &pile, dt);
        peak = peak.max((world.center_of_mass(hit.body).unwrap() - from).size());
    }
    assert!(peak > 0.3, "{hz} Hz, slope {incline}, hit moved part {peak}");
}

#[test]
fn corpses_of_a_pile_fall_asleep_one_by_one() {
    let mut world = room();
    let corpses = dropped_corpses(&mut world, 5, -HALF[2]);
    let mut some_before_all = false;
    for _ in 0..1200 {
        world.step(STEP);
        let resting = corpses.iter().filter(|corpse| asleep(&world, corpse)).count();
        some_before_all |= resting > 0 && resting < corpses.len();
    }
    assert!(some_before_all, "no corpse slept before the whole pile did");
    assert!(corpses.iter().all(|corpse| asleep(&world, corpse)));
}

#[test]
fn waking_one_part_wakes_the_sleeping_corpses_piled_with_it() {
    let mut world = room();
    let piled: Vec<Vec<BodyId>> = [0.0, 10.0].iter().map(|&x| world.add_ragdoll(&corpse([x, 0.0, 0.0]))).collect();
    let apart = world.add_ragdoll(&corpse([200.0, 0.0, 0.0]));
    for &part in piled.iter().flatten().chain(&apart) {
        world.sleep(part);
    }
    world.wake(piled[0][0]);
    let asleep_in_pile = piled.iter().flatten().filter(|&&b| world.is_sleeping(b)).count();
    assert_eq!(asleep_in_pile, 0, "{asleep_in_pile} parts of the pile still sleep");
    assert!(asleep(&world, &apart), "a corpse away from the pile woke");
}

#[test]
fn a_corpse_trembling_in_place_goes_to_rest() {
    let mut world = room();
    let parts = world.add_ragdoll(&corpse([0.0, 0.0, -HALF[2] + 30.0]));
    for step in 0..600 {
        if step >= 60 {
            let spin = if step % 2 == 0 { 2.0 } else { -2.0 };
            world.set_spin(parts[0], [0.0, 0.0, spin].into());
        }
        world.step(STEP);
    }
    let awake = parts.iter().filter(|&&b| !world.is_sleeping(b)).count();
    assert_eq!(awake, 0, "{awake} of {} parts awake", parts.len());
}

#[test]
fn isolated_falls_settle_without_waking_again() {
    for offset in [0.0, 30000.0, 75000.0] {
        check_isolated_falls(offset);
    }
}

fn check_isolated_falls(offset: f32) {
    let mut rng = Lcg(22);
    let floor = [[-900., -900., 0.], [900., -900., 0.], [900., 900., 0.], [-900., 900., 0.]].map(|[x, y, z]| [x + offset, y + offset, z]);
    let mut rig = corpse([offset, offset, 70.0]);
    rig.friction = 0.5;
    rig.restitution = 0.3;
    for case in 0..32 {
        let mut world = World::new(GRAVITY.into());
        world.add_static_mesh(&floor, vec![[0, 1, 2], [0, 2, 3]]).unwrap();
        let parts = world.add_ragdoll(&rig);
        let impulse = [(); 3].map(|_| rng.unit() * 16.0);
        world.apply_impulse(parts[case % parts.len()], impulse.into(), None);
        let mut sleeping = false;
        for _ in 0..480 {
            step(&mut world, &parts, STEP);
            let resting = asleep(&world, &parts);
            assert!(!sleeping || resting, "fall {case} at {offset} woke without a hit");
            sleeping = resting;
        }
        assert!(sleeping, "fall {case} at {offset} never settled");
    }
}
