use rapier3d::prelude::*;

use std::sync::{Mutex, PoisonError};
use crate::{Hooks, JointId, STEP, World, from_rapier, level_contact::{CONTACT_SOFTNESS, ROW_EPSILON, inverse_effective_mass}, ragdoll::axes_rotation};

/// Angular quantities in radians and seconds. Torques use the world's length units squared.
#[derive(Clone, Copy, Default)]
pub struct WheelControl {
    pub torque: f32,
    pub brake: f32,
    pub speed: f32,
    pub steer: f32,
    pub gap: f32,
    pub steer_speed: f32,
    pub steer_torque: f32,
}

pub struct WheelState {
    pub height: f32,
    pub angle: f32,
    pub spin: f32,
    pub slip: Option<p2_math::Vector>,
}

#[derive(Clone, Copy, Default)]
pub struct TireMaterial {
    pub friction: [f32; 2],
    pub max_slip: [f32; 2],
    pub min_slip: f32,
    pub slip_rate: f32,
    pub restitution: f32,
    pub softness: f32,
    pub adhesion: f32,
}

pub(super) struct Tire {
    pub(super) joint: JointId,
    pub(super) local_axle: Vector,
    material: TireMaterial,
    contact: Mutex<Option<TireContact>>,
}

#[derive(Clone, Copy)]
struct TireContact {
    slip: Vector,
    point: Vector,
    normal: Vector,
    other: Option<RigidBodyHandle>,
}

fn contact_inverse_mass(body: &RigidBody, other: Option<&RigidBody>, point: Vector, dir: Vector) -> Real {
    let inv = |b: &RigidBody| inverse_effective_mass(b.mass_properties(), point, dir);
    inv(body) + other.map_or(0.0, inv)
}

impl Hooks {
    pub(super) fn tire_contact(&self, context: &mut ContactModificationContext) {
        let ModifiableContacts::Rigid(contacts) = &mut context.contacts else { return };
        if contacts.solver_contacts.is_empty() {
            return;
        }
        let tire = |h: Option<RigidBodyHandle>| h.and_then(|id| Some((self.tires.get(&id)?, context.bodies.get(id)?)));
        let (tire, body, surface, sign) = match (tire(context.rigid_body1), tire(context.rigid_body2)) {
            (Some((t, b)), None) => (t, b, context.rigid_body2, -1.0),
            (None, Some((t, b))) => (t, b, context.rigid_body1, 1.0),
            _ => return,
        };
        let other = surface.and_then(|h| context.bodies.get(h));
        let axis = body.position().rotation * tire.local_axle;
        let normal = *contacts.normal;
        let roll = axis.cross(normal).try_normalize().unwrap_or_else(|| normal.any_orthonormal_vector());
        let lateral = normal.cross(roll);
        let mat = tire.material;
        let compliance = mat.min_slip + mat.slip_rate * body.angvel().dot(axis).abs();
        let mut fastest = None;
        for contact in contacts.solver_contacts.iter_mut() {
            let point = (contact.anchor1 + contact.anchor2) * 0.5;
            let relative = body.velocity_at_point(point) - other.map_or(Vector::ZERO, |b| b.velocity_at_point(point));
            let slip = relative - normal * relative.dot(normal);
            if fastest.is_none_or(|c: TireContact| slip.length_squared() > c.slip.length_squared()) {
                fastest = Some(TireContact { slip, point, normal: normal * sign, other: surface });
            }
            // Rapier uses one contact spring for the entire world.
            if contact.dist < 0.0 && mat.softness != CONTACT_SOFTNESS {
                let diagonal = contact_inverse_mass(body, other, point, normal) + ROW_EPSILON;
                contact.dist *= (diagonal + CONTACT_SOFTNESS / STEP) / (diagonal + mat.softness.max(0.0) / STEP);
            }
            // Approximates force-dependent slip by retaining the compliant part of each tangent speed.
            for (dir, limit) in [roll, lateral].into_iter().zip(mat.max_slip) {
                let softness = compliance.min(limit).abs();
                if softness == 0.0 {
                    continue;
                }
                let response = STEP * contact_inverse_mass(body, other, point, dir);
                contact.tangent_velocity += dir * (sign * slip.dot(dir) * softness / (softness + response).max(1e-8));
            }
        }
        let Some(sample) = fastest else { return };
        let slip = sample.slip;
        let direction = slip.try_normalize().unwrap_or(roll);
        *contacts.friction = (mat.friction[0] * direction.dot(roll).powi(2) + mat.friction[1] * direction.dot(lateral).powi(2)).max(0.0);
        *contacts.restitution = mat.restitution.max(0.0);
        let mut recorded = tire.contact.lock().unwrap_or_else(PoisonError::into_inner);
        if recorded.is_none_or(|c| slip.length_squared() > c.slip.length_squared()) {
            *recorded = Some(sample);
        }
    }
}

pub(super) struct Wheel {
    frames: [Rotation; 2],
    control: WheelControl,
}

impl Wheel {
    pub(super) fn new(frames: [Rotation; 2]) -> Self {
        Self { frames, control: WheelControl::default() }
    }

    fn axes(&self, chassis: &RigidBody, tire: &RigidBody) -> (Rotation, Vector, f32) {
        let frame = chassis.position().rotation * self.frames[0];
        let axle = tire.position().rotation * self.frames[1] * Vector::Y;
        let local = frame.inverse() * axle;
        (frame, axle, local.z.atan2(local.y))
    }
}

impl World {
    pub fn set_tire_material(&mut self, id: JointId, material: Option<TireMaterial>) {
        let Some(wheel) = self.wheels.get(&id.0) else { return };
        let Some(joint) = self.impulse_joints.get(id.0) else { return };
        let body = joint.body2();
        if let Some(material) = material {
            let tire = self.hooks.tires.entry(body).or_insert_with(|| Tire {
                joint: id, local_axle: wheel.frames[1] * Vector::Y, material, contact: Mutex::default(),
            });
            tire.material = material;
        } else {
            self.hooks.tires.remove(&body);
        }
    }

    pub fn set_wheel_control(&mut self, id: JointId, control: WheelControl) {
        if let Some(wheel) = self.wheels.get_mut(&id.0) {
            wheel.control = control;
        }
    }

    pub fn wheel_state(&self, id: JointId) -> Option<WheelState> {
        let wheel = self.wheels.get(&id.0)?;
        let joint = self.impulse_joints.get(id.0)?;
        let a = self.bodies.get(joint.body1())?;
        let b = self.bodies.get(joint.body2())?;
        let (frame, axle, angle) = wheel.axes(a, b);
        let anchor = a.position().transform_point(joint.data.local_frame1.translation);
        let slip = self.hooks.tires.get(&joint.body2()).and_then(|t| t.contact.lock().unwrap_or_else(PoisonError::into_inner).map(|c| c.slip));
        Some(WheelState { height: (b.position().translation - anchor).dot(frame * Vector::X), angle, spin: b.angvel().dot(axle), slip: slip.map(from_rapier) })
    }

    // Rapier contacts only push, so this approximates Karma's pull on separation, once per tire.
    pub(super) fn tire_adhesion(&mut self) {
        for (&handle, tire) in &mut self.hooks.tires {
            let limit = tire.material.adhesion * STEP;
            if limit <= 0.0 { continue; }
            let Some(c) = *tire.contact.get_mut().unwrap_or_else(PoisonError::into_inner) else { continue };
            let Some(body) = self.bodies.get(handle).filter(|b| b.is_dynamic() && !b.is_sleeping()) else { continue };
            let other = c.other.and_then(|h| self.bodies.get(h));
            let speed = |b: &RigidBody| b.velocity_at_point(c.point).dot(c.normal);
            let separating = speed(body) - other.map_or(0.0, speed);
            if separating <= 0.0 { continue; }
            let inv = contact_inverse_mass(body, other, c.point, c.normal);
            let impulse = c.normal * (separating / inv.max(1e-8)).min(limit);
            self.bodies[handle].apply_impulse_at_point(-impulse, c.point, false);
            if let Some(h) = c.other {
                self.bodies[h].apply_impulse_at_point(impulse, c.point, false);
            }
        }
    }

    pub(super) fn prepare_wheels(&mut self) {
        self.hooks.tires.retain(|_, tire| self.impulse_joints.get(tire.joint.0).is_some());
        self.wheels.retain(|&id, wheel| {
            let Some(joint) = self.impulse_joints.get_mut(id, false) else { return false };
            let (Some(a), Some(b)) = (self.bodies.get(joint.body1()), self.bodies.get(joint.body2())) else { return false };
            if let Some(tire) = self.hooks.tires.get_mut(&joint.body2()) {
                *tire.contact.get_mut().unwrap_or_else(PoisonError::into_inner) = None;
            }
            if a.is_sleeping() && b.is_sleeping() {
                return true;
            }
            let (frame, axle, angle) = wheel.axes(a, b);
            let data = &mut joint.data;
            let locked = data.locked_axes.contains(JointAxesMask::ANG_X);
            // The axle stays fixed in tire space, the suspension axis in chassis space.
            let up = frame * Vector::X;
            data.local_frame1.rotation = if locked { wheel.frames[0] } else { wheel.frames[0] * Rotation::from_rotation_x(angle) };
            let tire_frame = axes_rotation(up - axle * up.dot(axle), axle);
            data.local_frame2.rotation = b.position().rotation.inverse() * tire_frame;
            let c = wheel.control;
            if !locked {
                let error = c.steer - angle;
                let rate = (error / c.gap.max(1e-6)).clamp(-1.0, 1.0) * c.steer_speed;
                data.set_motor_velocity(JointAxis::AngX, rate, 1e4).set_motor_max_force(JointAxis::AngX, c.steer_torque);
            }
            let (speed, torque) = if c.brake > 0.0 { (0.0, c.brake) } else { (c.speed * c.torque.signum(), c.torque.abs()) };
            if torque > 0.0 {
                // A rigid speed servo oscillates on low-inertia tires under traction.
                let gain = if c.brake > 0.0 { 1e4 } else { self.parameters.num_solver_iterations as f32 / STEP };
                data.set_motor_velocity(JointAxis::AngY, speed, gain).set_motor_max_force(JointAxis::AngY, torque);
            } else {
                data.motor_axes.remove(JointAxesMask::ANG_Y);
            }
            true
        });
    }
}
