use super::Beam;
use crate::math::Vector;
use crate::props::{BeamEnd, BeamEndPoint, BeamProperties, Range, RangeVector};
use crate::{CollisionHit, Emitter, EmitterKind, EmitterProperties, EmitterSettings, Owner, PropertyValue};

const AT: [f32; 3] = [10.0, 20.0, 30.0];

fn along_x(distance: f32) -> RangeVector {
    RangeVector { x: Range::new(distance, distance), y: Range::new(0.0, 0.0), z: Range::new(0.0, 0.0) }
}

fn emitter(beam: BeamProperties, start_velocity_range: RangeVector) -> Emitter {
    let props = EmitterProperties {
        kind: EmitterKind::Beam,
        max_particles: 1,
        lifetime_range: Range::new(1.0, 1.0),
        seconds_before_inactive: 0.0,
        start_velocity_range,
        beam,
        ..EmitterProperties::default()
    };
    Emitter::new(EmitterSettings::default(), vec![props], 1)
}

fn offset_beam(low_points: i32, high_points: i32) -> BeamProperties {
    BeamProperties {
        end_by: BeamEnd::Offset,
        end_points: vec![BeamEndPoint { actor_tag: String::new(), offset: along_x(100.0), weight: 0.0 }],
        low_points,
        high_points,
        ..BeamProperties::default()
    }
}

fn only_beam(emitter: &Emitter) -> Beam {
    let mut beams = emitter.beams(0);
    assert_eq!(beams.len(), 1);
    beams.remove(0)
}

fn assert_near(at: Vector, expected: [f32; 3]) {
    assert!((0..3).all(|axis| (at[axis] - expected[axis]).abs() < 1e-3), "{at:?} is not {expected:?}");
}

#[test]
fn points_run_evenly_to_the_end() {
    let mut emitter = emitter(offset_beam(3, 5), along_x(0.0));
    emitter.tick(1.0, AT.into(), [0; 3].into());
    let beam = only_beam(&emitter);
    assert_eq!(beam.points.len(), 5);
    for (i, point) in beam.points.iter().enumerate() {
        assert_near(point.location, [10.0 + 25.0 * i as f32, 20.0, 30.0]);
        assert!((point.fraction - 0.25 * i as f32).abs() < 1e-5, "{point:?}");
    }
}

#[test]
fn end_is_pinned_unless_noise_determines_it() {
    let noisy = BeamProperties { low_noise: RangeVector::splat(3.0, 3.0), high_noise: RangeVector::splat(5.0, 5.0), ..offset_beam(2, 3) };
    let mut pinned = emitter(noisy.clone(), along_x(0.0));
    pinned.tick(1.0, AT.into(), [0; 3].into());
    let points = only_beam(&pinned).points;
    assert_near(points[0].location, AT);
    assert_near(points[1].location, [65.0, 25.0, 35.0]);
    assert_near(points[2].location, [110.0, 20.0, 30.0]);

    let mut free = emitter(BeamProperties { noise_determines_end_point: true, ..noisy }, along_x(0.0));
    free.tick(1.0, AT.into(), [0; 3].into());
    assert_near(only_beam(&free).points[2].location, [118.0, 28.0, 38.0]);
}

#[test]
fn velocity_end_and_the_bolt_stays() {
    let mut emitter = emitter(BeamProperties::default(), along_x(150.0));
    emitter.tick(1.0, AT.into(), [0; 3].into());
    let spawned = only_beam(&emitter);
    assert_eq!(spawned.points.len(), 10);
    assert_near(spawned.points[9].location, [160.0, 20.0, 30.0]);
    emitter.tick(0.1, AT.into(), [0; 3].into());
    assert_eq!(only_beam(&emitter).points, spawned.points);
}

#[test]
fn trace_ends_at_the_hit() {
    let beam = BeamProperties { end_by: BeamEnd::TraceOffset, ..offset_beam(3, 5) };
    let mut emitter = emitter(beam, along_x(0.0));
    let owner = Owner { location: AT.into(), ..Owner::default() };
    emitter.tick_colliding(1.0, owner, &mut |_, _| Some(CollisionHit { location: [50.0, 20.0, 30.0].into(), normal: [-1.0, 0.0, 0.0].into() }));
    let points = only_beam(&emitter).points;
    assert_near(points[2].location, [30.0, 20.0, 30.0]);
    assert_near(points[4].location, [50.0, 20.0, 30.0]);
}

#[test]
fn actor_end_reaches_the_found_actor() {
    let beam = |end_points| BeamProperties { end_by: BeamEnd::Actor, end_points, ..offset_beam(3, 5) };
    let mut found = emitter(beam(offset_beam(3, 5).end_points), along_x(0.0));
    found.set_beam_hit_actors(0, &[Some(Vector::from([50.0, 60.0, 30.0]))]);
    found.tick(1.0, AT.into(), [0; 3].into());
    let points = only_beam(&found).points;
    assert_near(points[2].location, [30.0, 40.0, 30.0]);
    assert_near(points[4].location, [50.0, 60.0, 30.0]);

    let mut missing = emitter(beam(offset_beam(3, 5).end_points), along_x(0.0));
    missing.set_beam_hit_actors(0, &[None]);
    missing.tick(1.0, AT.into(), [0; 3].into());
    assert_near(only_beam(&missing).points[4].location, [0.0; 3]);

    let mut unlisted = emitter(beam(Vec::new()), along_x(0.0));
    unlisted.tick(1.0, AT.into(), [0; 3].into());
    assert_near(only_beam(&unlisted).points[4].location, [0.0; 3]);
}

#[test]
fn end_points_read_positionally() {
    let range = |v: f32| PropertyValue::Struct(vec![PropertyValue::Float(v), PropertyValue::Float(v)]);
    let lookup = |name: &str| match name {
        "DetermineEndPointBy" => Some(PropertyValue::Int(4)),
        "BeamEndPoints" => Some(PropertyValue::Array(vec![PropertyValue::Struct(vec![
            PropertyValue::Int(0),
            PropertyValue::Struct(vec![range(7.0), range(0.0), range(0.0)]),
            PropertyValue::Float(2.0),
        ])])),
        _ => None,
    };
    let beam = EmitterProperties::from_lookup(lookup).beam;
    assert_eq!(beam.end_by, BeamEnd::TraceOffset);
    assert_eq!(beam.end_points, vec![BeamEndPoint { actor_tag: String::new(), offset: along_x(7.0), weight: 2.0 }]);
    assert_eq!((beam.low_points, beam.high_points), (3, 10));
}
