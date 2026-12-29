use super::StripOrder;
use crate::math::Vector;
use crate::props::{Range, RangeVector};
use crate::{CoordinateSystem, Emitter, EmitterKind, EmitterProperties, EmitterSettings, Owner, ShapeExtend};

#[test]
fn strip_runs_from_the_nozzle_along_the_arc() {
    let props = EmitterProperties {
        kind: EmitterKind::Strip,
        max_particles: 13,
        lifetime_range: Range::new(0.5, 0.5),
        acceleration: [0.0, 0.0, -2000.0].into(),
        start_velocity_range: RangeVector { x: Range::new(600.0, 600.0), y: Range::new(0.0, 0.0), z: Range::new(500.0, 500.0) },
        start_size_range: RangeVector::splat(2.0, 2.0),
        seconds_before_inactive: 0.0,
        ..EmitterProperties::default()
    };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![props], 1);
    for _ in 0..15 {
        emitter.tick(1.0 / 30.0, [100.0, 0.0, 50.0].into(), [0; 3].into());
    }
    let strip = emitter.strip(0);
    assert!(strip.len() >= 10, "{strip:?}");
    let drawn = &strip[..strip.len() - 1];
    assert!((drawn[0].location[0] - 100.0).abs() < 25.0, "{strip:?}");
    assert!(drawn.windows(2).all(|w| w[1].location[0] >= w[0].location[0]), "{strip:?}");
    assert!(drawn.last().unwrap().location[0] > 200.0, "{strip:?}");
}

#[test]
fn strip_order_is_newest_first_with_a_stale_tail() {
    let props = EmitterProperties { kind: EmitterKind::Strip, ..EmitterProperties::default() };
    let mut order = StripOrder::new(&props, 5);
    let mut active = 0;
    let mut listed = Vec::new();
    for index in [0, 1, 2, 3, 4, 0, 1] {
        order.spawned(index, active);
        active = active.max(index + 1);
        listed.push(order.slots[..order.listed].to_vec());
    }
    let expected: [&[usize]; 7] = [&[0], &[1, 1], &[2, 1, 2], &[3, 2, 1, 3], &[4, 3, 2, 1, 4], &[0, 4, 3, 2, 4], &[1, 0, 4, 3, 4]];
    assert_eq!(listed, expected.map(<[usize]>::to_vec));
    order.spawned(1, active);
    assert_eq!(order.slots[..order.listed], [1, 1, 0, 4, 4]);
    assert!(StripOrder::new(&EmitterProperties::default(), 5).slots.is_empty());
}

#[test]
fn bounds_hold_the_ribbon() {
    let props = EmitterProperties {
        kind: EmitterKind::Strip,
        max_particles: 13,
        lifetime_range: Range::new(0.5, 0.5),
        start_velocity_range: RangeVector { x: Range::new(600.0, 600.0), y: Range::new(0.0, 0.0), z: Range::new(500.0, 500.0) },
        start_size_range: RangeVector::splat(2.0, 2.0),
        seconds_before_inactive: 0.0,
        ..EmitterProperties::default()
    };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![props], 1);
    for _ in 0..15 {
        emitter.tick(1.0 / 30.0, [100.0, 0.0, 50.0].into(), [0; 3].into());
    }
    let (min, max) = emitter.bounds(0, 1.0).expect("particles");
    let strip = emitter.strip(0);
    assert!(!strip.is_empty());
    for point in &strip {
        for axis in 0..3 {
            assert!(min[axis] <= point.location[axis] - point.size && point.location[axis] + point.size <= max[axis], "{min:?} {max:?} {point:?}");
        }
    }
    emitter.emitters_mut()[0].set_disabled(true);
    assert_eq!(emitter.bounds(0, 1.0), None);
}

#[test]
fn bounds_surround_the_particles_as_drawn_at_any_owner() {
    let ticked = Owner { location: [100.0, 20.0, 0.0].into(), ..Owner::default() };
    let moved = Owner { location: [-400.0, 60.0, 8.0].into(), rotation: [0, 16384, 0].into(), ..ticked };
    for coordinate_system in [CoordinateSystem::Independent, CoordinateSystem::Relative, CoordinateSystem::Absolute] {
        let props = EmitterProperties {
            coordinate_system,
            max_particles: 1,
            automatic_initial_spawning: false,
            lifetime_range: Range::new(10.0, 10.0),
            seconds_before_inactive: 0.0,
            ..EmitterProperties::default()
        };
        let mut emitter = Emitter::new(EmitterSettings::default(), vec![props], 1);
        emitter.tick_owner(0.1, ticked);
        emitter.spawn_one(0, [30.0, 4.0, 2.0].into(), crate::FirstUpdate::Skip);
        emitter.tick_owner(0.1, ticked);
        let particle = &emitter.emitters()[0];
        let relative = coordinate_system == CoordinateSystem::Relative;
        assert_eq!(particle.sprite_bounds.is_some(), !relative, "{coordinate_system:?}");
        for reach in [2.0, 3.0] {
            for owner in [ticked, moved] {
                let drawn = particle.sprites(owner, crate::View::default()).next().unwrap().location;
                let (min, max) = particle.bounds(owner, reach).unwrap();
                assert!(((min + max) * 0.5 - drawn).size() < 0.01, "{coordinate_system:?} {min:?} {max:?} {drawn:?}");
            }
            assert_eq!(particle.bounds(ticked, reach), emitter.bounds(0, reach));
            assert_eq!(particle.bounds(moved, reach) != emitter.bounds(0, reach), relative, "{coordinate_system:?}");
        }
    }
}

#[test]
fn strip_spawns_at_the_owner() {
    let props = EmitterProperties {
        kind: EmitterKind::Strip,
        max_particles: 4,
        respawn_dead_particles: false,
        lifetime_range: Range::new(1.0, 1.0),
        start_velocity_range: RangeVector::splat(100.0, 100.0),
        seconds_before_inactive: 0.0,
        ..EmitterProperties::default()
    };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![props], 1);
    emitter.tick(1.0, [5.0, 6.0, 7.0].into(), [0; 3].into());
    let strip = emitter.strip(0);
    assert_eq!(strip.len(), 4);
    assert!(strip.iter().all(|p| p.location == [5.0, 6.0, 7.0].into()), "{strip:?}");
}

#[test]
fn super_sprite_line_spawns_on_the_line_in_world_space() {
    let props = EmitterProperties {
        kind: EmitterKind::SuperSprite,
        location_shape_extend: ShapeExtend::Line,
        max_particles: 8,
        respawn_dead_particles: false,
        automatic_initial_spawning: false,
        lifetime_range: Range::new(10.0, 10.0),
        seconds_before_inactive: 0.0,
        ..EmitterProperties::default()
    };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![props.clone()], 1);
    emitter.tick(0.1, [1000.0, 0.0, 0.0].into(), [0; 3].into());
    emitter.set_line(0, [10.0, 20.0, 0.0].into(), [10.0, 20.0, 0.0].into());
    emitter.spawn_one(0, [0.0; 3].into(), crate::FirstUpdate::Skip);
    emitter.set_line(0, [20.0, 20.0, 0.0].into(), [30.0, 20.0, 0.0].into());
    emitter.spawn_one(0, [0.0; 3].into(), crate::FirstUpdate::Skip);
    let mut at: Vec<_> = emitter.sprites(0, crate::View::default()).map(|s| s.location).collect();
    at.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(at[0], [10.0, 20.0, 0.0].into());
    assert!((20.0..=30.0).contains(&at[1][0]) && at[1][1] == 20.0, "{at:?}");

    let spawning = EmitterProperties { automatic_initial_spawning: true, allow_particle_spawn: false, ..props };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![spawning.clone()], 1);
    emitter.tick(2.0, [0.0; 3].into(), [0; 3].into());
    assert_eq!(emitter.sprites(0, crate::View::default()).count(), 0);
    emitter.set_properties(0, EmitterProperties { allow_particle_spawn: true, ..spawning });
    emitter.tick(2.0, [0.0; 3].into(), [0; 3].into());
    assert!(emitter.sprites(0, crate::View::default()).count() > 0);
}

#[test]
fn set_properties_keeps_particles() {
    let props = EmitterProperties { max_particles: 5, lifetime_range: Range::new(10.0, 10.0), seconds_before_inactive: 0.0,
        ..EmitterProperties::default() };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![props.clone()], 1);
    emitter.tick(5.0, [0.0; 3].into(), [0; 3].into());
    let live = emitter.emitters()[0].live_particles();
    assert!(live > 0);
    emitter.set_properties(0, EmitterProperties { start_size_range: RangeVector::splat(50.0, 50.0), max_particles: 50, ..props });
    assert_eq!(emitter.emitters()[0].live_particles(), live);
    assert_eq!(emitter.emitters()[0].props().start_size_range, RangeVector::splat(50.0, 50.0));
}

#[test]
fn projection_normal_is_cached() {
    let props = EmitterProperties { projection_normal: [0.0, 2.0, 0.0].into(), ..EmitterProperties::default() };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![props.clone()], 1);
    assert_eq!(emitter.emitters()[0].props().real_projection_normal, Vector::from([0.0, 1.0, 0.0]));
    emitter.set_properties(0, EmitterProperties { projection_normal: [1.0, 0.0, 0.0].into(), ..props.clone() });
    assert_eq!(emitter.emitters()[0].props().real_projection_normal, Vector::from([0.0, 1.0, 0.0]));
    emitter.set_properties(0, EmitterProperties { real_projection_normal: [0.0, 0.0, 1.0].into(), ..props });
    assert_eq!(emitter.emitters()[0].props().real_projection_normal, Vector::from([0.0, 0.0, 1.0]));
}
