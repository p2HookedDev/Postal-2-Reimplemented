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
    pub(crate) width_scale: f32,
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
    let width = stream_radius(stream.kind) * stream.width_scale;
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
    let width = stream_radius(stream.kind) * stream.width_scale;
    for strand in 0..SHEET_STRANDS {
        let first = mesh.vertex_count();
        for ring in rings {
            let look = Shape::Ribbon.look(width, stream.kind, burning(stream, ring, last_ring));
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
#[path = "../../../../p2-tests/unit/p2-render/effects/liquids/stream_ribbon.rs"]
mod tests;
