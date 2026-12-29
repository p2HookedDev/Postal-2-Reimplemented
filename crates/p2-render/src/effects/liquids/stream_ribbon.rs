use std::f32::consts::{E, TAU};

use bevy::math::Vec3;
use p2_handoff::FluidType;

use super::air_draw::{AirMesh, Shape};

pub(crate) const RINGS: usize = 21;
pub(crate) const SIDES: u32 = 8;
const SUBDIVIDE: usize = 4;
const GUSH_SECONDS: f32 = 0.6;
const GUSH_PEAK: f32 = 0.15;
pub(crate) const TRICKLE: f32 = 0.2;
const GUSH_WARP: f32 = 0.12;
const LEAST_POUR: f32 = 100.0;
const SHEET_STRANDS: u32 = 3;
const FRONT_SOFT: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ring {
    pub(crate) at: Vec3,
    pub(crate) way: Vec3,
    pub(crate) along: f32,
    pub(crate) flight: f32,
}

pub(crate) struct StreamDraw {
    pub(crate) kind: FluidType,
    pub(crate) burn_reach: Option<f32>,
    pub(crate) light: Vec3,
    pub(crate) retch: f32,
    pub(crate) speed: f32,
    pub(crate) fall: f32,
}

pub(crate) fn stream_radius(kind: FluidType) -> f32 {
    match kind {
        FluidType::Blood => 0.5,
        FluidType::Puke | FluidType::BloodyPuke => 1.65,
        FluidType::Gas => 0.71,
        FluidType::Napalm => 0.4,
        FluidType::Urine | FluidType::BloodyUrine | FluidType::Gonorrhea => 0.29,
    }
}

pub(crate) fn paste(kind: FluidType) -> bool {
    matches!(kind, FluidType::Puke | FluidType::BloodyPuke)
}

pub(crate) fn gush(kind: FluidType, seconds: f32) -> f32 {
    if !paste(kind) {
        return 1.0;
    }
    let turns = seconds / GUSH_SECONDS;
    let x = (turns + GUSH_WARP * (turns * 2.3).sin()).rem_euclid(1.0) / GUSH_PEAK;
    TRICKLE + (1.0 - TRICKLE) * x * (1.0 - x).exp() / (GUSH_PEAK * E)
}

pub(crate) fn cut_at_hit(nozzle: Vec3, points: &[Vec3], hit: &impl Fn(Vec3, Vec3) -> Option<(Vec3, Vec3)>) -> (Vec<Vec3>, Option<Vec3>) {
    let mut path = points.to_vec();
    if path.last().is_some_and(|last| last.distance_squared(nozzle) < path[0].distance_squared(nozzle)) {
        path.reverse();
    }
    for index in 1..path.len() {
        if let Some((at, normal)) = hit(path[index - 1], path[index]) {
            path.truncate(index);
            path.push(at);
            return (path, Some(normal));
        }
    }
    (path, None)
}

fn catmull([a, b, c, d]: [Vec3; 4], t: f32) -> Vec3 {
    0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t)
}

pub(crate) fn stream_arc(path: &[Vec3]) -> Vec<Ring> {
    if path.len() < 2 {
        return Vec::new();
    }
    let last = path.len() as isize - 1;
    let at = |index: isize| path[index.clamp(0, last) as usize];
    let dense: Vec<Vec3> = (0..last)
        .flat_map(|index| (0..SUBDIVIDE).map(move |step| catmull([at(index - 1), at(index), at(index + 1), at(index + 2)], step as f32 / SUBDIVIDE as f32)))
        .chain(path.last().copied())
        .collect();
    let lengths: Vec<f32> = std::iter::once(0.0)
        .chain(dense.windows(2).scan(0.0, |total, pair| {
            *total += pair[0].distance(pair[1]);
            Some(*total)
        }))
        .collect();
    let end = lengths[lengths.len() - 1];
    if end <= 0.0 {
        return Vec::new();
    }
    (0..RINGS)
        .map(|ring| {
            let want = end * ring as f32 / (RINGS - 1) as f32;
            let next = lengths.partition_point(|&length| length < want).clamp(1, dense.len() - 1);
            let span = lengths[next] - lengths[next - 1];
            let share = if span > 0.0 { (want - lengths[next - 1]) / span } else { 0.0 };
            Ring { at: dense[next - 1].lerp(dense[next], share), way: (dense[next] - dense[next - 1]).normalize_or_zero(), along: want, flight: 0.0 }
        })
        .collect()
}

pub(crate) fn time_arc(rings: &mut [Ring], speed: f32, fall: f32) -> f32 {
    let Some(first) = rings.first().copied() else { return 0.0 };
    let launch = speed.max(LEAST_POUR);
    let mut previous = first;
    let mut velocity = launch;
    for ring in rings {
        let next = (launch * launch + 2.0 * fall * (first.at.y - ring.at.y)).max(0.25 * launch * launch).sqrt();
        ring.flight = previous.flight + 2.0 * (ring.along - previous.along) / (velocity + next);
        previous = *ring;
        velocity = next;
    }
    velocity
}

fn burning(stream: &StreamDraw, ring: &Ring, landing: &Ring) -> f32 {
    stream.burn_reach.map_or(0.0, |reach| ((reach - ring.at.distance(landing.at)) / FRONT_SOFT + 0.5).clamp(0.0, 1.0))
}

pub(crate) fn ring_vertices(rings: &[Ring], stream: &StreamDraw, mesh: &mut AirMesh) {
    if paste(stream.kind) { sheet_vertices(rings, stream, mesh) } else { tube_vertices(rings, stream, mesh) }
}

fn tube_vertices(rings: &[Ring], stream: &StreamDraw, mesh: &mut AirMesh) {
    let (Some(first_ring), Some(last_ring)) = (rings.first(), rings.last()) else { return };
    let width = stream_radius(stream.kind);
    let pour = stream.speed.max(LEAST_POUR);
    let mut side = first_ring.way.normalize_or(Vec3::NEG_Y).any_orthonormal_vector();
    let first = mesh.vertex_count();
    for ring in rings {
        let way = ring.way.normalize_or(Vec3::NEG_Y);
        side = (side - way * side.dot(way)).normalize_or(way.any_orthonormal_vector());
        let across = way.cross(side);
        let now = (pour * pour + 2.0 * stream.fall * (first_ring.at.y - ring.at.y)).max(0.25 * pour * pour).sqrt();
        let radius = width * (pour / now).sqrt();
        let phase = (stream.retch - ring.flight) * if stream.kind == FluidType::Gas { 29.0 } else { 51.0 };
        let loose = (ring.along.min(last_ring.along - ring.along) / 16.0).clamp(0.0, 1.0);
        let swing = (ring.flight * 4.0).min(1.0) * loose * if stream.kind == FluidType::Gas { 0.48 } else { 0.86 };
        let center = ring.at + swing * (side * phase.sin() + across * (phase * 1.63).cos());
        let look = Shape::Tube.look(width, stream.kind, burning(stream, ring, last_ring));
        for corner in 0..SIDES {
            let turn = TAU * corner as f32 / SIDES as f32;
            let offset = (side * turn.cos() + across * turn.sin()) * radius;
            mesh.vertex(center, offset, [corner as f32, (ring.flight - stream.retch) * pour], stream.light.extend(ring.flight), look, way.extend(pour));
        }
    }
    for ring in 1..rings.len() as u32 {
        let base = first + (ring - 1) * SIDES;
        for corner in 0..SIDES {
            let [a, b] = [base + corner, base + (corner + 1) % SIDES];
            mesh.indices.extend([a, b, b + SIDES, a, b + SIDES, a + SIDES]);
        }
    }
}

fn sheet_vertices(rings: &[Ring], stream: &StreamDraw, mesh: &mut AirMesh) {
    let Some(last_ring) = rings.last() else { return };
    let pour = stream.speed.max(LEAST_POUR);
    for strand in 0..SHEET_STRANDS {
        let first = mesh.vertex_count();
        for ring in rings {
            let look = Shape::Ribbon.look(stream_radius(stream.kind), stream.kind, burning(stream, ring, last_ring));
            let emitted = stream.retch - ring.flight;
            let swell = gush(stream.kind, emitted).sqrt();
            for side in [-1.0, 1.0] {
                let corner = [side * (strand + 1) as f32, -emitted * pour];
                mesh.vertex(ring.at, ring.way * swell, corner, stream.light.extend((ring.flight / 0.38).min(1.0)), look, ring.way.extend(stream.speed));
            }
        }
        for ring in 1..rings.len() as u32 {
            let base = first + (ring - 1) * 2;
            mesh.indices.extend([base, base + 1, base + 2, base + 1, base + 3, base + 2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(count: usize) -> Vec<Vec3> {
        (0..count).map(|index| Vec3::new(index as f32 * 10.0, 0.0, 0.0)).collect()
    }

    fn no_hit(_: Vec3, _: Vec3) -> Option<(Vec3, Vec3)> {
        None
    }

    fn stream(kind: FluidType) -> StreamDraw {
        StreamDraw { kind, burn_reach: None, light: Vec3::ONE, retch: 0.0, speed: 200.0, fall: 950.0 }
    }

    #[test]
    fn fire_climbs_from_where_the_stream_lands() {
        assert!(stream_radius(FluidType::Gas) > 1.4 * stream_radius(FluidType::Urine));
        let rings = stream_arc(&line(21));
        let lit = StreamDraw { burn_reach: Some(90.0), ..stream(FluidType::Gas) };
        let landing = &rings[RINGS - 1];
        assert_eq!(burning(&lit, landing, landing), 1.0);
        assert_eq!(burning(&lit, &rings[0], landing), 0.0);
        assert!(rings.iter().all(|ring| burning(&stream(FluidType::Gas), ring, landing) == 0.0));
        let mut mesh = AirMesh::default();
        tube_vertices(&rings, &lit, &mut mesh);
        let burn = |vertex: usize| mesh.looks[vertex][3];
        assert_eq!((burn(0), burn((RINGS - 1) * SIDES as usize)), (0.0, 1.0));
    }

    #[test]
    fn the_arc_runs_from_the_nozzle_through_every_strip_point() {
        let mut points = line(5);
        points.reverse();
        let rings = stream_arc(&cut_at_hit(Vec3::ZERO, &points, &no_hit).0);
        assert_eq!(rings.len(), RINGS);
        assert!(rings[0].at.distance(Vec3::ZERO) < 1e-4);
        assert!(rings[RINGS - 1].at.distance(Vec3::new(40.0, 0.0, 0.0)) < 1e-3);
        assert!((rings[RINGS - 1].along - 40.0).abs() < 1e-3);
        assert!(rings.iter().all(|ring| ring.way.distance(Vec3::X) < 1e-4 && ring.at.y.abs() < 1e-4));
        assert!(stream_arc(&points[..1]).is_empty());
    }

    #[test]
    fn the_arc_ends_where_it_first_meets_the_level() {
        let wall = |from: Vec3, to: Vec3| (from.x < 25.0 && to.x >= 25.0).then(|| (Vec3::new(25.0, 0.0, 0.0), Vec3::NEG_X));
        let (path, normal) = cut_at_hit(Vec3::ZERO, &line(5), &wall);
        assert_eq!(normal, Some(Vec3::NEG_X));
        assert_eq!(path.len(), 4);
        let rings = stream_arc(&path);
        assert!(rings[RINGS - 1].at.distance(Vec3::new(25.0, 0.0, 0.0)) < 1e-3);
    }

    #[test]
    fn travel_time_tracks_gravity_and_is_independent_of_the_end_of_the_jet() {
        let mut short = stream_arc(&line(3));
        let mut long = stream_arc(&line(5));
        assert_eq!(time_arc(&mut [], 0.0, 0.0), 0.0);
        time_arc(&mut short, 200.0, 0.0);
        time_arc(&mut long, 200.0, 0.0);
        assert!((short[20].flight - 0.1).abs() < 1e-5);
        assert!((long[10].flight - short[20].flight).abs() < 1e-5);
        let mut falling = stream_arc(&[Vec3::ZERO, Vec3::NEG_Y * 100.0]);
        assert!(time_arc(&mut falling, 200.0, 1000.0) > 400.0);
        assert!(falling.windows(2).all(|pair| pair[0].flight < pair[1].flight));
        assert!(falling[20].flight < 0.5);
    }

    #[test]
    fn a_jet_is_a_closed_tube_that_thins_as_it_falls() {
        let mut mesh = AirMesh::default();
        let falling: Vec<Vec3> = (0..5).map(|index| Vec3::new(0.0, -(index as f32) * 30.0, 0.0)).collect();
        let rings = stream_arc(&falling);
        tube_vertices(&rings, &stream(FluidType::Urine), &mut mesh);
        assert_eq!(mesh.vertex_count(), RINGS as u32 * SIDES);
        assert_eq!(mesh.indices.len(), (RINGS - 1) * SIDES as usize * 6);
        assert_eq!(mesh.indices.iter().max().copied(), Some(RINGS as u32 * SIDES - 1));
        let radius = |vertex: usize| Vec3::from_array(mesh.ways[vertex]).length();
        let (top, bottom) = (radius(0), radius((RINGS - 1) * SIDES as usize));
        assert!((top - stream_radius(FluidType::Urine)).abs() < 1e-4 && bottom < top * 0.9, "{top} {bottom}");
        assert!((0..SIDES as usize).all(|vertex| Vec3::from_array(mesh.ways[vertex]).dot(Vec3::NEG_Y).abs() < 1e-4), "the ring lies across the arc");
    }

    #[test]
    fn puke_pours_as_a_sheet_of_ropes() {
        let mut mesh = AirMesh::default();
        let rings = stream_arc(&line(3));
        ring_vertices(&rings, &stream(FluidType::Puke), &mut mesh);
        let vertices = RINGS * 2 * SHEET_STRANDS as usize;
        assert_eq!(mesh.vertex_count() as usize, vertices);
        assert_eq!(mesh.indices.iter().max().copied(), Some(vertices as u32 - 1));
    }

    #[test]
    fn texture_and_surge_follow_the_same_emission_time() {
        let mut rings = stream_arc(&line(7));
        let mut stream = stream(FluidType::BloodyPuke);
        time_arc(&mut rings, stream.speed, stream.fall);
        stream.retch = 0.4;
        let mut mesh = AirMesh::default();
        sheet_vertices(&rings, &stream, &mut mesh);
        for (i, ring) in rings.iter().enumerate() {
            let when = -mesh.corners[i * 2][1] / stream.speed;
            assert!((when - (stream.retch - ring.flight)).abs() < 1e-5);
            assert!((Vec3::from_array(mesh.ways[i * 2]).length_squared() - gush(stream.kind, when)).abs() < 1e-5);
        }
    }

    #[test]
    fn puke_gushes_but_pours_its_mean_and_other_streams_flow_steady() {
        let samples = 60_000;
        let mean = (0..samples).map(|step| gush(FluidType::Puke, step as f32 * 0.001)).sum::<f32>() / samples as f32;
        assert!((mean - 1.0).abs() < 0.05, "{mean}");
        let (low, high) = (0..600).map(|step| gush(FluidType::Puke, step as f32 * 0.001)).fold((f32::MAX, 0.0_f32), |(low, high), flow| (low.min(flow), high.max(flow)));
        assert!(low < TRICKLE + 0.05 && high > 2.0, "{low} {high}");
        assert_eq!(gush(FluidType::Urine, 0.3), 1.0);
        assert!(!paste(FluidType::Blood) && paste(FluidType::BloodyPuke));
    }
}
