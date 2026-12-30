use super::{SparkLine, SparkTrack};
use crate::math::Vector;
use crate::props::{Range, RangeVector, SparkProperties};
use crate::{CoordinateSystem, Emitter, EmitterKind, EmitterProperties, EmitterSettings, Owner, ParticleEmitter};

const AT: [f32; 3] = [10.0, 20.0, 30.0];

fn assert_near(at: Vector, expected: [f32; 3]) {
    assert!((0..3).all(|axis| (at[axis] - expected[axis]).abs() < 1e-3), "{at:?} is not {expected:?}");
}

fn track(velocity: [f32; 3]) -> SparkTrack {
    SparkTrack { time_between_segments: 0.1, start_location: Vector::ZERO, start_velocity: velocity.into() }
}

#[test]
fn segments_open_one_per_time_between_segments() {
    let track = track([100.0, 0.0, 0.0]);
    let ends: Vec<[f32; 2]> = (0..5).map(|i| track.segment(0.25, i, Vector::ZERO).map(|end| end[0])).collect();
    let expected = [[25.0, 15.0], [15.0, 5.0], [5.0, 0.0], [0.0, 0.0], [0.0, 0.0]];
    for (got, want) in ends.iter().zip(expected) {
        assert!((got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3, "{ends:?}");
    }
}

#[test]
fn acceleration_counts_twice_over_the_path() {
    let track = SparkTrack { time_between_segments: 0.5, ..track([0.0; 3]) };
    let [from, to] = track.segment(1.0, 0, [0.0, 0.0, -10.0].into());
    assert_near(from, [0.0, 0.0, -10.0]);
    assert_near(to, [0.0, 0.0, -2.5]);
}

#[test]
fn each_live_spark_draws_its_segments_along_its_start_path() {
    let props = EmitterProperties {
        kind: EmitterKind::Spark,
        max_particles: 2,
        lifetime_range: Range::new(1.0, 1.0),
        seconds_before_inactive: 0.0,
        start_velocity_range: RangeVector { x: Range::new(50.0, 50.0), y: Range::new(0.0, 0.0), z: Range::new(0.0, 0.0) },
        acceleration: [0.0, 0.0, -20.0].into(),
        spark: SparkProperties { line_segments_range: Range::new(1.0, 3.0), time_between_segments_range: Range::new(0.05, 0.05), ..SparkProperties::default() },
        ..EmitterProperties::default()
    };
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![props], 1);
    emitter.tick(0.3, AT.into(), [0; 3].into());
    emitter.tick(0.3, AT.into(), [0; 3].into());
    let mut lines: Vec<SparkLine> = Vec::new();
    emitter.sparks_into(0, &mut lines);
    let e = &emitter.emitters[0];
    let live: Vec<_> = e.live().collect();
    assert!(!live.is_empty());
    assert_eq!(lines.len(), live.len() * 3);
    for ((slot, p), drawn) in live.iter().zip(lines.chunks(3)) {
        let track = e.sparks.tracks[*slot];
        assert!((track.time_between_segments - 0.05).abs() < 1e-6);
        for (i, line) in drawn.iter().enumerate() {
            let [from, to] = track.segment(p.time, i, [0.0, 0.0, -20.0].into());
            assert_eq!((line.from, line.to, line.color), (from, to, p.color));
            assert!((line.v - i as f32 / 3.0).abs() < 1e-6);
        }
        assert!(drawn.windows(2).all(|pair| pair[0].to == pair[1].from));
    }
}

fn falling_sparks(max_particles: i32, initial_particles_per_second: f32) -> EmitterProperties {
    EmitterProperties {
        kind: EmitterKind::Spark,
        max_particles,
        initial_particles_per_second,
        automatic_initial_spawning: false,
        respawn_dead_particles: false,
        lifetime_range: Range::new(1.0, 1.0),
        seconds_before_inactive: 0.0,
        start_velocity_range: RangeVector { x: Range::new(1000.0, 1000.0), ..RangeVector::default() },
        acceleration: [0.0, 0.0, -950.0].into(),
        spark: SparkProperties { time_between_segments_range: Range::new(0.1, 0.1), ..SparkProperties::default() },
        ..EmitterProperties::default()
    }
}

fn drawn_box(e: &ParticleEmitter, owner: Owner) -> Option<(Vector, Vector)> {
    let mut lines = Vec::new();
    e.sparks_into(owner, &mut lines);
    let bounds = p2_math::Bounds::from_points(lines.iter().flat_map(|line| [line.from, line.to]));
    (!lines.is_empty()).then_some((bounds.min, bounds.max))
}

#[test]
fn bounds_are_the_box_of_the_drawn_lines_through_a_sparks_life() {
    let moved = Owner { location: [-400.0, 60.0, 8.0].into(), rotation: [4000, 16384, 9000].into(), ..Owner::default() };
    for coordinate_system in [CoordinateSystem::Independent, CoordinateSystem::Relative] {
        let props = EmitterProperties { coordinate_system, ..falling_sparks(3, 10.0) };
        let mut emitter = Emitter::new(EmitterSettings::default(), vec![props], 1);
        let mut live = Vec::new();
        for step in 0..35 {
            emitter.tick(0.05, AT.into(), [0; 3].into());
            let ticked = *emitter.owner();
            let e = &mut emitter.emitters[0];
            live.push(e.live_particles());
            for owner in [ticked, moved] {
                assert_eq!(e.bounds(owner, 2.0), drawn_box(e, owner), "{coordinate_system:?} step {step}");
            }
            e.set_disabled(true);
            assert_eq!((e.bounds(ticked, 2.0), drawn_box(e, ticked)), (None, None));
            e.set_disabled(false);
        }
        live.dedup();
        assert_eq!(live, [0, 1, 2, 3, 2, 1, 0], "{coordinate_system:?}");
    }
}

#[test]
fn a_long_accelerated_tail_grows_the_visible_box_but_not_the_actors() {
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![falling_sparks(1, 1000.0)], 1);
    for _ in 0..50 {
        emitter.tick(1.0 / 60.0, Vector::ZERO, [0; 3].into());
    }
    let particle = emitter.emitters[0].particles[0];
    let (min, _) = emitter.bounds(0, 2.0).expect("a live spark");
    let reach = 2.0 * particle.size[0];
    assert!(min.x < particle.location.x - reach && min.z < particle.location.z - 100.0, "{min:?} {particle:?}");
    assert_eq!(emitter.bounding_box(), Some((particle.location, particle.location)));
}

#[test]
fn other_kinds_draw_no_sparks() {
    let mut emitter = Emitter::new(EmitterSettings::default(), vec![EmitterProperties { max_particles: 1, ..EmitterProperties::default() }], 1);
    emitter.tick(0.5, AT.into(), [0; 3].into());
    let mut lines = vec![SparkLine { from: Vector::ZERO, to: Vector::ZERO, v: 0.0, color: [0; 4] }];
    emitter.sparks_into(0, &mut lines);
    assert!(lines.is_empty());
}
