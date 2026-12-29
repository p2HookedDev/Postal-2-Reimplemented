use super::{
    ActorForce, BeamPoints, BoundsReuse, Collide, CollisionHit, FirstUpdate, HitSound, Hits, MAX_PARTICLE_SLOTS, Others, Owner,
    Particle, ParticleEmitter, SURFACE_OFFSET, SpawnContext,
};
use super::draw::{particle_color, size_scale};
use super::emitter::union_box;
use crate::math::Vector;
use crate::props::{CollisionSound, CoordinateSystem, EmitterProperties, Range};
use crate::Rng;

impl ParticleEmitter {
    pub fn mark_rendered(&mut self) {
        self.inactive = false;
    }

    pub(super) fn handle_actor_force(&mut self, force: &ActorForce, dt: f32) {
        let radius2 = force.radius * force.radius;
        if radius2 == 0.0 {
            return;
        }
        let speed = force.velocity.size();
        for p in self.live_mut().filter(|p| p.mass != 0.0) {
            let offset = force.location - p.location;
            let distance2 = offset.size_squared();
            if distance2 >= radius2 {
                continue;
            }
            let away = (-offset).safe_normal();
            let side = if force.velocity.dot(away) > 0.0 { 1.0 } else { -1.0 };
            let direction = away * side;
            let excess = speed - p.velocity.dot(direction);
            let push = excess * dt * force.scale;
            if excess > 0.0 && push > 0.0 {
                p.velocity += direction * (push * distance2 / radius2);
                p.stopped = false;
            }
        }
    }

    pub(super) fn new(mut props: EmitterProperties, rng: &mut Rng) -> Self {
        props.real_projection_normal = props.projection_normal.safe_normal();
        let slots = usize::try_from(props.max_particles).unwrap_or(0).min(MAX_PARTICLE_SLOTS);
        let beam_points = BeamPoints::new(&props, slots);
        let sparks = super::spark::Sparks::new(&props, slots);
        let strip_order = super::basefx::StripOrder::new(&props, slots);
        let mut emitter = Self {
            props,
            particles: vec![Particle::default(); slots],
            particle_index: 0,
            active_particles: 0,
            live_count: Some(0),
            sprite_bounds: None,
            bounds_reuse: BoundsReuse::Invalidated,
            pps_fraction: 0.0,
            all_particles_dead: false,
            inactive: false,
            inactive_time: 0.0,
            spawned: 0,
            collision_sound_index: 0,
            warmed_up: false,
            other_index: 0,
            initial_delay: 0.0,
            global_offset: Vector::ZERO,
            time_till_reset: 0.0,
            beam_points,
            sparks,
            strip_order,
            bounding_box: None,
            auto_disabled: false,
        };
        emitter.reset(rng);
        emitter
    }

    pub fn props(&self) -> &EmitterProperties {
        &self.props
    }

    pub fn set_disabled(&mut self, disabled: bool) {
        self.props.disabled = disabled;
        self.auto_disabled &= disabled;
    }

    pub fn auto_disabled(&self) -> bool {
        self.auto_disabled
    }

    pub fn inactive(&self) -> bool {
        self.inactive
    }

    pub fn inactive_time(&self) -> f32 {
        self.inactive_time
    }

    pub fn initial_delay(&self) -> f32 {
        self.initial_delay
    }

    pub fn time_till_reset(&self) -> f32 {
        self.time_till_reset
    }

    pub fn warmed_up(&self) -> bool {
        self.warmed_up
    }

    pub fn global_offset(&self) -> Vector {
        self.global_offset
    }

    pub fn bounds_reuse(&self) -> BoundsReuse {
        if self.bounds_reuse == BoundsReuse::Reused && self.sprite_bounds.is_none() {
            BoundsReuse::Invalidated
        } else {
            self.bounds_reuse
        }
    }

    pub fn reused_sprite_bounds(&self) -> bool {
        self.bounds_reuse() == BoundsReuse::Reused
    }

    fn stationary_sprites(&self, dt: f32) -> BoundsReuse {
        if self.sprite_bounds.is_none() {
            return BoundsReuse::Invalidated;
        }
        if self.props.use_size_scale && (self.props.use_regular_size_scale || !self.props.size_scale.is_empty()) {
            return BoundsReuse::Scaling;
        }
        for (_, p) in self.live() {
            if !(p.time <= p.max_lifetime && (p.fresh || p.time + dt <= p.max_lifetime)) {
                return BoundsReuse::Expiring;
            }
            if p.size != p.start_size {
                return BoundsReuse::Scaling;
            }
            if !p.stopped && !p.fresh && (self.props.use_collision_planes || p.velocity != Vector::ZERO || self.props.acceleration != Vector::ZERO) {
                return BoundsReuse::Moving;
            }
        }
        BoundsReuse::Reused
    }

    pub(super) fn live(&self) -> impl Iterator<Item = (usize, &Particle)> {
        self.particles[..self.active_particles].iter().enumerate().filter(|(_, p)| p.active)
    }

    pub(super) fn live_mut(&mut self) -> impl Iterator<Item = &mut Particle> {
        self.particles[..self.active_particles].iter_mut().filter(|p| p.active)
    }

    pub fn live_particles(&self) -> usize {
        self.live_count.unwrap_or_else(|| self.live().count())
    }

    pub fn active_particles(&self) -> usize {
        self.active_particles
    }

    pub fn particle_index(&self) -> usize {
        self.particle_index
    }

    pub fn inactive_for(&self) -> f32 {
        if self.inactive { self.inactive_time } else { 0.0 }
    }

    pub fn all_particles_dead(&self) -> bool {
        self.all_particles_dead
    }

    pub(super) fn reset(&mut self, rng: &mut Rng) {
        self.active_particles = 0;
        self.live_count = Some(0);
        self.sprite_bounds = None;
        self.particle_index = 0;
        self.other_index = 0;
        self.all_particles_dead = false;
        self.warmed_up = false;
        self.initial_delay = self.props.initial_delay_range.rand(rng);
        self.time_till_reset = self.props.auto_reset_time_range.rand(rng);
    }

    pub(super) fn update(&mut self, dt: f32, owner: &Owner, rng: &mut Rng, others: &Others, collide: &mut Collide, hits: &mut Hits) {
        let max = self.particles.len();
        // The automatic initial rate would otherwise keep a killed emitter alive forever.
        let pps = if self.props.kill_pending {
            0.0
        } else if self.active_particles < max {
            if self.props.automatic_initial_spawning {
                max as f32 / self.props.lifetime_range.center()
            } else {
                self.props.initial_particles_per_second
            }
        } else {
            self.props.particles_per_second
        };
        if pps > 0.0 {
            self.pps_fraction = self.spawn_particles(self.pps_fraction, pps, dt, owner, rng, others);
        }
        let relative = self.props.coordinate_system == CoordinateSystem::Relative;
        let mut dead = 0;
        let to_world = self.to_world(*owner);
        let sprite = !relative && matches!(self.props.kind, crate::props::EmitterKind::Sprite | crate::props::EmitterKind::SuperSprite);
        self.bounds_reuse = if sprite { self.stationary_sprites(dt) } else { BoundsReuse::Unsupported };
        let reuse = self.bounds_reuse == BoundsReuse::Reused;
        let (mut live, mut visual, mut bounds) = (0, None, None);
        for index in 0..self.active_particles {
            let p = &mut self.particles[index];
            if !p.active {
                dead += 1;
                continue;
            }
            let moving = !p.fresh && (!p.stopped || relative);
            if p.fresh {
                p.fresh = false;
            } else {
                p.time += dt;
            }
            if p.time <= p.max_lifetime {
                if moving {
                    p.velocity += self.props.acceleration * dt;
                    p.old_location = p.location;
                    p.location += p.velocity * dt;
                    if !reuse {
                        let heading = (p.location - p.old_location).safe_normal();
                        if heading != Vector::ZERO {
                            p.heading = heading;
                        }
                    }
                }
            } else if self.props.respawn_dead_particles {
                let overshoot = self.props.initial_time_range.rand(rng) + (p.time - p.max_lifetime);
                let time = if p.max_lifetime == 0.0 { 0.0 } else { overshoot % p.max_lifetime };
                self.spawn_particle(index, time, FirstUpdate::Run, None, SpawnContext { owner, rng: &mut *rng, others });
            } else {
                p.active = false;
                dead += 1;
                continue;
            }
            let p = &self.particles[index];
            let traced = moving && !relative;
            let hit = if traced && self.props.use_collision && p.location != p.old_location {
                collide(p.old_location, p.location)
            } else {
                None
            };
            let hit = match hit {
                None if traced && self.props.use_collision_planes => plane_hit(&self.props.collision_planes, p.location, p.old_location),
                hit => hit,
            };
            if let Some(hit) = hit
                && !self.survives_hit(index, hit, dt, hits, SpawnContext { owner, rng: &mut *rng, others })
            {
                dead += 1;
                continue;
            }
            let p = &mut self.particles[index];
            if !reuse {
                p.size = p.start_size * size_scale(&self.props, p.time, p.max_lifetime);
            }
            p.color = particle_color(&self.props, p);
            for axis in 0..3 {
                let limit = self.props.max_abs_velocity[axis];
                if limit != 0.0 {
                    let v = p.velocity[axis];
                    p.velocity[axis] = if v < -limit { -limit } else if v >= limit { limit } else { v };
                }
            }
            let loss = self.props.velocity_loss_range.rand(rng);
            p.velocity = p.velocity - ((p.velocity * loss) * dt);
            let min_speed = self.props.min_squared_velocity;
            if hit.is_some() && min_speed != 0.0 && p.velocity.dot(p.velocity) < min_speed {
                p.stopped = true;
            }
            if !reuse && p.active {
                live += 1;
                let at = to_world(p.location);
                if sprite {
                    super::basefx::grow(&mut visual, at, 2.0 * p.size[0].abs().max(p.size[1].abs()).max(p.size[2].abs()));
                }
                bounds = union_box(bounds, Some((at, at)));
            }
        }
        if !reuse {
            self.bounding_box = bounds;
            self.live_count = Some(live);
            self.sprite_bounds = visual;
        }
        self.trace_beams(collide, rng);
        self.all_particles_dead =
            (dead >= max || (self.active_particles == dead && pps == 0.0)) && !self.props.respawn_dead_particles;
    }

    fn survives_hit(&mut self, index: usize, hit: CollisionHit, dt: f32, hits: &mut Hits, context: SpawnContext) -> bool {
        self.play_hit_sound(index, hit.location, hits, &mut *context.rng);
        let on_surface = hit.location + hit.normal * SURFACE_OFFSET;
        if self.props.spawn_from_other_emitter.is_some() && dt != 0.0 {
            let count = usize::try_from(self.props.spawn_amount).unwrap_or(0);
            hits.spawns.push((CollisionHit { location: on_surface, normal: hit.normal }, dt, count));
        }
        let last = self.props.use_max_collisions
            && self.particles[index].hit_count + 1 >= self.props.max_collisions.rand(&mut *context.rng).floor() as i32;
        if last && self.props.respawn_dead_particles {
            self.spawn_particle(index, 0.5 * dt, FirstUpdate::Run, None, context);
        } else if last {
            self.particles[index].active = false;
            return false;
        } else {
            let p = &mut self.particles[index];
            p.velocity -= self.props.acceleration * (dt * 0.5);
            p.velocity = p.velocity.mirror_by_normal(hit.normal);
            p.velocity *= self.props.damping_factor_range.rand(&mut *context.rng);
            if self.props.damp_rotation {
                p.spins_per_second *= self.props.rotation_damping_factor_range.rand(&mut *context.rng);
            }
            p.hit_count += 1;
            p.location = on_surface;
            p.old_location = p.location;
        }
        true
    }

    fn play_hit_sound(&mut self, index: usize, location: Vector, hits: &mut Hits, rng: &mut Rng) {
        let base = match self.props.collision_sound {
            CollisionSound::None => return,
            CollisionSound::LinearGlobal => {
                let next = self.collision_sound_index;
                self.collision_sound_index = next.wrapping_add(1);
                next
            }
            CollisionSound::LinearLocal => self.particles[index].hit_count,
            // Retail draws no index here, so Random always plays the first sound of the index range.
            CollisionSound::Random => 0,
        };
        let Some(slot) = sound_slot(base, self.props.collision_sound_index, self.props.sounds.len()) else { return };
        let sound = &self.props.sounds[slot];
        let gate = hits.sound_rng.frand();
        if gate > sound.probability.rand(rng) * self.props.collision_sound_probability.rand(rng) {
            return;
        }
        let pitch = sound.pitch.rand(rng);
        let radius = sound.radius.rand(rng);
        let volume = sound.volume.rand(rng);
        hits.sounds.push(HitSound { emitter: hits.emitter, sound: slot, location, volume, radius, pitch });
    }
}

fn plane_hit(planes: &[[f32; 4]], location: Vector, old_location: Vector) -> Option<CollisionHit> {
    let side = |distance: f32| if distance > 0.0 { 1 } else if distance < 0.0 { -1 } else { 0 };
    planes.iter().find_map(|&[x, y, z, w]| {
        let normal = Vector::new(x, y, z);
        if side(location.dot(normal) - w) == side(old_location.dot(normal) - w) {
            return None;
        }
        let delta = old_location - location;
        let along = (w - location.dot(normal)) / delta.dot(normal);
        Some(CollisionHit { location: location + delta * along, normal })
    })
}

fn sound_slot(base: i32, index: Range, count: usize) -> Option<usize> {
    let count = i32::try_from(count).ok().filter(|&count| count > 0)?;
    let size = index.max - index.min;
    let divisor = if size == 0.0 { count } else { (size + 1.0) as i32 };
    let slot = (base.checked_rem(divisor)? as f32 + index.min) as i32;
    // Retail clamps to one past the last sound and reads beyond the array.
    usize::try_from(slot.clamp(0, count - 1)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::ParticleSound;
    use p2_math::SRand;

    fn emitter(mode: CollisionSound, index: Range, sounds: usize, chance: f32) -> ParticleEmitter {
        let one = Range::new(1.0, 1.0);
        let sound = ParticleSound { sound: None, radius: one, pitch: one, volume: one, probability: Range::new(chance, chance) };
        let props = EmitterProperties { max_particles: 1, collision_sound: mode, collision_sound_index: index, collision_sound_probability: one, sounds: vec![sound; sounds], ..EmitterProperties::default() };
        ParticleEmitter::new(props, &mut Rng::new(1))
    }

    fn hits() -> Hits {
        Hits { emitter: 0, spawns: Vec::new(), sounds: Vec::new(), sound_rng: SRand::new(1) }
    }

    fn played(emitter: &mut ParticleEmitter, count: usize) -> Vec<usize> {
        let (mut hits, mut rng) = (hits(), Rng::new(1));
        for _ in 0..count {
            emitter.play_hit_sound(0, Vector::ZERO, &mut hits, &mut rng);
        }
        hits.sounds.iter().map(|sound| sound.sound).collect()
    }

    #[test]
    fn linear_global_steps_through_the_sounds() {
        assert_eq!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 3, 1.0), 4), [0, 1, 2, 0]);
    }

    #[test]
    fn linear_global_wraps_inside_the_index_range() {
        assert_eq!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(1.0, 2.0), 4, 1.0), 3), [1, 2, 1]);
    }

    #[test]
    fn linear_local_follows_the_hit_count() {
        let mut e = emitter(CollisionSound::LinearLocal, Range::new(0.0, 0.0), 3, 1.0);
        e.particles[0].hit_count = 2;
        assert_eq!(played(&mut e, 1), [2]);
    }

    #[test]
    fn random_plays_the_first_sound_of_the_range() {
        assert_eq!(played(&mut emitter(CollisionSound::Random, Range::new(1.0, 1.0), 3, 1.0), 3), [1, 1, 1]);
    }

    #[test]
    fn an_index_past_the_end_plays_the_last_sound() {
        assert_eq!(played(&mut emitter(CollisionSound::Random, Range::new(5.0, 5.0), 3, 1.0), 1), [2]);
    }

    #[test]
    fn no_mode_or_no_sounds_plays_nothing() {
        assert!(played(&mut emitter(CollisionSound::None, Range::new(0.0, 0.0), 3, 1.0), 2).is_empty());
        assert!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 0, 1.0), 2).is_empty());
    }

    #[test]
    fn the_probability_gate_uses_both_chances() {
        assert!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 1, 0.0), 20).is_empty());
        assert_eq!(played(&mut emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 1, 1.0), 20).len(), 20);
    }

    #[test]
    fn a_played_sound_draws_pitch_radius_then_volume_after_both_chances() {
        let mut e = emitter(CollisionSound::LinearGlobal, Range::new(0.0, 0.0), 1, 1.0);
        let sound = &mut e.props.sounds[0];
        (sound.pitch, sound.radius, sound.volume) = (Range::new(0.0, 1.0), Range::new(0.0, 2.0), Range::new(0.0, 4.0));
        let (mut hits, mut rng) = (hits(), Rng::new(7));
        e.play_hit_sound(0, Vector::ZERO, &mut hits, &mut rng);
        let mut expected = Rng::new(7);
        let draws: Vec<f32> = (0..5).map(|_| expected.frand()).collect();
        let played = hits.sounds[0];
        assert_eq!((played.pitch, played.radius, played.volume), (1.0 - draws[2], 2.0 - 2.0 * draws[3], 4.0 - 4.0 * draws[4]));
    }

    #[test]
    fn a_lifetime_centred_on_zero_fills_the_pool_and_leaves_a_clean_fraction() {
        let props = EmitterProperties { max_particles: 4, automatic_initial_spawning: true, lifetime_range: Range::new(-1.0, 1.0), ..EmitterProperties::default() };
        let mut e = ParticleEmitter::new(props, &mut Rng::new(1));
        let (owner, mut rng, others) = (Owner::default(), Rng::new(1), Others { before: &[], after: &[] });
        let rate = 4.0 / e.props.lifetime_range.center();
        assert_eq!(e.spawn_particles(0.0, rate, 0.0, &owner, &mut rng, &others), 0.0);
        assert_eq!(e.active_particles, 0);
        assert_eq!(e.spawn_particles(0.0, rate, 0.1, &owner, &mut rng, &others), 0.0);
        assert_eq!(e.active_particles, 4);
        assert_eq!(e.spawn_particles(0.25, 10.0, 0.25, &owner, &mut rng, &others), 0.75);
    }
}
