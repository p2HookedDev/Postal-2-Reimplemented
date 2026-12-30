use super::{
    ActorCylinder, ActorForce, Collide, Emitter, Endings, FirstUpdate, MeshParticle, Others, Owner, ParticleEmitter, SpawnContext,
    SpriteParticle, View, Hits, HitSound,
};
use super::spawn::{spawn_branches, spawn_hits};
use crate::math::{Rotator, Vector};
use crate::props::{EmitterKind, EmitterProperties, EmitterSettings, Range};
use crate::Rng;
use p2_math::SRand;

impl Emitter {
    pub fn new(settings: EmitterSettings, emitters: Vec<EmitterProperties>, seed: u32) -> Self {
        let mut rng = Rng::new(seed);
        let emitters = emitters.into_iter().map(|props| ParticleEmitter::new(props, &mut rng)).collect();
        let global_offset = settings.global_offset_range.rand(&mut rng);
        let time_till_reset = settings.time_till_reset_range.rand(&mut rng);
        Self { settings, endings: Endings::Decide, emitters, rng, global_offset, time_till_reset, destroyed: false, owner: Owner::default(), forces: std::sync::Arc::default(), hits: Hits { emitter: 0, spawns: Vec::new(), sounds: Vec::new(), sound_rng: SRand::new(seed) }, cylinder: ActorCylinder::default(), bounding_box: None }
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

    pub fn set_settings(&mut self, settings: EmitterSettings) {
        self.settings = settings;
    }

    pub fn set_endings(&mut self, endings: Endings) {
        self.endings = endings;
    }

    pub fn global_offset(&self) -> Vector {
        self.global_offset
    }

    pub fn time_till_reset(&self) -> f32 {
        self.time_till_reset
    }

    pub fn bounding_box(&self) -> Option<(Vector, Vector)> {
        self.bounding_box
    }

    pub fn tick(&mut self, dt: f32, location: Vector, rotation: Rotator) {
        self.tick_owner(dt, Owner { location, rotation, velocity: Vector::ZERO });
    }

    pub fn tick_owner(&mut self, dt: f32, owner: Owner) {
        self.tick_colliding(dt, owner, &mut |_, _| None);
    }

    pub fn hit_sounds(&self) -> &[HitSound] {
        &self.hits.sounds
    }

    /// Returns whether geometry may have changed during this step.
    pub fn tick_colliding(&mut self, dt: f32, owner: Owner, collide: &mut Collide) -> bool {
        let mut changed = self.owner != owner;
        self.owner = owner;
        self.hits.sounds.clear();
        self.destroyed = false;
        let mut all_dead = true;
        let mut any_enabled = false;
        let mut any_forces = false;
        let mut bounds = None;
        let count = self.emitters.len();
        for index in 0..count {
            let e = &mut self.emitters[index];
            if e.props.disabled {
                continue;
            }
            any_enabled = true;
            if e.initial_delay != 0.0 {
                e.initial_delay -= dt;
                if e.initial_delay > 0.0 {
                    continue;
                }
                e.initial_delay = 0.0;
            }
            e.global_offset = self.global_offset;
            let (ticks_per_second, warmup) = (e.props.warmup_ticks_per_second, e.props.relative_warmup_time);
            self.hits.emitter = index;
            if !e.warmed_up && ticks_per_second != 0.0 && warmup != 0.0 {
                changed = true;
                let ticks = (e.props.lifetime_range.center() * warmup * ticks_per_second) as i32;
                let step = 1.0 / ticks_per_second;
                for _ in 0..ticks {
                    self.update_child(index, step, collide);
                    self.deliver_events(index);
                }
                self.emitters[index].warmed_up = true;
            }
            let e = &mut self.emitters[index];
            if !e.all_particles_dead {
                e.inactive_time = if e.inactive { e.inactive_time + dt } else { 0.0 };
                let limit = e.props.seconds_before_inactive;
                // A killed emitter must finish draining even if it never returns to view.
                if e.props.kill_pending || limit == 0.0 || e.inactive_time <= limit {
                    changed = true;
                    self.update_child(index, dt, collide);
                }
                let e = &mut self.emitters[index];
                e.inactive = true;
                all_dead = false;
                if e.props.use_actor_forces {
                    changed = true;
                    any_forces = true;
                    for force in self.forces.iter() {
                        e.handle_actor_force(force, dt);
                    }
                }
                changed |= self.deliver_events(index);
            } else if e.props.auto_reset && !self.settings.auto_reset {
                if e.time_till_reset - dt <= 0.0 {
                    changed = true;
                    e.time_till_reset = e.props.auto_reset_time_range.rand(&mut self.rng);
                    e.reset(&mut self.rng);
                } else {
                    e.time_till_reset -= dt;
                }
            } else if e.props.auto_destroy && !self.settings.auto_destroy && self.endings == Endings::Decide {
                changed = true;
                e.props.disabled = true;
                e.auto_disabled = true;
            }
            bounds = union_box(bounds, self.emitters[index].bounding_box);
        }
        self.bounding_box = bounds;
        self.cylinder.update(any_forces, bounds, owner.location);
        if !all_dead {
            return changed;
        }
        if any_enabled && self.settings.auto_destroy {
            self.destroyed = self.endings == Endings::Decide;
            return changed;
        }
        if self.settings.auto_reset && !self.settings.auto_destroy {
            if self.time_till_reset - dt <= 0.0 {
                changed = true;
                self.global_offset = self.settings.global_offset_range.rand(&mut self.rng);
                self.time_till_reset = self.settings.time_till_reset_range.rand(&mut self.rng);
                for e in &mut self.emitters {
                    e.reset(&mut self.rng);
                }
            } else {
                self.time_till_reset -= dt;
            }
        }
        changed
    }

    fn update_child(&mut self, index: usize, dt: f32, collide: &mut Collide) {
        let (before, rest) = self.emitters.split_at_mut(index);
        let Some((e, after)) = rest.split_first_mut() else { return };
        e.update(dt, &self.owner, &mut self.rng, &Others { before, after }, collide, &mut self.hits);
    }

    fn deliver_events(&mut self, index: usize) -> bool {
        let last = self.emitters.len() - 1;
        let e = &mut self.emitters[index];
        if self.hits.spawns.is_empty() && e.beam_points.branches.is_empty() {
            return false;
        }
        let branch_target = e.props.beam.branch_emitter.map(|target| target.min(last));
        let mut branches = std::mem::take(&mut e.beam_points.branches);
        let mut delivered = false;
        if !self.hits.spawns.is_empty() {
            delivered = true;
            let scale = e.props.use_spawned_velocity_scale.then_some(e.props.spawned_velocity_scale_range);
            let target = e.props.spawn_from_other_emitter.unwrap_or(0).min(last);
            spawn_hits(&mut self.emitters, target, &self.hits.spawns, scale, &self.owner, &mut self.rng);
            self.hits.spawns.clear();
        }
        if let Some(target) = branch_target
            && !branches.is_empty()
            && !self.branches_lead_back(index)
        {
            delivered = true;
            spawn_branches(&mut self.emitters, target, &branches, &self.owner, &mut self.rng);
        }
        if self.emitters[index].beam_points.branches.is_empty() {
            branches.clear();
            self.emitters[index].beam_points.branches = branches;
        }
        delivered
    }

    // A branch cycle can multiply queued spawns without bound, even across deferred traces.
    fn branches_lead_back(&self, index: usize) -> bool {
        let last = self.emitters.len() - 1;
        let mut at = index;
        for _ in 0..=last {
            let props = &self.emitters[at].props;
            let beam = &props.beam;
            let amount = beam.branch_spawn_amount;
            let chance = beam.branch_probability;
            if props.kind != EmitterKind::Beam || !beam.use_branching || amount.min.max(amount.max) < 1.0 || chance.min.max(chance.max) < 0.0 {
                return false;
            }
            let Some(target) = beam.branch_emitter else { return false };
            at = target.min(last);
            if at == index {
                return true;
            }
        }
        false
    }

    pub fn reinitialize(&mut self, index: usize, props: EmitterProperties) {
        if let Some(slot) = self.emitters.get_mut(index) {
            // Only a Disabled assignment can answer a pending shutdown, so a reset keeps the flag.
            let props = EmitterProperties { disabled: slot.props.disabled, ..props };
            *slot = ParticleEmitter { spawned: slot.spawned, auto_disabled: slot.auto_disabled, ..ParticleEmitter::new(props, &mut self.rng) };
        }
    }

    /// Use the previous index to keep a child alive across moves, or `None` to initialize a new child.
    pub fn reconcile_emitters(&mut self, layout: Vec<(Option<usize>, EmitterProperties)>) {
        let mut previous: Vec<_> = std::mem::take(&mut self.emitters).into_iter().map(Some).collect();
        self.emitters = layout
            .into_iter()
            .map(|(index, props)| match index.and_then(|index| previous.get_mut(index)?.take()) {
                Some(mut e) => {
                    e.set_properties(props);
                    e
                }
                None => ParticleEmitter::new(props, &mut self.rng),
            })
            .collect();
        self.hits.spawns.clear();
        self.hits.sounds.clear();
        self.destroyed = false;
        self.bounding_box = (self.emitters.iter())
            .filter(|e| !e.props.disabled && e.initial_delay <= 0.0)
            .fold(None, |bounds, e| union_box(bounds, e.bounding_box));
        self.cylinder.collide &= self.emitters.iter().any(|e| !e.props.disabled && e.props.use_actor_forces);
    }

    pub fn advance_slot(&mut self, index: usize, limit: i32) {
        if limit > 0 && let Some(child) = self.emitters.get_mut(index) && !child.particles.is_empty() {
            child.advance_slot((limit as usize).min(child.particles.len()));
        }
    }

    pub fn spawn_one(&mut self, index: usize, offset: Vector, first_update: FirstUpdate) {
        let Some(child) = self.emitters.get(index) else { return };
        let limit = child.particles.len();
        if child.accepts_spawn() {
            self.spawn_at_cursor(index, offset, first_update, child.props.lifetime_range, limit);
        } else if limit > 0 {
            self.emitters[index].advance_slot(limit);
        }
    }

    pub fn spawn_from_script(&mut self, index: usize, offset: Vector, lifetime: Range, forced_limit: Option<i32>) {
        let (first, limit) = match forced_limit {
            Some(n) => (FirstUpdate::Skip, usize::try_from(n).unwrap_or(0)),
            None => (FirstUpdate::Run, usize::MAX),
        };
        self.spawn_at_cursor(index, offset, first, lifetime, limit);
    }

    fn spawn_at_cursor(&mut self, index: usize, offset: Vector, first_update: FirstUpdate, lifetime: Range, limit: usize) {
        let count = self.emitters.len();
        let (before, rest) = self.emitters.split_at_mut(index.min(count));
        let Some((e, after)) = rest.split_first_mut() else { return };
        let limit = limit.min(e.particles.len());
        if limit == 0 {
            return;
        }
        let current = std::mem::replace(&mut e.props.start_location_offset, offset);
        let range = std::mem::replace(&mut e.props.lifetime_range, lifetime);
        e.spawn_accepted(e.particle_index, 0.0, first_update, None, SpawnContext { owner: &self.owner, rng: &mut self.rng, others: &Others { before, after } });
        e.props.start_location_offset = current;
        e.props.lifetime_range = range;
        e.advance_slot(limit);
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

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-particles/sim/emitter.rs"]
mod tests;
