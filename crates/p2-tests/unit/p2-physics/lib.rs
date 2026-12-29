use super::*;

#[test]
fn steps_are_whole_and_the_rest_stays_owed() {
    assert_eq!(steps_owed(STEP), (1, 0.0));
    assert_eq!(steps_owed(STEP * 0.6), (0, STEP * 0.6));
    let (steps, owed) = steps_owed(STEP * 2.6);
    assert!(steps == 2 && (owed - STEP * 0.6).abs() < 1e-6, "{steps} {owed}");
    assert_eq!(steps_owed(2.0), (MAX_STEPS, 0.0));
}

#[test]
fn a_removed_static_drops_what_rested_on_it() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let corners: Vec<[f32; 3]> = [-200.0f32, 200.0].into_iter().flat_map(|x| [-200.0f32, 200.0].into_iter().flat_map(move |y| [-20.0f32, 0.0].map(|z| [x, y, z]))).collect();
    let floor = world.add_static_hull(&corners).unwrap();
    let body = world.add_body(&crate_box([0.0, 0.0, 40.0].into()));
    for _ in 0..240 {
        world.step(STEP);
    }
    assert!(world.pose(body).unwrap().0.z > 0.0);
    world.remove_static(floor);
    for _ in 0..60 {
        world.step(STEP);
    }
    assert!(world.pose(body).unwrap().0.z < -20.0);
}

#[test]
fn a_body_rests_on_a_static_triangle_mesh_given_in_world_space() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let slab = Shape::Mesh(vec![[[-200.0, -200.0, 8.0], [200.0, -200.0, 8.0], [200.0, 200.0, 8.0]], [[-200.0, -200.0, 8.0], [200.0, 200.0, 8.0], [-200.0, 200.0, 8.0]]]);
    world.add_static_shape(&slab, p2_math::Vector::ZERO, [0.0, 0.0, 0.0, 1.0], Blocks::AllBodies).unwrap();
    let body = world.add_body(&crate_box([0.0, 0.0, 60.0].into()));
    for _ in 0..240 {
        world.step(STEP);
    }
    let z = world.pose(body).unwrap().0.z;
    assert!((z - 24.0).abs() < 2.0, "{z}");
}

#[test]
fn a_falling_body_moves_between_steps() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let body = world.add_body(&crate_box([0.0, 0.0, 500.0].into()));
    for _ in 0..6 {
        world.step(STEP);
    }
    let mut last = world.pose(body).unwrap().0.z;
    for _ in 0..12 {
        world.step(STEP / 4.0);
        let now = world.pose(body).unwrap().0.z;
        assert!(now < last - 0.1, "{now} after {last}");
        last = now;
    }
}

#[test]
fn a_sleeper_woken_by_a_push_moves_between_steps() {
    let mut world = World::new([0.0; 3].into());
    let sleeper = world.add_body(&crate_box([0.0; 3].into()));
    for _ in 0..120 {
        world.step(STEP);
    }
    assert!(world.is_sleeping(sleeper) && !world.dormant.contains(&sleeper.0));
    let pusher = world.add_body(&crate_box([-42.5, 0.0, 0.0].into()));
    world.set_velocity(pusher, [300.0, 0.0, 0.0].into());
    world.step(STEP / 4.0);
    let solved = |world: &World| world.bodies[sleeper.0].translation().x;
    let from = (0..10)
        .find_map(|_| {
            let from = solved(&world);
            world.step(STEP);
            (!world.is_sleeping(sleeper)).then_some(from)
        })
        .expect("the push never woke the sleeper");
    let to = solved(&world);
    assert!(to - from > 0.5, "the waking step moved it from {from} to {to}");
    for quarter in 1..=3 {
        if quarter > 1 {
            assert!(!world.step_into(STEP / 4.0, &mut Vec::new()));
        }
        let shown = world.pose(sleeper).unwrap().0.x;
        let expected = from + (to - from) * (quarter as f32 / 4.0);
        assert!((shown - expected).abs() < 1e-4, "quarter {quarter}: shown at {shown}, expected {expected}, solved from {from} to {to}");
    }
    assert_eq!(solved(&world), to);
}

#[test]
fn a_teleport_or_reused_body_slot_starts_at_its_own_pose() {
    let mut world = World::new([0.0; 3].into());
    let start = crate_box([0.0; 3].into());
    let first = world.add_body(&start);
    world.set_velocity(first, [100.0, 0.0, 0.0].into());
    world.step(1.5 * STEP);
    let at = [500.0, 20.0, -30.0].into();
    world.set_pose(first, at, start.rotation);
    assert_eq!(world.pose(first), Some((at, start.rotation)));
    world.step(STEP);
    world.remove_body(first);
    let second = world.add_body(&start);
    assert_eq!(first.0.into_raw_parts().0, second.0.into_raw_parts().0);
    assert_eq!(world.pose(second), Some((start.location, start.rotation)));
}

pub(super) fn crate_box(location: p2_math::Vector) -> BodyParams {
    BodyParams {
        shapes: vec![Shape::Box([16.0; 3].into())],
        location,
        rotation: [0.0, 0.0, 0.0, 1.0],
        mass: 10.0,
        linear_damping: 0.0,
        angular_damping: 0.0,
        friction: 0.8,
        restitution: 0.0,
        bounce: Bounce::Multiplied,
        asleep: false,
        stay_upright: false,
        allow_yaw: false,
        inertia: Inertia::Shape,
        com_offset: p2_math::Vector::ZERO,
    }
}

fn floor(world: &mut World) {
    let vertices = [[-1000.0, -1000.0, 0.0], [1000.0, -1000.0, 0.0], [1000.0, 1000.0, 0.0], [-1000.0, 1000.0, 0.0]];
    world.add_static_mesh(&vertices, vec![[0, 1, 2], [0, 2, 3]]).unwrap();
}

#[test]
fn a_prop_stops_on_the_level_and_our_own_bodies_bounce_off_it() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let springy = |x: f32, bounce: Bounce| BodyParams { restitution: 1.0, bounce, ..crate_box([x, 0.0, 200.0].into()) };
    let bodies = [Bounce::Multiplied, Bounce::Own].map(|bounce| world.add_body(&springy(if bounce == Bounce::Own { 300.0 } else { 0.0 }, bounce)));
    let mut highest = [0.0_f32; 2];
    let mut landed = [false; 2];
    for _ in 0..90 {
        world.step(STEP);
        for ((&body, high), down) in bodies.iter().zip(&mut highest).zip(&mut landed) {
            let z = world.pose(body).unwrap().0.z;
            *down |= z < 20.0;
            if *down {
                *high = high.max(z);
            }
        }
    }
    assert!(highest[0] < 25.0 && highest[1] > 100.0, "highest after landing: prop {}, own {}", highest[0], highest[1]);
}

#[test]
fn box_falls_onto_the_floor_and_rests() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let body = world.add_body(&crate_box([0.0, 0.0, 200.0].into()));
    let mut impacts = Vec::new();
    for _ in 0..180 {
        impacts.extend(world.step(1.0 / 60.0));
    }
    let (p2_math::Vector { x, y, z }, _) = world.pose(body).unwrap();
    assert!((z - 16.0).abs() < 2.0 && x.abs() < 1.0 && y.abs() < 1.0, "rests at {x} {y} {z}");
    let hit = impacts.first().expect("impact");
    assert!(hit.body == Solid::Body(body) && hit.other.is_none() && hit.velocity[2] > 300.0 && hit.normal[2] > 0.9, "{hit:?}");
    assert!(impacts.iter().all(|hit| hit.body == Solid::Body(body)));
}

fn slab_corners(x: f32) -> Vec<[f32; 3]> {
    [x - 100.0, x + 100.0].into_iter().flat_map(|x| [-100.0f32, 100.0].into_iter().flat_map(move |y| [-20.0f32, 0.0].map(|z| [x, y, z]))).collect()
}

#[test]
fn a_static_model_hears_the_impact_too() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let slab = world.add_static_hull(&slab_corners(0.0)).unwrap();
    let body = world.add_body(&crate_box([0.0, 0.0, 200.0].into()));
    let impacts: Vec<Impact> = (0..120).flat_map(|_| world.step(STEP)).collect();
    let hit = impacts.iter().find(|hit| hit.body == Solid::Body(body)).expect("the body's impact");
    let heard = impacts.iter().find(|hit| hit.body == Solid::Static(slab)).expect("the slab's impact");
    assert_eq!(hit.other, Some(Solid::Static(slab)));
    assert!(heard.other == Some(Solid::Body(body)) && heard.velocity == hit.velocity && heard.normal == hit.normal, "{heard:?} {hit:?}");
}

#[test]
fn a_static_model_multiplies_its_own_restitution_in() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    world.add_static_hull(&slab_corners(0.0)).unwrap();
    let springy = world.add_static_hull(&slab_corners(500.0)).unwrap();
    world.set_material(Solid::Static(springy), 1.0, 1.0);
    let bodies = [0.0, 500.0].map(|x| world.add_body(&BodyParams { restitution: 1.0, ..crate_box([x, 0.0, 200.0].into()) }));
    let mut highest = [0.0_f32; 2];
    let mut landed = [false; 2];
    for _ in 0..90 {
        world.step(STEP);
        for ((&body, high), down) in bodies.iter().zip(&mut highest).zip(&mut landed) {
            let z = world.pose(body).unwrap().0.z;
            *down |= z < 20.0;
            if *down {
                *high = high.max(z);
            }
        }
    }
    assert!(highest[0] < 25.0 && highest[1] > 100.0, "highest after landing: plain {}, springy {}", highest[0], highest[1]);
}

#[test]
fn a_box_sliding_on_the_floor_reports_its_contact_every_step() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let body = world.add_body(&crate_box([0.0, 0.0, 17.0].into()));
    for _ in 0..30 {
        world.step(1.0 / 60.0);
    }
    world.set_velocity(body, [600.0, 0.0, 0.0].into());
    let fast = (0..3).filter(|_| world.step(1.0 / 60.0).iter().any(|hit| hit.body == Solid::Body(body) && hit.velocity.size() > 300.0)).count();
    assert_eq!(fast, 3);
}

#[test]
fn a_box_on_a_rising_mover_rises_with_it() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let lift = world.add_mover(&[Shape::Box([64.0, 64.0, 8.0].into())], [0.0; 3].into(), [0.0, 0.0, 0.0, 1.0]).unwrap();
    let body = world.add_body(&crate_box([0.0, 0.0, 24.0].into()));
    for _ in 0..60 {
        world.step(1.0 / 60.0);
    }
    for frame in 1..=60 {
        world.move_mover(lift, [0.0, 0.0, frame as f32 * 2.0].into(), [0.0, 0.0, 0.0, 1.0]);
        world.step(1.0 / 60.0);
    }
    let (location, _) = world.pose(body).unwrap();
    assert!((location[2] - 144.0).abs() < 4.0 && location[0].abs() < 1.0, "{location:?}");
    assert!((world.pose(lift).unwrap().0[2] - 120.0).abs() < 0.01);
}

#[test]
fn a_spun_hull_turns_about_its_axis() {
    let mut world = World::new([0.0; 3].into());
    let corners = vec![[-8.0, -8.0, -8.0], [8.0, -8.0, -8.0], [8.0, 8.0, -8.0], [-8.0, 8.0, -8.0], [-8.0, -8.0, 8.0], [8.0, -8.0, 8.0], [8.0, 8.0, 8.0], [-8.0, 8.0, 8.0]];
    let body = world.add_body(&BodyParams { shapes: vec![Shape::Hull(corners)], ..crate_box([0.0; 3].into()) });
    world.set_spin(body, [0.0, 0.0, std::f32::consts::PI].into());
    world.step(0.5);
    world.step(STEP);
    let (_, [x, y, z, w]) = world.pose(body).unwrap();
    assert!(x.abs() < 0.01 && y.abs() < 0.01 && (z - w).abs() < 0.02 && z > 0.6, "{x} {y} {z} {w}");
    assert_eq!(world.gravity(), [0.0; 3].into());
}

#[test]
fn asleep_body_waits_until_woken() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let body = world.add_body(&BodyParams { asleep: true, ..crate_box([0.0, 0.0, 200.0].into()) });
    let resting = world.add_body(&BodyParams { asleep: true, ..crate_box([100.0, 0.0, 15.5].into()) });
    for _ in 0..30 {
        world.step(1.0 / 30.0);
    }
    assert_eq!(world.pose(body).unwrap().0, [0.0, 0.0, 200.0].into());
    assert_eq!(world.pose(resting).unwrap().0, [100.0, 0.0, 15.5].into());
    world.wake(body);
    world.step(0.1);
    assert!(world.pose(body).unwrap().0[2] < 200.0);
    let dropped = world.add_body(&crate_box([100.0, 0.0, 120.0].into()));
    for _ in 0..30 {
        world.step(1.0 / 30.0);
    }
    assert!(world.pose(dropped).unwrap().0[2] < 100.0);
    assert!(!world.dormant.contains(&resting.0));
}

#[test]
fn segment_hits_the_nearest_part() {
    let mut world = World::new([0.0; 3].into());
    let near = world.add_body(&BodyParams { asleep: true, ..crate_box([100.0, 0.0, 0.0].into()) });
    let far = world.add_body(&crate_box([200.0, 0.0, 0.0].into()));
    let parts = world.parts(&[far, near]);
    let SegmentHit { body, time, normal } = parts.segment_hit([0.0; 3].into(), [400.0, 0.0, 0.0].into()).unwrap();
    assert!(body == near && (time - 84.0 / 400.0).abs() < 1e-4 && normal[0] < -0.99, "{time} {normal:?}");
    assert!(parts.segment_hit([0.0, 50.0, 0.0].into(), [400.0, 50.0, 0.0].into()).is_none());
    assert!(world.parts(&[far]).segment_hit([0.0; 3].into(), [150.0, 0.0, 0.0].into()).is_none());
    world.set_pose(near, [100.0, 300.0, 0.0].into(), [0.0, 0.0, 0.0, 1.0]);
    assert!(parts.segment_hit([0.0; 3].into(), [150.0, 0.0, 0.0].into()).is_some());
}

#[test]
fn impulse_pushes_the_box() {
    let mut world = World::new([0.0; 3].into());
    let body = world.add_body(&crate_box([0.0; 3].into()));
    world.apply_impulse(body, [1000.0, 0.0, 0.0].into(), None);
    world.step(0.1);
    let velocity = world.velocity(body).unwrap();
    assert!((velocity[0] - 100.0).abs() < 1.0, "velocity {velocity:?}");
}

#[test]
fn parts_share_the_mass_and_forces_last_one_step() {
    let mut world = World::new([0.0; 3].into());
    let mut params = crate_box([0.0; 3].into());
    params.shapes.push(Shape::Sphere([0.0, 0.0, 40.0].into(), 8.0));
    let body = world.add_body(&params);
    assert!((world.mass(body).unwrap() - 10.0).abs() < 1e-3);
    world.set_mass(body, 20.0);
    assert!((world.mass(body).unwrap() - 20.0).abs() < 1e-3);
    world.add_force(body, [200.0, 0.0, 0.0].into(), None);
    world.step(0.1);
    world.step(0.1);
    let velocity = world.velocity(body).unwrap();
    assert!((velocity[0] - 1.0).abs() < 0.05, "velocity {velocity:?}");
}

#[test]
fn upright_body_does_not_tip() {
    let mut world = World::new([0.0; 3].into());
    let mut params = crate_box([0.0; 3].into());
    params.stay_upright = true;
    let body = world.add_body(&params);
    world.apply_impulse(body, [0.0, 0.0, 100.0].into(), Some([16.0, 0.0, 0.0].into()));
    world.step(0.2);
    let (_, [x, y, z, w]) = world.pose(body).unwrap();
    assert!(x.abs() < 1e-4 && y.abs() < 1e-4 && z.abs() < 1e-4 && (w.abs() - 1.0).abs() < 1e-4);
}

#[test]
fn a_still_prop_sleeps_only_after_a_fifth_of_a_second_awake() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let body = world.add_body(&crate_box([100.0, -50.0, 16.0].into()));
    for _ in 0..11 {
        world.step(STEP);
        assert!(!world.is_sleeping(body));
    }
    for _ in 0..120 {
        world.step(STEP);
    }
    assert!(world.is_sleeping(body));
    world.wake(body);
    for _ in 0..11 {
        world.step(STEP);
        assert!(!world.is_sleeping(body));
    }
}

#[test]
fn a_box_with_its_centre_under_the_floor_is_pushed_out() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let body = world.add_body(&crate_box([100.0, -50.0, -4.0].into()));
    for _ in 0..60 {
        world.step(STEP);
    }
    let z = world.pose(body).unwrap().0.z;
    let retail_sag = 10.0 * 950.0 / (std::f32::consts::TAU * KARMA_CONTACT.natural_frequency).powi(2);
    assert!((z - (16.0 - retail_sag)).abs() < 2.0, "{z}");
}

#[test]
fn a_force_given_every_frame_acts_for_the_frame_time_only() {
    let mut world = World::new([0.0; 3].into());
    let body = world.add_body(&crate_box([0.0; 3].into()));
    for _ in 0..24 {
        world.add_force(body, [100.0, 0.0, 0.0].into(), None);
        world.step(STEP / 4.0);
    }
    let velocity = world.velocity(body).unwrap();
    assert!((velocity[0] - 1.0).abs() < 0.01, "velocity {velocity:?}");
}

#[test]
fn a_force_or_torque_never_wakes_a_resting_body() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let body = world.add_body(&crate_box([100.0, -50.0, 16.0].into()));
    for _ in 0..131 {
        world.step(STEP);
    }
    assert!(world.is_sleeping(body));
    let rest = world.pose(body).unwrap().0;
    world.add_force(body, [5000.0, 0.0, 0.0].into(), None);
    world.add_torque(body, [0.0, 0.0, 5000.0].into());
    world.step(STEP);
    assert!(world.is_sleeping(body) && world.pose(body).unwrap().0 == rest);
}

#[test]
fn a_disabled_body_takes_its_motion_back_when_woken_and_a_slept_one_does_not() {
    let mut world = World::new([0.0; 3].into());
    let body = world.add_body(&crate_box([0.0; 3].into()));
    world.set_velocity(body, [100.0, 0.0, 0.0].into());
    world.disable(body);
    world.step(0.1);
    assert_eq!(world.pose(body).unwrap().0, [0.0; 3].into());
    world.wake(body);
    assert_eq!(world.velocity(body), Some(p2_math::Vector::new(100.0, 0.0, 0.0)));
    world.sleep(body);
    world.wake(body);
    assert_eq!(world.velocity(body), Some(p2_math::Vector::ZERO));
}

#[test]
fn a_ragdoll_velocity_wakes_no_part_and_a_disabled_part_holds_it() {
    let mut world = World::new([0.0; 3].into());
    let [awake, disabled] = [0.0, 100.0].map(|x| world.add_body(&crate_box([x, 0.0, 0.0].into())));
    world.disable(disabled);
    let velocity = p2_math::Vector::new(50.0, 0.0, 0.0);
    world.set_ragdoll_velocity(&[awake, disabled], velocity, false);
    assert!(world.is_sleeping(disabled) && world.velocity(awake) == Some(velocity));
    world.wake(disabled);
    assert_eq!(world.velocity(disabled), Some(velocity));
}

#[test]
fn a_body_falls_through_a_static_model_once_their_pair_is_off() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let slab = world.add_static_hull(&slab_corners(0.0)).unwrap();
    let [through, kept] = [-50.0, 50.0].map(|x| world.add_body(&crate_box([x, 0.0, 100.0].into())));
    world.set_pair_collision(Solid::Body(through), Solid::Static(slab), false);
    for _ in 0..60 {
        world.step(STEP);
    }
    let z = |id| world.pose(id).unwrap().0.z;
    assert!(z(through) < -40.0 && z(kept) > 10.0, "through at {}, kept at {}", z(through), z(kept));
    world.remove_static(slab);
    assert!(world.hooks.disabled_statics.is_empty());
}

#[test]
fn removing_a_static_support_respects_disabled_pairs() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let floor = world.add_static_hull(&slab_corners(0.0)).unwrap();
    let [on_floor, excluded] = [-40.0, 40.0].map(|x| world.add_body(&BodyParams { asleep: true, ..crate_box([x, 0.0, 16.0].into()) }));
    world.set_pair_collision(Solid::Static(floor), Solid::Body(excluded), false);
    world.remove_static(floor);
    assert!(!world.is_sleeping(on_floor));
    assert!(world.is_sleeping(excluded));
    assert!(world.hooks.disabled_statics.is_empty());
}

#[test]
fn removing_a_prop_checks_if_its_disabled_load_is_still_there() {
    for (x, supported) in [(0.0, true), (2.0, true), (500.0, false)] {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let support = world.add_body(&BodyParams { asleep: true, ..crate_box([0.0, 0.0, 16.0].into()) });
        let load = world.add_body(&crate_box([0.0, 0.0, 48.0].into()));
        world.step(STEP);
        let speed = [45.0, 0.0, 0.0].into();
        world.set_velocity(load, speed);
        world.disable(load);
        if x != 0.0 {
            world.set_pose(load, [x, 0.0, 48.0].into(), [0.0, 0.0, 0.0, 1.0]);
        }
        world.step(STEP / 4.0);
        world.remove_body(support);
        assert_eq!(world.is_sleeping(load), !supported, "load at x={x}");
        if !supported {
            world.wake(load);
        }
        assert_eq!(world.velocity(load), Some(speed));
    }
}

#[test]
fn a_new_support_can_be_removed_before_the_next_step() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let support = world.add_body(&crate_box([0.0, 0.0, 16.0].into()));
    let [on_top, below, excluded] = [100.0, 200.0, 300.0].map(|x| world.add_body(&BodyParams { asleep: true, ..crate_box([x, 0.0, 48.0].into()) }));
    world.step(STEP);
    for (id, z) in [(on_top, 48.0), (below, -16.0), (excluded, 48.0)] {
        world.set_pose(id, [0.0, 0.0, z].into(), [0.0, 0.0, 0.0, 1.0]);
    }
    world.set_pair_collision(Solid::Body(support), Solid::Body(excluded), false);
    world.remove_body(support);
    assert!(!world.is_sleeping(on_top));
    assert!(world.is_sleeping(below));
    assert!(world.is_sleeping(excluded));
}

#[test]
fn removing_a_fixed_support_wakes_only_props_resting_on_it() {
    for delta in [STEP / 4.0, STEP] {
        check_fixed_support(delta);
    }
}

fn check_fixed_support(delta: f32) {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let [base, load, below, excluded] = [16.0, 48.0, -16.0, 48.0].map(|z| {
        world.add_body(&BodyParams { asleep: true, ..crate_box([0.0, 0.0, z].into()) })
    });
    let corner = world.add_body(&BodyParams {
        shapes: vec![Shape::Sphere(p2_math::Vector::ZERO, 16.0)],
        asleep: true,
        ..crate_box([30.0, 30.0, 16.0].into())
    });
    world.set_pair_collision(Solid::Body(excluded), Solid::Body(base), false);
    world.step(delta);
    world.set_collision(base, false);
    assert!(!world.is_sleeping(load), "delta {delta}");
    for id in [below, excluded, corner] {
        assert!(world.is_sleeping(id));
    }
}

#[test]
fn a_mover_checks_the_new_position_of_a_turned_offset_shape() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let shape = Shape::Box([12.0, 12.0, 8.0].into());
    let [old, new] = [90.0, -90.0].map(|x| world.add_mover(std::slice::from_ref(&shape), [x, 0.0, -8.0].into(), [0.0, 0.0, 0.0, 1.0]).unwrap());
    let load = world.add_body(&BodyParams {
        shapes: vec![Shape::Sphere([90.0, 0.0, 0.0].into(), 8.0)],
        asleep: true,
        ..crate_box([0.0, 0.0, 8.0].into())
    });
    world.step(STEP);
    world.set_pose(load, [0.0, 0.0, 8.0].into(), [0.0, 0.0, 1.0, 0.0]);
    world.remove_body(old);
    assert!(world.is_sleeping(load));
    world.remove_body(new);
    assert!(!world.is_sleeping(load));
}

#[test]
fn a_removed_mover_wakes_only_what_lay_on_its_parts() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let still = [0.0, 0.0, 0.0, 1.0];
    let parts = [-200.0, 200.0].map(|x| Shape::Hull(slab_corners(x)));
    let mover = world.add_mover(&parts, [0.0, 0.0, -300.0].into(), still).unwrap();
    world.move_mover(mover, [0.0; 3].into(), still);
    world.step(STEP);
    let mut asleep = |x: f32, y: f32, z: f32| world.add_body(&BodyParams { asleep: true, ..crate_box([x, y, z].into()) });
    let carried = [asleep(-200.0, 0.0, 16.0), asleep(200.0, 0.0, 16.0)];
    let between_parts = asleep(0.0, 0.0, 16.0);
    let ten_away = asleep(326.0, 0.0, 16.0);
    let at_queued_pose = asleep(200.0, 0.0, 516.0);
    let disabled = asleep(200.0, 60.0, 16.0);
    let excluded = asleep(-200.0, 60.0, 16.0);
    world.set_contacts(carried[1], Contacts::LevelOnly);
    world.set_collision(disabled, false);
    world.set_pair_collision(Solid::Body(mover), Solid::Body(excluded), false);
    let left = [between_parts, ten_away, at_queued_pose, disabled, excluded];
    let before = left.map(|id| world.pose(id));
    world.move_mover(mover, [0.0, 1.0, 0.0].into(), still);
    world.step(STEP);
    assert_eq!(carried.map(|id| world.is_sleeping(id)), [false; 2]);
    assert_eq!(left.map(|id| world.is_sleeping(id)), [true; 5]);
    for id in carried {
        world.sleep(id);
    }
    world.move_mover(mover, [0.0, 0.0, 500.0].into(), still);
    world.remove_body(mover);
    assert_eq!(carried.map(|id| world.is_sleeping(id)), [false; 2]);
    assert!(world.hooks.disabled.is_empty());
    for _ in 0..30 {
        world.step(STEP);
    }
    assert!(carried.iter().all(|&id| world.pose(id).unwrap().0.z < -20.0));
    assert_eq!(left.map(|id| world.is_sleeping(id)), [true; 5]);
    assert_eq!(left.map(|id| world.pose(id)), before);
}

#[test]
fn a_touch_or_a_joint_constrains_a_body() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let [resting, flying, hung] = [[0.0, 0.0, 16.0], [200.0, 0.0, 500.0], [400.0, 0.0, 500.0]].map(|at| world.add_body(&crate_box(at.into())));
    let frame = JointFrame { anchor: [0.0; 3].into(), axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()] };
    world.add_joint(&PlacedJoint { first: hung, second: None, frames: [frame, JointFrame { anchor: [400.0, 0.0, 500.0].into(), ..frame }], kind: JointKind::BallSocket, collision: JointCollision::Kept });
    world.step(STEP);
    assert!(world.is_constrained(resting) && world.is_constrained(hung) && !world.is_constrained(flying));
}

#[test]
fn a_tensor_set_without_an_offset_keeps_the_centre_of_mass() {
    let mut world = World::new([0.0; 3].into());
    let offset = p2_math::Vector::from([10.0, 0.0, -5.0]);
    let tensor = [1000.0, 0.0, 0.0, 1000.0, 0.0, 1000.0];
    let id = world.add_body(&BodyParams { inertia: Inertia::Tensor(tensor), com_offset: offset, ..crate_box([0.0; 3].into()) });
    world.set_inertia(id, tensor.map(|x| x * 2.0), None);
    assert_eq!(from_rapier(world.bodies[id.0].local_center_of_mass()), offset);
    world.set_inertia(id, tensor, Some(p2_math::Vector::ZERO));
    assert_eq!(from_rapier(world.bodies[id.0].local_center_of_mass()), p2_math::Vector::ZERO);
}

#[test]
fn karma_bounds_absolute_moments_on_creation_and_refresh() {
    let mut world = World::new(p2_math::Vector::ZERO);
    let id = world.add_body(&BodyParams { mass: 3.0, inertia: Inertia::Tensor([0.0; 6]), ..crate_box([0.0; 3].into()) });
    let moments = |world: &World| world.bodies[id.0].mass_properties().local_mprops.principal_inertia();
    assert!((moments(&world) - Vector::splat(25.0)).length() < 0.001);
    world.set_inertia(id, [100000.0, 0.0, 0.0, 100000.0, 0.0, 100000.0], None);
    assert!((moments(&world) - Vector::splat(250000.0)).length() < 0.1);
}

#[test]
fn spherical_inertia_has_equal_principal_moments() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let id = world.add_body(&BodyParams { shapes: vec![Shape::Box([100.0, 10.0, 10.0].into())], inertia: Inertia::Spherical, ..crate_box([0.0; 3].into()) });
    let moments = world.bodies[id.0].mass_properties().local_mprops.principal_inertia();
    assert!((moments.x - moments.y).abs() < 1e-3 && (moments.y - moments.z).abs() < 1e-3, "{moments:?}");
}

#[test]
fn com_offset_moves_the_centre_of_mass() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    let offset = p2_math::Vector::from([10.0, 0.0, -5.0]);
    let tensor = Inertia::sphere_of([1000.0, 0.0, 0.0, 2000.0, 0.0, 500.0]);
    let id = world.add_body(&BodyParams { inertia: tensor, com_offset: offset, ..crate_box([0.0; 3].into()) });
    assert_eq!(from_rapier(world.bodies[id.0].local_center_of_mass()), offset);
}
