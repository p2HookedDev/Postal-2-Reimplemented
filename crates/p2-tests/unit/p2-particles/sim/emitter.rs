use super::{Emitter, Owner, ParticleEmitter};
use crate::math::{Rotator, Vector};
use crate::props::{CollisionSound, ParticleSound, Range, RangeVector};
use crate::{CollisionHit, EmitterKind, EmitterProperties, EmitterSettings};

fn along_x(speed: f32) -> RangeVector {
    RangeVector { x: Range::new(speed, speed), ..RangeVector::default() }
}

fn stream(max_particles: i32, speed: f32) -> EmitterProperties {
    EmitterProperties {
        max_particles,
        start_velocity_range: along_x(speed),
        lifetime_range: Range::new(1.0, 1.0),
        seconds_before_inactive: 0.0,
        ..EmitterProperties::default()
    }
}

fn burst() -> EmitterProperties {
    EmitterProperties { respawn_dead_particles: false, lifetime_range: Range::new(0.2, 0.2), ..stream(2, 0.0) }
}

fn single(speed: f32) -> EmitterProperties {
    EmitterProperties { automatic_initial_spawning: false, initial_particles_per_second: 1000.0, lifetime_range: Range::new(5.0, 5.0), ..stream(1, speed) }
}

fn tick(emitter: &mut Emitter, dt: f32) {
    emitter.tick(dt, Vector::ZERO, Rotator::ZERO);
}

fn kept(emitter: &Emitter, index: usize) -> (Option<usize>, EmitterProperties) {
    (Some(index), EmitterProperties { real_projection_normal: Vector::ZERO, ..emitter.emitters()[index].props().clone() })
}

fn assert_state(e: &ParticleEmitter, expected: &ParticleEmitter) {
    assert_eq!(e.props(), expected.props());
    assert_eq!(e.particles, expected.particles);
    assert_eq!((e.particle_index, e.active_particles, e.last_serial()), (expected.particle_index, expected.active_particles, expected.last_serial()));
    assert_eq!((e.pps_fraction, e.initial_delay, e.time_till_reset), (expected.pps_fraction, expected.initial_delay, expected.time_till_reset));
    assert_eq!((e.warmed_up, e.all_particles_dead, e.auto_disabled), (expected.warmed_up, expected.all_particles_dead, expected.auto_disabled));
}

#[test]
fn reordered_children_keep_their_state_and_simulate_on() {
    let strip = EmitterProperties { kind: EmitterKind::Strip, projection_normal: [0.0, 2.0, 0.0].into(), ..stream(6, 30.0) };
    let children = vec![stream(4, 10.0), stream(9, 20.0), strip];
    let mut emitter = Emitter::new(EmitterSettings::default(), children, 7);
    for _ in 0..13 {
        tick(&mut emitter, 0.05);
    }
    let mut untouched = emitter.clone();
    let order = [2, 0, 1];
    let layout = order.map(|index| kept(&emitter, index)).to_vec();
    emitter.reconcile_emitters(layout);
    let (mut current, mut original) = (emitter.rng.clone(), untouched.rng.clone());
    for _ in 0..8 {
        assert_eq!(current.rand(), original.rand());
    }
    for (now, was) in order.into_iter().enumerate() {
        assert_state(&emitter.emitters[now], &untouched.emitters[was]);
    }
    for _ in 0..40 {
        tick(&mut emitter, 0.05);
        tick(&mut untouched, 0.05);
        for (now, was) in order.into_iter().enumerate() {
            assert_eq!(emitter.emitters[now].particles, untouched.emitters[was].particles);
            assert_eq!(emitter.emitters[now].last_serial(), untouched.emitters[was].last_serial());
        }
    }
}

#[test]
fn an_unchanged_layout_leaves_the_random_sequence_alone() {
    let varied = EmitterProperties { start_velocity_range: RangeVector::splat(-50.0, 50.0), start_size_range: RangeVector::splat(1.0, 9.0), ..stream(8, 0.0) };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![varied.clone(), varied], 3);
    tick(&mut emitter, 0.4);
    let mut untouched = emitter.clone();
    let layout = vec![kept(&emitter, 0), kept(&emitter, 1)];
    emitter.reconcile_emitters(layout);
    for _ in 0..40 {
        tick(&mut emitter, 0.05);
        tick(&mut untouched, 0.05);
        for (now, was) in emitter.emitters.iter().zip(&untouched.emitters) {
            assert_eq!(now.particles, was.particles);
        }
    }
}

#[test]
fn a_moved_child_takes_new_properties_but_keeps_its_disabled_mark_and_projection() {
    let ending = EmitterProperties { auto_destroy: true, projection_normal: [0.0, 2.0, 0.0].into(), ..burst() };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![stream(4, 10.0), ending.clone()], 1);
    for _ in 0..10 {
        tick(&mut emitter, 0.1);
    }
    assert!(emitter.emitters()[1].auto_disabled());
    let changed = EmitterProperties { projection_normal: [1.0, 0.0, 0.0].into(), start_size_range: RangeVector::splat(3.0, 3.0), ..ending };
    let layout = vec![(Some(1), changed.clone()), kept(&emitter, 0)];
    emitter.reconcile_emitters(layout);
    let moved = &emitter.emitters()[0];
    assert!(moved.auto_disabled() && moved.props().disabled);
    assert_eq!(moved.props().real_projection_normal, Vector::from([0.0, 1.0, 0.0]));
    assert_eq!((moved.props().projection_normal, moved.props().start_size_range), (changed.projection_normal, changed.start_size_range));
    assert!(!emitter.emitters()[1].auto_disabled() && !emitter.emitters()[1].props().disabled);
}

#[test]
fn a_replacement_starts_as_a_new_child_beside_the_survivor() {
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![stream(4, 10.0), stream(5, 20.0)], 5);
    for _ in 0..10 {
        tick(&mut emitter, 0.05);
    }
    let survivor = emitter.emitters[1].clone();
    let added = EmitterProperties { initial_delay_range: Range::new(0.1, 0.4), auto_reset_time_range: Range::new(1.0, 2.0), ..stream(7, 5.0) };
    let expected = ParticleEmitter::new(added.clone(), &mut emitter.rng.clone());
    let layout = vec![(None, added), kept(&emitter, 1)];
    emitter.reconcile_emitters(layout);
    assert_eq!(emitter.emitters.len(), 2);
    assert_state(&emitter.emitters[0], &expected);
    assert_state(&emitter.emitters[1], &survivor);
    for _ in 0..20 {
        tick(&mut emitter, 0.05);
    }
    assert!(emitter.emitters[0].live_particles() > 0);
}

#[test]
fn repeated_and_unknown_indices_make_new_children() {
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![stream(4, 10.0)], 1);
    tick(&mut emitter, 0.8);
    let live = emitter.emitters()[0].live_particles();
    assert!(live > 0);
    let (_, props) = kept(&emitter, 0);
    emitter.reconcile_emitters(vec![(Some(0), props.clone()), (Some(0), props.clone()), (Some(9), props)]);
    let counts: Vec<_> = emitter.emitters().iter().map(|e| (e.live_particles(), e.last_serial() > 0)).collect();
    assert_eq!(counts, [(live, true), (0, false), (0, false)]);
}

#[test]
fn an_emptied_actor_drops_its_ending_and_can_be_filled_again() {
    let settings = EmitterSettings { auto_destroy: true, ..EmitterSettings::default() };
    let mut emitter = Emitter::new(settings, vec![burst()], 1);
    for _ in 0..10 {
        tick(&mut emitter, 0.1);
    }
    assert!(emitter.destroyed());
    emitter.reconcile_emitters(Vec::new());
    assert!(!emitter.destroyed() && emitter.emitters().is_empty());
    assert_eq!(emitter.bounding_box(), None);
    tick(&mut emitter, 0.1);
    assert!(!emitter.destroyed(), "an actor without children is not auto destroyed");
    emitter.reconcile_emitters(vec![(Some(0), burst())]);
    tick(&mut emitter, 0.1);
    assert!(!emitter.destroyed());
    assert!(emitter.emitters()[0].live_particles() > 0);
}

#[test]
fn the_actors_reset_countdown_and_offset_outlast_its_children() {
    let settings = EmitterSettings {
        auto_reset: true,
        time_till_reset_range: Range::new(1.0, 1.0),
        global_offset_range: RangeVector::splat(-5.0, 5.0),
        ..EmitterSettings::default()
    };
    let mut emitter = Emitter::new(settings, vec![stream(4, 10.0)], 1);
    let offset = emitter.global_offset();
    tick(&mut emitter, 0.1);
    emitter.reconcile_emitters(Vec::new());
    tick(&mut emitter, 0.25);
    assert_eq!((emitter.time_till_reset(), emitter.global_offset()), (0.75, offset));
    emitter.reconcile_emitters(vec![(None, stream(4, 10.0))]);
    assert_eq!((emitter.time_till_reset(), emitter.global_offset()), (0.75, offset));
    tick(&mut emitter, 0.25);
    assert_eq!(emitter.time_till_reset(), 0.75, "a running child holds the countdown");
    assert_eq!(emitter.emitters()[0].global_offset(), offset);
}

#[test]
fn a_removed_child_leaves_no_hits_box_or_collision() {
    let one = Range::new(1.0, 1.0);
    let sounding = EmitterProperties {
        use_collision: true,
        use_actor_forces: true,
        collision_sound: CollisionSound::LinearGlobal,
        collision_sound_probability: one,
        sounds: vec![ParticleSound { sound: None, radius: one, pitch: one, volume: one, probability: one }],
        ..single(100.0)
    };
    let far = EmitterProperties { start_location_offset: [0.0, 500.0, 0.0].into(), ..single(0.0) };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![far, sounding], 1);
    tick(&mut emitter, 0.01);
    let owner = Owner { location: [-20.0, 0.0, 0.0].into(), ..Owner::default() };
    emitter.tick_colliding(0.1, owner, &mut |_, end| Some(CollisionHit { location: end, normal: [-1.0, 0.0, 0.0].into() }));
    let (before, on) = (emitter.bounding_box(), emitter.actor_cylinder());
    assert_eq!(emitter.hit_sounds().len(), 1);
    assert!(on.collide && on.radius > 0.0 && on.height > 0.0, "{on:?}");
    let layout = vec![kept(&emitter, 0)];
    emitter.reconcile_emitters(layout);
    assert!(emitter.hit_sounds().is_empty());
    assert!(emitter.bounding_box().is_some() && emitter.bounding_box() != before);
    assert_eq!(emitter.bounding_box(), emitter.emitters[0].bounding_box);
    let off = emitter.actor_cylinder();
    assert!(!off.collide);
    assert_eq!((off.radius, off.height), (on.radius, on.height), "the actor's cylinder never shrinks");
}
