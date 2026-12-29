use super::Emitter;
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

/// The draw order follows retail; a strip's polar shape counts as box (unverified).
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
            _ => offset + props.start_location_range.rand(rng),
        }),
        _ => None,
    }
}

pub(super) fn independent_origin(props: &EmitterProperties, owner: &super::Owner, time: f32) -> Vector {
    match (props.kind, props.location_shape_extend) {
        (EmitterKind::SuperSprite, ShapeExtend::Line) => props.line_start,
        (EmitterKind::Strip, _) => owner.location,
        _ => owner.location + (owner.velocity * time),
    }
}

impl Emitter {
    pub fn set_properties(&mut self, index: usize, props: EmitterProperties) {
        let Some(e) = self.emitters.get_mut(index) else { return };
        e.sprite_bounds = None;
        let disabled = e.props.disabled;
        let real_projection_normal =
            if props.real_projection_normal == Vector::ZERO { e.props.real_projection_normal } else { props.real_projection_normal };
        e.props = EmitterProperties { disabled, real_projection_normal, ..props };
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
        out.clear();
        let Some(e) = self.emitters.get(index).filter(|e| !e.props.disabled && e.active_particles > 1) else { return };
        let to_world = e.to_world(self.owner);
        let order = &e.strip_order;
        out.extend(order.slots[..order.listed].iter().filter_map(|&slot| e.particles.get(slot)).map(|p| StripPoint {
            location: to_world(p.location),
            size: p.size[0],
            color: p.color,
        }));
    }

    pub fn bounds(&self, index: usize, reach: f32) -> Option<(Vector, Vector)> {
        let e = self.emitters.get(index).filter(|e| !e.props.disabled)?;
        if reach == 2.0 && let Some(bounds) = e.sprite_bounds {
            return Some((bounds.min, bounds.max));
        }
        let world = e.to_world(self.owner);
        let (strip, beam) = (e.props.kind == EmitterKind::Strip, e.props.kind == EmitterKind::Beam);
        let mut bounds = None;
        for (slot, p) in e.particles[..e.active_particles].iter().enumerate().filter(|(_, p)| strip || p.active) {
            let reach = reach * p.size[0].abs().max(p.size[1].abs()).max(p.size[2].abs());
            if beam {
                for point in e.beam_points.of_slot(slot) {
                    grow(&mut bounds, world(point.location), reach);
                }
            } else {
                grow(&mut bounds, world(p.location), reach);
            }
        }
        bounds.map(|Bounds { min, max }| (min, max))
    }
}

pub(super) fn grow(bounds: &mut Option<Bounds>, at: Vector, reach: f32) {
    let (start, reach) = (bounds.unwrap_or(Bounds { min: at, max: at }), Vector::new(reach, reach, reach));
    *bounds = Some(start.union(Bounds { min: at - reach, max: at + reach }));
}

#[cfg(test)]
mod tests {
    use super::StripOrder;
    use crate::math::Vector;
    use crate::props::{Range, RangeVector};
    use crate::{Emitter, EmitterKind, EmitterProperties, EmitterSettings, ShapeExtend};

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
}
