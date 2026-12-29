use rapier3d::prelude::*;

use crate::{BodyId, Impact, MAX_STEPS, STEP, World, ragdoll, steps_owed};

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
        self.wake_near_movers(&moves);
        self.wake_joined();
        for substep in 1..=steps {
            self.prepare_wheels();
            if substep == steps {
                self.before.clear();
                self.before.extend(self.bodies.iter().filter(|(_, body)| body.is_dynamic() && !body.is_sleeping()).map(|(handle, body)| (handle, *body.position())));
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
        for (&handle, motion) in &mut self.motion {
            let Some(body) = self.bodies.get(handle) else { continue };
            let (linvel, angvel) = (body.linvel(), body.angvel());
            motion.awake = if body.is_dynamic() && !body.is_sleeping() { motion.awake + STEP } else { 0.0 };
            let still = motion.awake >= AWAKE_BEFORE_SLEEP
                && linvel.length() <= ragdoll::SLEEP_SPEED
                && angvel.length() <= STILL_SPIN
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
    }

    fn wake_near_movers(&mut self, moves: &[(RigidBodyHandle, Pose, Pose)]) {
        let colliders = &self.colliders;
        let margin = self.parameters.prediction_distance();
        let reach: Vec<Aabb> = moves
            .iter()
            .filter_map(|&(handle, _, to)| {
                let swept = |c: &Collider| Some(c.compute_aabb().merged(&c.shape().compute_aabb(&(to * *c.position_wrt_parent()?))).loosened(margin));
                self.bodies.get(handle)?.colliders().iter().filter_map(|&c| colliders.get(c)).filter_map(swept).reduce(|a, b| a.merged(&b))
            })
            .collect();
        self.wake_in(&reach);
    }

    pub(crate) fn wake_in(&mut self, reach: &[Aabb]) {
        if reach.is_empty() {
            return;
        }
        let colliders = &self.colliders;
        let near: Vec<RigidBodyHandle> = self
            .bodies
            .iter()
            .filter(|&(handle, body)| (self.dormant.contains(&handle) || (body.is_dynamic() && body.is_sleeping())) && !self.out_of_collision(handle))
            .filter(|(_, body)| body.colliders().iter().filter_map(|&c| colliders.get(c)).map(Collider::compute_aabb).any(|aabb| reach.iter().any(|r| r.intersects(&aabb))))
            .map(|(handle, _)| handle)
            .collect();
        for handle in near {
            self.wake(BodyId(handle));
        }
    }
}
