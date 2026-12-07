use super::{
    ActorCylinder, ActorForce, Collide, Emitter, Endings, FirstUpdate, MeshParticle, Others, Owner, ParticleEmitter, SpawnContext,
    SpriteParticle, View, Hits, HitSound,
};
use super::spawn::{spawn_branches, spawn_hits};
use crate::math::{Rotator, Vector};
use crate::props::{EmitterProperties, EmitterSettings};
use crate::Rng;
use p2_math::SRand;

impl Emitter {
    pub fn new(settings: EmitterSettings, emitters: Vec<EmitterProperties>, seed: u32) -> Self {
        let mut rng = Rng::new(seed);
        let emitters = emitters.into_iter().map(|props| ParticleEmitter::new(props, &mut rng)).collect();
        let global_offset = settings.global_offset_range.rand(&mut rng);
        let time_till_reset = settings.time_till_reset_range.rand(&mut rng);
        Self { settings, endings: Endings::Decide, emitters, rng, global_offset, time_till_reset, destroyed: false, owner: Owner::default(), forces: std::sync::Arc::default(), hits: Hits { emitter: 0, spawns: Vec::new(), sounds: Vec::new(), sound_rng: SRand::new(seed) }, cylinder: ActorCylinder::default() }
    }

    pub fn actor_cylinder(&self) -> ActorCylinder {
        self.cylinder
    }

    pub fn emitters(&self) -> &[ParticleEmitter] {
        &self.emitters
    }

    pub fn emitters_mut(&mut self) -> &mut [ParticleEmitter] {
        &mut self.emitters
    }

    /// The last step's decision to destroy the emitter actor, which the game refuses for a static or undeletable one.
    pub fn destroyed(&self) -> bool {
        self.destroyed
    }

    pub fn owner(&self) -> &Owner {
        &self.owner
    }

    pub fn set_actor_forces(&mut self, forces: std::sync::Arc<[ActorForce]>) {
        self.forces = forces;
    }

    pub fn kill(&mut self) {
        for e in &mut self.emitters {
            e.props.respawn_dead_particles = false;
            e.props.initial_particles_per_second = 0.0;
            e.props.particles_per_second = 0.0;
            e.props.auto_reset = false;
            e.props.auto_destroy = false;
            e.props.kill_pending = true;
        }
        self.settings.auto_destroy = true;
        self.settings.auto_reset = false;
    }

    pub fn settings(&self) -> &EmitterSettings {
        &self.settings
    }

    pub fn set_endings(&mut self, endings: Endings) {
        self.endings = endings;
    }

    pub fn set_auto_destroy(&mut self, on: bool) {
        self.settings.auto_destroy = on;
    }

    pub fn tick(&mut self, dt: f32, location: Vector, rotation: Rotator) {
        self.tick_owner(dt, Owner { location, rotation, velocity: Vector::ZERO });
    }

    pub fn tick_owner(&mut self, dt: f32, owner: Owner) {
        self.tick_colliding(dt, owner, &mut |_, _| None);
    }

    /// The sounds the last tick's collisions played.
    pub fn hit_sounds(&self) -> &[HitSound] {
        &self.hits.sounds
    }

    pub fn tick_colliding(&mut self, dt: f32, owner: Owner, collide: &mut Collide) {
        self.owner = owner;
        self.hits.sounds.clear();
        self.destroyed = false;
        let mut all_dead = true;
        let mut any_enabled = false;
        let mut any_forces = false;
        let mut bounds = None;
        let cylinder = self.cylinder;
        let count = self.emitters.len();
        for index in 0..count {
            let (before, rest) = self.emitters.split_at_mut(index);
            let Some((e, after)) = rest.split_first_mut() else { break };
            if e.props.disabled {
                continue;
            }
            any_enabled = true;
            let others = Others { before, after };
            if e.initial_delay != 0.0 {
                e.initial_delay -= dt;
                if e.initial_delay > 0.0 {
                    continue;
                }
                e.initial_delay = 0.0;
            }
            e.global_offset = self.global_offset;
            let (ticks_per_second, warmup) = (e.props.warmup_ticks_per_second, e.props.relative_warmup_time);
            self.hits.spawns.clear();
            self.hits.emitter = index;
            if !e.warmed_up && ticks_per_second != 0.0 && warmup != 0.0 {
                let ticks = (e.props.lifetime_range.center() * warmup * ticks_per_second) as i32;
                let step = 1.0 / ticks_per_second;
                for _ in 0..ticks {
                    e.update(step, &owner, &mut self.rng, &others, collide, &mut self.hits);
                }
                e.warmed_up = true;
            }
            if !e.all_particles_dead {
                e.inactive_time = if e.inactive { e.inactive_time + dt } else { 0.0 };
                let limit = e.props.seconds_before_inactive;
                if limit == 0.0 || e.inactive_time <= limit {
                    e.update(dt, &owner, &mut self.rng, &others, collide, &mut self.hits);
                }
                e.inactive = true;
                all_dead = false;
                if e.props.use_actor_forces {
                    any_forces = true;
                    for force in self.forces.iter().filter(|force| cylinder.touches(owner.location, force)) {
                        e.handle_actor_force(force, dt);
                    }
                }
                let branches = std::mem::take(&mut e.beam_points.branches);
                let branch_target = e.props.beam.branch_emitter.map(|target| target.min(count - 1));
                if !self.hits.spawns.is_empty() {
                    let scale = e.props.use_spawned_velocity_scale.then_some(e.props.spawned_velocity_scale_range);
                    let target = e.props.spawn_from_other_emitter.unwrap_or(0).min(count - 1);
                    spawn_hits(&mut self.emitters, target, &self.hits.spawns, scale, &owner, &mut self.rng);
                }
                if let Some(target) = branch_target
                    && !branches.is_empty()
                {
                    spawn_branches(&mut self.emitters, target, &branches, &owner, &mut self.rng);
                }
            } else if e.props.auto_reset && !self.settings.auto_reset {
                if e.time_till_reset - dt <= 0.0 {
                    e.time_till_reset = e.props.auto_reset_time_range.rand(&mut self.rng);
                    e.reset(&mut self.rng);
                } else {
                    e.time_till_reset -= dt;
                }
            } else if e.props.auto_destroy && !self.settings.auto_destroy && self.endings == Endings::Decide {
                e.props.disabled = true;
            }
            bounds = union_box(bounds, self.emitters[index].bounding_box);
        }
        self.cylinder.update(any_forces, bounds, owner.location);
        if !all_dead {
            return;
        }
        if any_enabled && self.settings.auto_destroy {
            self.destroyed = self.endings == Endings::Decide;
            return;
        }
        if self.settings.auto_reset && !self.settings.auto_destroy {
            if self.time_till_reset - dt <= 0.0 {
                self.global_offset = self.settings.global_offset_range.rand(&mut self.rng);
                self.time_till_reset = self.settings.time_till_reset_range.rand(&mut self.rng);
                for e in &mut self.emitters {
                    e.reset(&mut self.rng);
                }
            } else {
                self.time_till_reset -= dt;
            }
        }
    }

    pub fn reinitialize(&mut self, index: usize, props: EmitterProperties) {
        if let Some(slot) = self.emitters.get_mut(index) {
            *slot = ParticleEmitter::new(props, &mut self.rng);
        }
    }

    pub fn spawn_one(&mut self, index: usize, offset: Vector) {
        let owner = self.owner;
        let count = self.emitters.len();
        let (before, rest) = self.emitters.split_at_mut(index.min(count));
        let Some((e, after)) = rest.split_first_mut() else { return };
        let max = e.particles.len();
        if max == 0 {
            return;
        }
        e.props.start_location_offset = offset;
        e.spawn_particle(e.particle_index, 0.0, FirstUpdate::Skip, None, SpawnContext { owner: &owner, rng: &mut self.rng, others: &Others { before, after } });
        e.advance_slot();
        e.all_particles_dead = false;
    }

    pub fn keep_alive(&mut self, index: usize) {
        if let Some(e) = self.emitters.get_mut(index) {
            e.all_particles_dead = false;
        }
    }

    pub fn cap_time(&mut self, index: usize, time: f32) {
        let Some(e) = self.emitters.get_mut(index) else { return };
        for p in e.live_mut().filter(|p| p.time > time) {
            p.time = time;
        }
    }

    pub fn sprites(&self, index: usize, view: View) -> impl Iterator<Item = SpriteParticle> + '_ {
        self.emitters.get(index).into_iter().flat_map(move |e| e.sprites(self.owner, view))
    }

    pub fn meshes(&self, index: usize) -> impl Iterator<Item = MeshParticle> + '_ {
        self.emitters.get(index).into_iter().flat_map(move |e| e.meshes(self.owner))
    }
}

const CYLINDER_GROWTH: f64 = 1.2;

impl ActorCylinder {
    /// Retail applies only the forces of actors in the emitter actor's touching list.
    fn touches(&self, location: Vector, force: &ActorForce) -> bool {
        let Some([radius, height]) = force.cylinder.filter(|_| self.collide) else { return false };
        let (dx, dy, dz) = (force.location.x - location.x, force.location.y - location.y, force.location.z - location.z);
        let reach = self.radius + radius;
        dx * dx + dy * dy < reach * reach && dz.abs() < self.height + height
    }

    pub(super) fn update(&mut self, any_forces: bool, bounds: Option<(Vector, Vector)>, location: Vector) {
        if !any_forces {
            self.collide = false;
            return;
        }
        self.collide = true;
        // Retail measures both the radius and the height from the X extent alone.
        let (min, max) = bounds.unwrap_or_default();
        let (low, high) = ((min.x - location.x).abs(), (max.x - location.x).abs());
        let reach = if low < high { high } else { low };
        let radius = f64::from(reach * reach + reach * reach).sqrt() as f32;
        if self.radius < radius {
            self.radius = (f64::from(radius) * CYLINDER_GROWTH) as f32;
        }
        if reach > self.height {
            self.height = (f64::from(reach) * CYLINDER_GROWTH) as f32;
        }
    }
}

pub(super) fn union_box(a: Option<(Vector, Vector)>, b: Option<(Vector, Vector)>) -> Option<(Vector, Vector)> {
    match (a, b) {
        (Some((a_min, a_max)), Some((b_min, b_max))) => Some((
            Vector::new(a_min.x.min(b_min.x), a_min.y.min(b_min.y), a_min.z.min(b_min.z)),
            Vector::new(a_max.x.max(b_max.x), a_max.y.max(b_max.y), a_max.z.max(b_max.z)),
        )),
        (a, b) => a.or(b),
    }
}
