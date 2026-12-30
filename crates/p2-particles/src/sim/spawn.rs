use super::{
    CollisionHit, FirstUpdate, MAX_SPAWN_PASSES, Others, Owner, Particle, ParticleEmitter, SpawnContext, basefx,
};
use super::beam::Branch;
use crate::math::{Rotator, Vector};
use crate::math::vrand;
use p2_math::{QUARTER_TURN, RETAIL_UNITS_PER_TURN};
use crate::props::{CoordinateSystem, EmitterKind, EmitterProperties};
use crate::props::{RangeVector, RotationSource, StartLocationShape, VelocityDirection};
use crate::Rng;

impl ParticleEmitter {
    fn spawn_on_surface(&mut self, hit: CollisionHit, dt: f32, velocity_scale: Option<RangeVector>, context: SpawnContext) {
        let SpawnContext { owner, rng, others } = context;
        if self.particles.is_empty() {
            return;
        }
        let index = self.particle_index;
        self.spawn_particle(index, dt, FirstUpdate::Run, Some(hit.location), SpawnContext { owner, rng: &mut *rng, others });
        if let Some(range) = velocity_scale {
            let add_velocity = hit.normal * range.rand(rng);
            let p = &mut self.particles[index];
            p.velocity += add_velocity;
        }
        self.advance_slot(self.particles.len());
    }

    pub(super) fn advance_slot(&mut self, limit: usize) {
        // Script, collision and branch spawns may arrive after the bounds walk.
        self.live_count = None;
        self.sprite_bounds = None;
        let next = self.particle_index + 1;
        self.active_particles = self.active_particles.max(next);
        self.particle_index = next % limit;
    }

    pub(super) fn spawn_particles(&mut self, fraction: f32, pps: f32, dt: f32, owner: &Owner, rng: &mut Rng, others: &Others) -> f32 {
        if !basefx::spawns(&self.props) {
            return 0.0;
        }
        let max = self.particles.len();
        let total = pps * dt + fraction;
        let whole = total.floor();
        let interval = 1.0 / pps;
        let first = (interval * fraction + dt) - interval;
        let count = (whole.max(0.0) as usize).min(max);
        for k in 0..count {
            self.spawn_particle(self.particle_index, first - k as f32 * interval, FirstUpdate::Skip, None, SpawnContext { owner, rng: &mut *rng, others });
            self.advance_slot(max);
        }
        // An infinite rate fills the pool at once; inf - inf would leave a NaN fraction that blocks every later spawn.
        if total.is_finite() { total - whole } else { 0.0 }
    }

    pub(super) fn accepts_spawn(&self) -> bool {
        let props = &self.props;
        if props.kind == EmitterKind::Strip {
            basefx::strip_spawns(props)
        } else {
            props.max_particles != 0 && !props.kill_pending && props.lifetime_range.max > 0.0
        }
    }

    pub(super) fn spawn_particle(&mut self, index: usize, time: f32, first_update: FirstUpdate, at: Option<Vector>, context: SpawnContext) {
        if self.accepts_spawn() {
            self.spawn_accepted(index, time, first_update, at, context);
        }
    }

    pub(super) fn spawn_accepted(&mut self, index: usize, time: f32, first_update: FirstUpdate, at: Option<Vector>, context: SpawnContext) {
        let SpawnContext { owner, rng, others } = context;
        let (mut time, mut fresh, mut at) = (time, first_update == FirstUpdate::Skip, at);
        let mut passes = 0;
        loop {
            let context = SpawnContext { owner, rng: &mut *rng, others };
            let Some((age, max_lifetime)) = self.start_particle(index, time, fresh, at, context) else { return };
            passes += 1;
            let over = max_lifetime < age && max_lifetime != 0.0;
            if !over {
                break;
            }
            let remainder = age % max_lifetime;
            if passes == MAX_SPAWN_PASSES {
                if let Some(p) = self.particles.get_mut(index) {
                    p.time = remainder;
                }
                break;
            }
            (time, fresh, at) = (remainder, false, None);
        }
        for _ in 0..passes {
            self.all_particles_dead = false;
            self.beam_spawned(index, time, rng);
            self.spark_spawned(index, rng);
            self.strip_order.spawned(index, self.active_particles);
        }
    }

    fn start_particle(&mut self, index: usize, time: f32, fresh: bool, at: Option<Vector>, context: SpawnContext) -> Option<(f32, f32)> {
        let SpawnContext { owner, rng, others } = context;
        let props = &self.props;
        let strip = props.kind == EmitterKind::Strip;
        let extended = basefx::start_location(props, rng);
        let mut location = extended.unwrap_or(props.start_location_offset);
        if extended.is_none() {
            location += start_offset(props, rng);
        }
        self.other_index += 1;
        let other_particle = |emitter: Option<usize>| {
            let other = others.get(emitter, self)?;
            let count = i32::try_from(other.active_particles).ok().filter(|&n| n > 0)?;
            other.particles.get(usize::try_from(self.other_index % count).ok()?)
        };
        if let Some(other) = other_particle(props.add_location_from_other_emitter) {
            location += other.location - owner.location;
        }
        let normal_rotation = if props.use_rotation_from == RotationSource::Normal { props.rotation_normal.rotation() } else { Rotator::ZERO };
        let rotation = |v: Vector, normal_axis: bool| match props.use_rotation_from {
            RotationSource::None => v,
            RotationSource::Actor => props.rotation_offset.rotate(owner.rotation.rotate(v)),
            RotationSource::Offset => props.rotation_offset.rotate(v),
            RotationSource::Normal => {
                let mut r = normal_rotation;
                if normal_axis && props.effect_axis_positive_z {
                    r[0] -= QUARTER_TURN;
                }
                r.rotate(v)
            }
        };
        location = rotation(location, true);
        if let Some(at) = at {
            location += at;
        } else {
            if props.coordinate_system == CoordinateSystem::Independent {
                location += basefx::independent_origin(props, owner, time);
            }
            location += self.global_offset;
        }

        let color_multiplier = props.color_multiplier_range.rand(rng);
        let mut velocity = props.start_velocity_range.rand(rng);
        let max_lifetime = props.lifetime_range.rand(rng);
        let age = props.initial_time_range.rand(rng) + time;
        let mass = props.start_mass_range.rand(rng);
        let mut start_size = props.start_size_range.rand(rng);
        if props.uniform_size {
            start_size = [start_size.x; 3].into();
        }
        if !strip {
            velocity += props.acceleration * time;
        }
        // The velocity is rotated without the `EffectAxis` pitch change, as retail (unverified).
        velocity = rotation(velocity, false);
        velocity = directed_velocity(props, velocity, location, owner, rng);
        if let Some(other) = other_particle(props.add_velocity_from_other_emitter) {
            let scaled = if strip { other.velocity } else { props.add_velocity_multiplier_range.rand(rng) * other.velocity };
            velocity += scaled;
        }
        let old_location = location;
        if !strip {
            location += velocity * time;
        }
        let (start_spin, spins_per_second) = start_spins(props, rng);
        let subdivision = random_subdivision(props, rng);
        self.spawned = self.spawned.wrapping_add(1);
        let serial = self.spawned;
        let p = self.particles.get_mut(index)?;
        *p = Particle {
            location,
            old_location,
            heading: (location - old_location).safe_normal(),
            velocity,
            start_size,
            spins_per_second: spins_per_second * RETAIL_UNITS_PER_TURN,
            start_spin: start_spin * RETAIL_UNITS_PER_TURN,
            size: start_size,
            color_multiplier,
            color: p.color,
            time: age,
            max_lifetime,
            mass: if mass == 0.0 { mass } else { 1.0 / mass },
            hit_count: 0,
            active: true,
            stopped: false,
            fresh,
            subdivision,
            serial,
        };
        Some((age, max_lifetime))
    }
}

fn start_offset(props: &EmitterProperties, rng: &mut Rng) -> Vector {
    match props.start_location_shape {
        StartLocationShape::Box => props.start_location_range.rand(rng),
        StartLocationShape::Sphere => {
            let direction = vrand(rng);
            direction * props.sphere_radius_range.rand(rng)
        }
        StartLocationShape::Polar => {
            let Vector { x: around, y: from_z, z: radius } = props.start_location_polar_range.rand(rng);
            let (around, from_z) = (around.to_radians(), from_z.to_radians());
            let polar = Vector::new(
                from_z.sin() * around.cos() * radius,
                from_z.sin() * around.sin() * radius,
                from_z.cos() * radius,
            );
            // A polar SuperSprite applies the offset again inside its shape calculation.
            if props.kind == EmitterKind::SuperSprite { props.start_location_offset + polar } else { polar }
        }
    }
}

fn directed_velocity(props: &EmitterProperties, velocity: Vector, location: Vector, owner: &Owner, rng: &mut Rng) -> Vector {
    if props.get_velocity_direction_from == VelocityDirection::None {
        return velocity;
    }
    let towards = if props.coordinate_system == CoordinateSystem::Relative && props.kind != EmitterKind::Strip {
        location
    } else {
        owner.location - location
    };
    let direction = towards.safe_normal();
    match props.get_velocity_direction_from {
        VelocityDirection::StartPositionAndOwner => velocity * -1.0 * direction,
        VelocityDirection::OwnerAndStartPosition => velocity * direction,
        VelocityDirection::AddRadial if props.kind != EmitterKind::Strip => velocity + direction * props.start_velocity_radial_range.rand(rng),
        VelocityDirection::AddRadial | VelocityDirection::None => velocity,
    }
}

fn start_spins(props: &EmitterProperties, rng: &mut Rng) -> (Vector, Vector) {
    let start_spin = props.start_spin_range.rand(rng);
    let mut spins_per_second = props.spins_per_second_range.rand(rng);
    for axis in 0..3 {
        if rng.frand() < props.spin_ccw_or_cw[axis] {
            spins_per_second[axis] *= -1.0;
        }
    }
    (start_spin, spins_per_second)
}

fn random_subdivision(props: &EmitterProperties, rng: &mut Rng) -> i32 {
    if !props.use_random_subdivision {
        -1
    } else if props.subdivision_end == 0 {
        (rng.frand() * props.texture_u_subdivisions as f32 * props.texture_v_subdivisions as f32) as i32
    } else {
        let start = props.subdivision_start;
        (rng.frand() * (props.subdivision_end - start) as f32 + start as f32) as i32
    }
}

pub(super) fn spawn_hits(emitters: &mut [ParticleEmitter], target: usize, hits: &[(CollisionHit, f32, usize)], scale: Option<RangeVector>, owner: &Owner, rng: &mut Rng) {
    let (before, rest) = emitters.split_at_mut(target);
    let Some((other, after)) = rest.split_first_mut() else { return };
    let others = Others { before, after };
    for &(hit, step, count) in hits {
        for _ in 0..count {
            other.spawn_on_surface(hit, step, scale, SpawnContext { owner, rng: &mut *rng, others: &others });
        }
    }
}

pub(super) fn spawn_branches(emitters: &mut [ParticleEmitter], target: usize, branches: &[Branch], owner: &Owner, rng: &mut Rng) {
    let (before, rest) = emitters.split_at_mut(target);
    let Some((other, after)) = rest.split_first_mut() else { return };
    if other.particles.is_empty() {
        return;
    }
    let others = Others { before, after };
    for branch in branches {
        for _ in 0..branch.count {
            let index = other.particle_index;
            other.spawn_particle(index, branch.time, FirstUpdate::Run, Some(branch.at), SpawnContext { owner, rng: &mut *rng, others: &others });
            if let (Some((time, max_lifetime)), Some(p)) = (branch.life, other.particles.get_mut(index)) {
                (p.time, p.max_lifetime) = (time, max_lifetime);
            }
            other.advance_slot(other.particles.len());
        }
    }
}
