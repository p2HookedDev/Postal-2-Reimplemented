use rapier3d::prelude::*;

use crate::{BodyId, Impact, MAX_STEPS, STEP, Solid, World, ragdoll, steps_owed};

const STILL_SPIN: f32 = 0.032;
const STILL_ACCELERATION: f32 = 11.2;
const STILL_SPIN_ACCELERATION: f32 = 0.224;
const AWAKE_BEFORE_SLEEP: f32 = 0.2;

#[derive(Default)]
pub(crate) struct Motion {
    linvel: Vector,
    angvel: Vector,
    awake: f32,
}

fn collides(collider: &Collider) -> bool {
    collider.is_enabled() && collider.collision_groups() != InteractionGroups::none()
}

fn placed_pose(body: &RigidBody, collider: &Collider) -> Pose {
    collider.position_wrt_parent().map_or(*collider.position(), |offset| *body.position() * *offset)
}

impl World {
    pub fn wake(&mut self, id: BodyId) {
        self.wakes += 1;
        self.wake_body(id.0);
        for handle in self.dormant_pile(id.0) {
            self.wake_body(handle);
        }
    }

    /// Karma enables every disabled body joined to an enabled one, so a joint never pins a body to a frozen partner.
    fn wake_joined(&mut self) {
        while !self.dormant.is_empty() {
            let joined: Vec<RigidBodyHandle> = self
                .impulse_joints
                .iter()
                .flat_map(|(_, joint)| [(joint.body1(), joint.body2()), (joint.body2(), joint.body1())])
                .filter(|&(this, other)| self.dormant.contains(&this) && self.bodies.get(other).is_some_and(|body| body.is_dynamic() && !body.is_sleeping()))
                .map(|(this, _)| this)
                .collect();
            if joined.is_empty() {
                return;
            }
            for handle in joined {
                self.wake(BodyId(handle));
            }
        }
    }

    pub(crate) fn wake_body(&mut self, handle: RigidBodyHandle) {
        let dormant = self.dormant.remove(&handle);
        let held = self.held.remove(&handle);
        if let Some(body) = self.bodies.get_mut(handle) {
            if dormant {
                body.set_body_type(RigidBodyType::Dynamic, false);
                body.recompute_mass_properties_from_colliders(&self.colliders);
            }
            if let Some((linvel, angvel)) = held {
                body.set_linvel(linvel, false);
                body.set_angvel(angvel, false);
            }
            body.wake_up(true);
        }
    }

    pub fn disable(&mut self, id: BodyId) {
        let Some(motion) = self.bodies.get(id.0).filter(|_| !self.dormant.contains(&id.0)).map(|body| (body.linvel(), body.angvel())) else { return };
        self.sleep(id);
        self.held.insert(id.0, motion);
    }

    pub fn sleep(&mut self, id: BodyId) {
        self.held.remove(&id.0);
        if let Some(body) = self.bodies.get_mut(id.0) {
            body.set_linvel(Vector::ZERO, false);
            body.set_angvel(Vector::ZERO, false);
            body.set_body_type(RigidBodyType::Fixed, false);
            self.dormant.insert(id.0);
        }
    }

    pub fn step(&mut self, dt: f32) -> Vec<Impact> {
        let mut impacts = Vec::new();
        self.step_into(dt, &mut impacts);
        impacts
    }

    /// Returns whether any fixed step ran. Pending impulses must reach the solver before speed limits.
    pub fn step_into(&mut self, dt: f32, impacts: &mut Vec<Impact>) -> bool {
        if dt <= 0.0 {
            return false;
        }
        let time = dt.min(MAX_STEPS as f32 * STEP);
        for handle in self.forced.drain(..) {
            if let Some(body) = self.bodies.get_mut(handle) {
                let (force, torque) = (body.user_force(), body.user_torque());
                body.reset_forces(false);
                body.reset_torques(false);
                body.apply_impulse(force * time, false);
                body.apply_torque_impulse(torque * time, false);
            }
        }
        let (steps, owed) = steps_owed(self.owed + dt);
        self.owed = owed;
        if steps == 0 {
            return false;
        }
        for (handle, impulse) in self.pending_impulses.drain() {
            if let Some(body) = self.bodies.get_mut(handle) {
                body.apply_impulse(impulse, true);
            }
        }
        self.parameters.dt = STEP;
        let moves: Vec<(RigidBodyHandle, Pose, Pose)> = self.moving.drain().filter_map(|(handle, to)| Some((handle, *self.bodies.get(handle)?.position(), to))).collect();
        self.wake_near_movers(moves.iter().map(|&(handle, _, to)| (handle, Some(to))));
        self.wake_joined();
        for substep in 1..=steps {
            self.prepare_wheels();
            if substep == steps {
                for (handle, body) in self.bodies.iter() {
                    if body.is_dynamic() {
                        self.before.insert(handle.0, *body.position());
                    } else {
                        self.before.remove(handle.0, Pose::IDENTITY);
                    }
                }
            }
            for &(handle, from, to) in &moves {
                if let Some(body) = self.bodies.get_mut(handle) {
                    body.set_next_kinematic_position(from.lerp(&to, substep as f32 / steps as f32));
                }
            }
            self.pipeline.step(
                self.gravity,
                &self.parameters,
                &mut self.islands,
                &mut self.broad_phase,
                &mut self.narrow_phase,
                &mut self.bodies,
                &mut self.colliders,
                &mut self.impulse_joints,
                &mut self.multibody_joints,
                &mut self.soft_bodies,
                &mut self.ccd,
                &self.hooks,
                &self.hooks,
            );
            self.pending_poses.clear();
            self.tire_adhesion();
            self.hold_cones(STEP);
            self.settle_ragdolls();
            self.judge_stillness();
            let mut started = std::mem::take(&mut self.started);
            std::mem::swap(&mut *self.hooks.started.lock().unwrap_or_else(std::sync::PoisonError::into_inner), &mut started);
            for s in started.drain(..) {
                let bodies = s.colliders.map(|c| self.colliders.get(c).and_then(Collider::parent));
                let hard = (s.velocities[0] - s.velocities[1]).length() > ragdoll::SLEEP_SPEED;
                for (this, other) in [(0, 1), (1, 0)] {
                    let awake = bodies[other].and_then(|h| self.bodies.get(h)).is_some_and(|b| b.is_dynamic() && !b.is_sleeping());
                    if let Some(this) = bodies[this].filter(|h| awake && self.dormant.contains(h) && (hard || !self.is_ragdoll_part(*h))) {
                        self.wake(BodyId(this));
                    }
                }
            }
            self.started = started;
            impacts.append(&mut self.hooks.impacts.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        }
        true
    }

    fn judge_stillness(&mut self) {
        let mut moving = Vec::new();
        for (&handle, motion) in &mut self.motion {
            let Some(body) = self.bodies.get(handle) else { continue };
            let (linvel, angvel) = (body.linvel(), body.angvel());
            motion.awake = if body.is_dynamic() && !body.is_sleeping() { motion.awake + STEP } else { 0.0 };
            let slow = linvel.length() <= ragdoll::SLEEP_SPEED && angvel.length() <= STILL_SPIN;
            if !self.dormant.is_empty() && motion.awake > 0.0 && !slow {
                moving.push(BodyId(handle));
            }
            let still = motion.awake >= AWAKE_BEFORE_SLEEP
                && slow
                && (linvel - motion.linvel).length() <= STILL_ACCELERATION * STEP
                && (angvel - motion.angvel).length() <= STILL_SPIN_ACCELERATION * STEP;
            (motion.linvel, motion.angvel) = (linvel, angvel);
            // An infinite threshold lets Rapier sleep the body on its next step; zero keeps it awake.
            if (body.activation().normalized_linear_threshold > 0.0) != still
                && let Some(body) = self.bodies.get_mut(handle)
            {
                body.activation_mut().normalized_linear_threshold = if still { f32::INFINITY } else { 0.0 };
            }
        }
        let loads = self.supported_by(&moving);
        self.wake_resting(loads);
    }

    pub(crate) fn wake_near_movers(&mut self, movers: impl IntoIterator<Item = (RigidBodyHandle, Option<Pose>)>) {
        let margin = self.parameters.prediction_distance();
        let mut reach = Vec::new();
        for (handle, target) in movers {
            let Some(body) = self.bodies.get(handle) else { continue };
            for c in self.active_colliders(body) {
                let mut bounds = c.compute_aabb();
                if let (Some(to), Some(offset)) = (target, c.position_wrt_parent()) {
                    bounds.merge(&c.shape().compute_aabb(&(to * *offset)));
                }
                reach.push((Solid::Body(BodyId(handle)), bounds.loosened(margin)));
            }
        }
        self.wake_in(&reach);
    }

    pub(crate) fn active_colliders<'a>(&'a self, body: &'a RigidBody) -> impl Iterator<Item = &'a Collider> {
        body.colliders().iter().filter_map(|&c| self.colliders.get(c)).filter(|c| collides(c))
    }

    pub(crate) fn supported_by(&self, sources: &[BodyId]) -> Vec<RigidBodyHandle> {
        let mut loads = Vec::new();
        if sources.is_empty() || self.dormant.is_empty() {
            return loads;
        }
        let fixed = self.broad_phase.as_query_pipeline(self.narrow_phase.query_dispatcher(), &self.bodies, &self.colliders, QueryFilter::only_fixed());
        let skips_fixed = |c: &Collider| !c.active_collision_types().contains(ActiveCollisionTypes::FIXED_FIXED);
        for source in sources {
            let Some(body) = self.bodies.get(source.0).filter(|body| !body.is_kinematic()) else { continue };
            let eligible = |other| {
                self.dormant.contains(&other)
                    && !sources.contains(&BodyId(other))
                    && self.hooks.allows_contact(source.0, Solid::Body(BodyId(other)), &self.colliders)
            };
            for &collider in body.colliders() {
                let Some(shape) = self.colliders.get(collider).filter(|c| collides(c)) else { continue };
                // A teleport leaves the previous contacts in the solver until the next step.
                if placed_pose(body, shape) != *shape.position() {
                    continue;
                }
                for pair in self.narrow_phase.contact_pairs_with(collider) {
                    let (other, side) = if pair.collider1 == collider { (pair.collider2, 1.0) } else { (pair.collider1, -1.0) };
                    let Some(other) = self.colliders.get(other).filter(|c| collides(c)).and_then(Collider::parent) else { continue };
                    if eligible(other)
                        && !loads.contains(&other)
                        && !self.pending_poses.contains(&other)
                        && pair.solver_manifolds().iter().any(|m| !m.data.solver_contacts.is_empty() && side * m.data.normal.dot(self.gravity) <= 0.0)
                    {
                        loads.push(other);
                    }
                }
                // Rapier has no contact manifold between two fixed props.
                let area = (body.is_fixed() && skips_fixed(shape)).then(|| shape.compute_aabb().loosened(self.parameters.prediction_distance()));
                let nearby = area.into_iter()
                    .flat_map(|bounds| fixed.intersect_aabb_conservative(bounds))
                    .filter(|(_, c)| skips_fixed(c) && collides(c))
                    .filter_map(|(_, c)| c.parent());
                for other in nearby.chain(self.pending_poses.iter().copied()) {
                    if eligible(other) && !loads.contains(&other) && self.placed_on(other, shape) {
                        loads.push(other);
                    }
                }
            }
        }
        loads
    }

    fn placed_on(&self, handle: RigidBodyHandle, support: &Collider) -> bool {
        let Some(body) = self.bodies.get(handle) else { return false };
        let margin = self.parameters.prediction_distance();
        self.active_colliders(body).any(|c| {
            let hit = rapier3d::parry::query::contact(support.position(), support.shape(), &placed_pose(body, c), c.shape(), margin);
            matches!(hit, Ok(Some(hit)) if hit.normal1.dot(self.gravity) <= 0.0)
        })
    }

    pub(crate) fn wake_resting(&mut self, handles: Vec<RigidBodyHandle>) {
        for handle in handles {
            if self.is_sleeping(BodyId(handle)) {
                self.wake(BodyId(handle));
            }
        }
    }

    pub(crate) fn wake_in(&mut self, reach: &[(Solid, Aabb)]) {
        if reach.is_empty() {
            return;
        }
        let near: Vec<RigidBodyHandle> = self
            .bodies
            .iter()
            .filter(|&(handle, body)| self.dormant.contains(&handle) || (body.is_dynamic() && body.is_sleeping()))
            .filter(|&(handle, body)| {
                self.active_colliders(body).any(|c| {
                    let aabb = if self.pending_poses.contains(&handle) {
                        c.shape().compute_aabb(&placed_pose(body, c))
                    } else {
                        c.compute_aabb()
                    };
                    reach.iter().any(|(source, r)| r.intersects(&aabb) && self.hooks.allows_contact(handle, *source, &self.colliders))
                })
            })
            .map(|(handle, _)| handle)
            .collect();
        self.wake_resting(near);
    }
}
