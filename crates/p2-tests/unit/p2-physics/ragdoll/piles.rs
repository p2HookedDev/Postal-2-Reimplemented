use super::*;
use crate::STEP;
use p2_math::Vector;

const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

fn layer(world: &mut World, y: f32, height: f32) -> Vec<BodyId> {
    let mut rig = chain(height, cone([0.7, 0.7], None), Vector::ZERO);
    for part in &mut rig.parts {
        part.location.y = y;
    }
    world.add_ragdoll(&rig)
}

#[test]
fn removing_a_lift_drops_its_pile_even_with_a_move_pending() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let platform = Shape::Box([80.0, 40.0, 8.0].into());
    let lift = world.add_mover(&[platform], [60.0, 0.0, 32.0].into(), IDENTITY).unwrap();
    let heights = [45.0, 55.0, 65.0];
    let pile = heights.map(|z| layer(&mut world, 0.0, z));
    let other = layer(&mut world, 400.0, 5.0);
    let disabled = layer(&mut world, 25.0, 45.0);
    world.disable_ragdoll(&disabled);
    for &part in pile.iter().flatten().chain(&other) {
        world.sleep(part);
    }
    world.move_mover(lift, [60.0, 400.0, -8.0].into(), IDENTITY);
    world.remove_body(lift);
    assert!(pile.iter().flatten().all(|&b| !world.is_sleeping(b)));
    assert!(other.iter().chain(&disabled).all(|&b| world.is_sleeping(b)));
    for _ in 0..12 {
        world.step(STEP);
    }
    for (parts, start) in pile.iter().zip(heights) {
        assert!(parts.iter().all(|&b| origin(&world, b).z < start - 12.0));
    }
    assert!(disabled.iter().all(|&b| origin(&world, b).z == 45.0));
}

fn prop_and_load() -> (World, BodyId, Vec<BodyId>) {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let prop = world.add_body(&crate::BodyParams {
        shapes: vec![Shape::Box([80.0, 40.0, 20.0].into())],
        ..crate::tests::crate_box([60.0, 0.0, 20.0].into())
    });
    let top = layer(&mut world, 0.0, 45.0);
    for _ in 0..180 {
        world.step(STEP);
    }
    assert!(top.iter().all(|&b| world.is_sleeping(b) && origin(&world, b).z > 42.0));
    for &part in &top {
        world.sleep(part);
    }
    world.step(STEP);
    assert!(top.iter().all(|b| world.dormant.contains(&b.0)));
    (world, prop, top)
}

#[test]
fn a_rig_settled_on_a_prop_falls_when_the_prop_stops_supporting_it() {
    for remove in [false, true] {
        let (mut world, prop, top) = prop_and_load();
        let wakes = world.wakes;
        if remove {
            world.remove_body(prop);
        } else {
            world.set_collision(prop, false);
        }
        assert_eq!(world.wakes, wakes + 1);
        for _ in 0..12 {
            world.step(STEP);
        }
        assert!(top.iter().all(|&b| origin(&world, b).z < 33.0), "removed {remove}");
    }
}

#[test]
fn a_resting_rig_drops_when_the_one_underneath_loses_collision() {
    for remove in [true, false] {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let bottom = layer(&mut world, 0.0, 5.0);
        let top = layer(&mut world, 0.0, 15.0);
        for &part in bottom.iter().chain(&top) {
            world.sleep(part);
        }
        world.step(STEP);
        if remove {
            world.remove_ragdoll(&bottom);
        } else {
            world.disable_ragdoll(&bottom);
            assert!(bottom.iter().all(|&b| world.is_sleeping(b)));
        }
        for _ in 0..20 {
            world.step(STEP);
        }
        assert!(top.iter().all(|&b| origin(&world, b).z < 10.0), "removed {remove}");
    }
}

#[test]
fn a_stale_contact_does_not_wake_a_disabled_rig_or_count_twice() {
    let (mut world, prop, top) = prop_and_load();
    world.disable_ragdoll(&top);
    world.remove_body(prop);
    world.step(STEP);
    assert!(top.iter().all(|&b| world.is_sleeping(b)));

    let (mut world, prop, top) = prop_and_load();
    world.set_collision(prop, false);
    for &part in &top {
        world.sleep(part);
    }
    world.remove_body(prop);
    world.step(STEP);
    assert!(top.iter().all(|&b| world.is_sleeping(b)));
}

#[test]
fn removing_a_load_does_not_disturb_the_dormant_rig_below_it() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let bottom = layer(&mut world, 0.0, 5.0);
    let top = layer(&mut world, 0.0, 15.0);
    for &part in bottom.iter().chain(&top) {
        world.sleep(part);
    }
    world.step(STEP);
    world.remove_ragdoll(&top);
    world.step(STEP);
    assert!(bottom.iter().all(|&b| world.is_sleeping(b)));

    let prop = world.add_body(&crate::tests::crate_box([60.0, 0.0, 26.0].into()));
    world.step(STEP);
    assert!(bottom.iter().all(|&b| world.is_sleeping(b)));
    world.remove_body(prop);
    assert!(bottom.iter().all(|&b| world.is_sleeping(b)));
}

#[test]
fn a_teleported_prop_leaves_its_load_behind() {
    let (mut world, prop, top) = prop_and_load();
    let solved = world.bodies[prop.0].position();
    world.set_pose(prop, crate::from_rapier(solved.translation), solved.rotation.to_array());
    assert!(top.iter().all(|&b| world.is_sleeping(b)));
    world.set_pose(prop, [60.0, 300.0, 20.0].into(), IDENTITY);
    for _ in 0..12 {
        world.step(STEP);
    }
    assert!(top.iter().all(|&b| origin(&world, b).z < 33.0));
}

#[test]
fn removing_a_teleported_prop_does_not_override_a_later_sleep() {
    let (mut world, prop, top) = prop_and_load();
    world.set_pose(prop, [60.0, 300.0, 20.0].into(), IDENTITY);
    for &part in &top {
        world.sleep(part);
    }
    world.remove_body(prop);
    world.step(STEP);
    assert!(top.iter().all(|&b| world.is_sleeping(b)));
}

#[test]
fn a_prop_sliding_out_from_under_a_rig_releases_it() {
    let (mut world, prop, top) = prop_and_load();
    world.apply_impulse(prop, [0.0, 12000.0, 0.0].into(), None);
    for _ in 0..24 {
        world.step(STEP);
    }
    assert!(origin(&world, prop).y > 80.0);
    assert!(top.iter().all(|&b| origin(&world, b).z < 33.0));
}

#[test]
fn a_pile_on_two_dormant_crates_drops_when_the_lower_crate_is_removed() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let [bottom, middle] = [20.0, 60.0].map(|z| world.add_body(&crate::BodyParams {
        shapes: vec![Shape::Box([80.0, 40.0, 20.0].into())],
        asleep: true,
        ..crate::tests::crate_box([60.0, 0.0, z].into())
    }));
    let top = layer(&mut world, 0.0, 85.0);
    for &part in &top {
        world.sleep(part);
    }
    for _ in 0..4 {
        world.step(STEP);
    }
    assert!(world.is_sleeping(bottom) && world.is_sleeping(middle));
    assert!(top.iter().all(|&b| world.is_sleeping(b)));
    world.remove_body(bottom);
    for _ in 0..16 {
        world.step(STEP);
    }
    assert!(origin(&world, middle).z < 48.0);
    assert!(top.iter().all(|&b| origin(&world, b).z < 73.0));
}

#[test]
fn a_rig_on_a_crate_drops_when_the_lift_under_the_crate_disappears() {
    let mut world = World::new([0.0, 0.0, -950.0].into());
    floor(&mut world);
    let lift = world.add_mover(&[Shape::Box([80.0, 40.0, 8.0].into())], [60.0, 0.0, 32.0].into(), IDENTITY).unwrap();
    let prop = world.add_body(&crate::BodyParams {
        shapes: vec![Shape::Box([80.0, 40.0, 20.0].into())],
        ..crate::tests::crate_box([60.0, 0.0, 60.0].into())
    });
    let top = layer(&mut world, 0.0, 85.0);
    for _ in 0..180 {
        world.step(STEP);
    }
    assert!(top.iter().all(|&b| world.is_sleeping(b) && origin(&world, b).z > 82.0));
    for &part in &top {
        world.sleep(part);
    }
    world.step(STEP);
    world.remove_body(lift);
    for _ in 0..16 {
        world.step(STEP);
    }
    assert!(origin(&world, prop).z < 48.0);
    assert!(top.iter().all(|&b| origin(&world, b).z < 73.0));
}
