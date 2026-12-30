use super::{Emitter, Owner, ParticleEmitter};
use crate::Rng;
use crate::math::{Vector, vrand};
use p2_math::Bounds;
use crate::props::{EmitterKind, EmitterProperties, ShapeExtend, StartLocationShape};

/// The full turn of the circle start shape: 6.28, as retail.
#[expect(clippy::approx_constant, reason = "BaseFX.dll multiplies by 6.28, not 2 pi")]
const CIRCLE_TURN: f32 = 6.28;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripPoint {
    pub location: Vector,
    pub size: f32,
    pub color: [u8; 4],
}

/// A strip's particle slots, newest first; the last listed slot is stale, as retail's, so it is never drawn.
#[derive(Debug, Clone, Default)]
pub(super) struct StripOrder {
    slots: Vec<usize>,
    listed: usize,
}

impl StripOrder {
    pub(super) fn new(props: &EmitterProperties, slots: usize) -> Self {
        if props.kind != EmitterKind::Strip {
            return Self::default();
        }
        Self { slots: (0..slots).collect(), listed: 0 }
    }

    pub(super) fn spawned(&mut self, index: usize, active: usize) {
        let count = active.max(index + 1).min(self.slots.len());
        let Some(&first) = self.slots.first() else { return };
        self.listed = 1;
        let (mut written, mut next, mut read) = (index, first, 0);
        while read + 1 < count {
            let current = next;
            self.slots[self.listed - 1] = written;
            loop {
                read += 1;
                next = self.slots[read];
                if read + 1 >= count || next != index {
                    break;
                }
            }
            self.listed += 1;
            written = current;
        }
    }
}

pub(super) fn spawns(props: &EmitterProperties) -> bool {
    props.kind != EmitterKind::SuperSprite || props.allow_particle_spawn
}

pub(super) fn strip_spawns(props: &EmitterProperties) -> bool {
    props.allow_particle_spawn && props.max_particles != 0
}

pub(super) fn start_location(props: &EmitterProperties, rng: &mut Rng) -> Option<Vector> {
    let offset = props.start_location_offset;
    match (props.kind, props.location_shape_extend) {
        (EmitterKind::SuperSprite, ShapeExtend::Line) => {
            let range = props.start_location_range.rand(rng);
            let along = (props.line_end - props.line_start) * rng.frand();
            Some((offset + range) + along)
        }
        (EmitterKind::SuperSprite, ShapeExtend::Circle) => {
            let angle = rng.frand() * CIRCLE_TURN;
            let (r1, r2) = (props.sphere_radius_range.rand(rng), props.sphere_radius_range.rand(rng));
            let z = props.start_location_range.z.rand(rng);
            Some(offset + [angle.cos() * r1, angle.sin() * r2, z].into())
        }
        (EmitterKind::SuperSprite, ShapeExtend::Other) => Some(offset),
        (EmitterKind::Strip, _) => Some(match props.start_location_shape {
            StartLocationShape::Sphere => {
                let direction = vrand(rng);
                offset + (direction * props.sphere_radius_range.rand(rng))
            }
            StartLocationShape::Box => offset + props.start_location_range.rand(rng),
            StartLocationShape::Polar => offset,
        }),
        _ => None,
    }
}

pub(super) fn independent_origin(props: &EmitterProperties, owner: &Owner, time: f32) -> Vector {
    match (props.kind, props.location_shape_extend) {
        (EmitterKind::SuperSprite, ShapeExtend::Line) => props.line_start,
        (EmitterKind::Strip, _) => owner.location,
        _ => owner.location + (owner.velocity * time),
    }
}

impl ParticleEmitter {
    pub(super) fn set_properties(&mut self, mut props: EmitterProperties) {
        self.sprite_bounds = None;
        if props.slot_count() != self.particles.len() {
            props.max_active_particles = Some(self.particles.len() as i32);
        }
        let disabled = self.props.disabled;
        let real_projection_normal = if !props.initialized && props.real_projection_normal == Vector::ZERO {
            self.props.real_projection_normal
        } else {
            props.real_projection_normal
        };
        self.props = EmitterProperties { disabled, real_projection_normal, ..props };
    }

    pub fn bounds(&self, owner: Owner, reach: f32) -> Option<(Vector, Vector)> {
        if self.props.disabled {
            return None;
        }
        if reach == 2.0 && let Some(bounds) = self.sprite_bounds {
            return Some((bounds.min, bounds.max));
        }
        let world = self.to_world(owner);
        let strip = self.props.kind == EmitterKind::Strip;
        let mut bounds = None;
        for (slot, p) in self.particles[..self.active_particles].iter().enumerate().filter(|(_, p)| strip || p.active) {
            let reach = reach * p.size[0].abs().max(p.size[1].abs()).max(p.size[2].abs());
            match self.props.kind {
                EmitterKind::Beam => {
                    for point in self.beam_points.of_slot(slot) {
                        grow(&mut bounds, world(point.location), reach);
                    }
                }
                EmitterKind::Spark => {
                    for point in self.sparks.points(slot, p.time, self.props.acceleration) {
                        grow(&mut bounds, world(point), 0.0);
                    }
                }
                EmitterKind::Sprite | EmitterKind::SuperSprite => grow_sprite(&mut bounds, world(p.location), world(p.old_location), reach),
                EmitterKind::Strip | EmitterKind::Mesh => grow(&mut bounds, world(p.location), reach),
            }
        }
        bounds.map(|Bounds { min, max }| (min, max))
    }

    pub fn strip_into(&self, owner: Owner, out: &mut Vec<StripPoint>) {
        out.clear();
        if self.props.disabled || self.active_particles <= 1 {
            return;
        }
        let to_world = self.to_world(owner);
        let order = &self.strip_order;
        out.extend(order.slots[..order.listed].iter().filter_map(|&slot| self.particles.get(slot)).map(|p| StripPoint {
            location: to_world(p.location),
            size: p.size[0],
            color: p.color,
        }));
    }
}

impl Emitter {
    pub fn set_properties(&mut self, index: usize, props: EmitterProperties) {
        if let Some(e) = self.emitters.get_mut(index) {
            e.set_properties(props);
        }
    }

    pub fn set_line(&mut self, index: usize, start: Vector, end: Vector) {
        if let Some(e) = self.emitters.get_mut(index) {
            e.props.line_start = start;
            e.props.line_end = end;
        }
    }

    pub fn strip(&self, index: usize) -> Vec<StripPoint> {
        let mut points = Vec::new();
        self.strip_into(index, &mut points);
        points
    }

    pub fn strip_into(&self, index: usize, out: &mut Vec<StripPoint>) {
        match self.emitters.get(index) {
            Some(e) => e.strip_into(self.owner, out),
            None => out.clear(),
        }
    }

    pub fn bounds(&self, index: usize, reach: f32) -> Option<(Vector, Vector)> {
        self.emitters.get(index)?.bounds(self.owner, reach)
    }
}

pub(super) fn grow_sprite(bounds: &mut Option<Bounds>, at: Vector, previous: Vector, reach: f32) {
    grow(bounds, at, reach);
    if at != previous {
        grow(bounds, previous + (previous - at), reach);
    }
}

pub(super) fn grow(bounds: &mut Option<Bounds>, at: Vector, reach: f32) {
    let (start, reach) = (bounds.unwrap_or(Bounds { min: at, max: at }), Vector::new(reach, reach, reach));
    *bounds = Some(start.union(Bounds { min: at - reach, max: at + reach }));
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-particles/sim/basefx.rs"]
mod tests;
