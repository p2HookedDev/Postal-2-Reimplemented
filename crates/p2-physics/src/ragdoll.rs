//! Retail drops contacts between ragdolls and with props; ours keeps them so corpses stack and push props.

use rapier3d::prelude::*;
use rustc_hash::FxHashSet;

use crate::level_contact::ONE_SIDED;
use crate::{BodyId, Shape, World, body_collider, body_pair, collider, pose, to_rapier};

#[derive(Debug, Clone, PartialEq)]
pub struct PartParams {
    pub shapes: Vec<Shape>,
    pub location: p2_math::Vector,
    pub rotation: [f32; 4],
    pub mass: f32,
    pub center_of_mass: p2_math::Vector,
    /// Absolute moments in Unreal units, ordered XX, XY, XZ, YY, YZ, ZZ.
    pub inertia: [f32; 6],
    pub velocity: p2_math::Vector,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JointLimit {
    Hinge(Option<AngularLimit>),
    Cone { swing: Option<AngularLimit>, twist: Option<f32> },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AngularLimit {
    /// Hinge stops or cone half angles in radians. Spring coefficients use Karma units.
    pub angles: [f32; 2],
    pub stiffness: f32,
    pub damping: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JointParams {
    pub child: usize,
    pub parent: usize,
    pub child_anchor: p2_math::Vector,
    pub child_axes: [p2_math::Vector; 2],
    pub parent_anchor: p2_math::Vector,
    pub parent_axes: [p2_math::Vector; 2],
    pub limit: JointLimit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RagdollParams {
    pub parts: Vec<PartParams>,
    pub joints: Vec<JointParams>,
    pub no_collision: Vec<[usize; 2]>,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub friction: f32,
    pub restitution: f32,
    pub asleep: bool,
}

pub(crate) const SLEEP_SPEED: f32 = 7.07;
const REST_REACH: f32 = SLEEP_SPEED * SLEEP_TIME;
const SPAWN_LIFT_MOST: f32 = 64.0;
const SPAWN_CLEARANCE: f32 = 1.0;
const REST_TURN: f32 = 0.1;
const REST_STEPS: u32 = (SLEEP_TIME / crate::STEP + 0.5) as u32;
const PILE_REACH: f32 = 2.0;
const SLEEP_ANGULAR_SPEED: f32 = 0.032;
const SLEEP_TIME: f32 = 0.5;
const LIMIT_HZ: f32 = 15.0;
const LIMIT_DAMPING: f32 = 5.0;
const CONE_HOLD: f32 = 0.3;
const CONE_RESTING: f32 = 1.0;

pub(crate) struct Resting {
    parts: Vec<RigidBodyHandle>,
    marks: Vec<Pose>,
    separating: Vec<(RigidBodyHandle, RigidBodyHandle)>,
    steps: u32,
}

pub(crate) struct Cone {
    pub(crate) parent: RigidBodyHandle,
    pub(crate) child: RigidBodyHandle,
    pub(crate) parent_frame: Rotation,
    pub(crate) child_frame: Rotation,
    pub(crate) half_angles: [f32; 2],
}

fn swing_excess(d: Vector, [about_y, about_z]: [f32; 2]) -> Option<(f32, Vector)> {
    let side = (d.y * d.y + d.z * d.z).sqrt();
    if side < 1e-6 {
        return None;
    }
    let angle = d.x.clamp(-1.0, 1.0).acos();
    let reach = ((angle * d.z / side / about_y).powi(2) + (angle * d.y / side / about_z).powi(2)).sqrt();
    (reach > 1.0).then(|| (angle - angle / reach, Vector::new(0.0, -d.z, d.y) / side))
}

const INERTIA_RATIO: f32 = 25.0;

// A light part between two heavy neighbours otherwise spins out of its constraint.
fn mass_properties(params: &RagdollParams) -> Vec<MassProperties> {
    let mut props: Vec<_> = params.parts.iter().map(|part| {
        let com = to_rapier(part.center_of_mass);
        let [xx, xy, xz, yy, yz, zz] = part.inertia;
        if xy == 0.0 && xz == 0.0 && yz == 0.0 {
            MassProperties::new(com, part.mass, Vector::new(xx, yy, zz))
        } else {
            MassProperties::with_inertia_matrix(com, part.mass, crate::bodies::symmetric_matrix(part.inertia))
        }
    }).collect();
    let mut least = vec![0.0_f32; props.len()];
    for joint in &params.joints {
        let (a, b) = (joint.child, joint.parent);
        if a < props.len() && b < props.len() {
            least[a] = least[a].max(props[b].principal_inertia().max_element() / INERTIA_RATIO);
            least[b] = least[b].max(props[a].principal_inertia().max_element() / INERTIA_RATIO);
        }
    }
    for (prop, floor) in props.iter_mut().zip(least) {
        if floor > 0.0 {
            prop.inv_principal_inertia = prop.inv_principal_inertia.min(Vector::splat(floor.recip()));
        }
    }
    props
}

pub fn shapes_inertia(shapes: &[Shape], mass: f32) -> Option<[f32; 6]> {
    let props = shapes.iter().filter_map(collider).map(|builder| builder.build().mass_properties()).reduce(|a, b| a + b)?;
    let scale = mass / props.mass();
    let mean = props.principal_inertia().element_sum() * scale / 3.0;
    scale.is_finite().then_some([mean, 0.0, 0.0, mean, 0.0, mean])
}

impl World {
    pub(crate) fn hold_cones(&mut self, dt: f32) {
        let (bodies, dormant) = (&mut self.bodies, &self.dormant);
        self.cones.retain(|cone| bodies.contains(cone.parent) && bodies.contains(cone.child));
        let mut impulses = Vec::new();
        for cone in &self.cones {
            let (Some(parent), Some(child)) = (bodies.get(cone.parent), bodies.get(cone.child)) else { continue };
            if (parent.is_sleeping() && child.is_sleeping()) || dormant.contains(&cone.child) {
                continue;
            }
            let frame = *parent.rotation() * cone.parent_frame;
            let twist_axis = frame.inverse() * (*child.rotation() * cone.child_frame) * Vector::X;
            let Some((excess, axis)) = swing_excess(twist_axis, cone.half_angles) else { continue };
            let axis = frame * axis;
            let inverse_inertia = |body: &RigidBody| axis.dot(body.mass_properties().effective_world_inv_inertia * axis);
            let resistance = inverse_inertia(parent) + inverse_inertia(child);
            let spin = child.angvel() - parent.angvel();
            let speed = spin.dot(axis);
            // Ramp in the restoring impulse so crossing the resting speed cannot kick a limb.
            let blend = (spin.length() / CONE_RESTING - 1.0).clamp(0.0, 1.0);
            let wanted = -CONE_HOLD * excess / dt * blend;
            if speed > wanted && resistance > 0.0 {
                impulses.push((cone.parent, cone.child, axis * ((wanted - speed) / resistance)));
            }
        }
        for (parent, child, impulse) in impulses {
            if let Some(body) = bodies.get_mut(child) {
                body.apply_torque_impulse(impulse, false);
            }
            if let Some(body) = bodies.get_mut(parent) {
                body.apply_torque_impulse(-impulse, false);
            }
        }
    }

    fn spawn_lift(&self, parts: &[PartParams]) -> f32 {
        let top = parts.iter().map(|part| part.location.z).fold(f32::MIN, f32::max);
        let ends = parts.iter().flat_map(|part| {
            let turn = Rotation::from_array(part.rotation);
            part.shapes.iter().flat_map(move |shape| match shape {
                Shape::Capsule(a, b, _) => vec![*a, *b],
                Shape::Sphere(centre, _) => vec![*centre],
                Shape::Hull(points) => points.iter().copied().map(Into::into).collect(),
                _ => Vec::new(),
            })
            .map(move |end| to_rapier(part.location) + turn * to_rapier(end))
        });
        let ends: Vec<Vector> = ends.collect();
        let Some(&first) = ends.first() else { return 0.0 };
        let (low, high) = ends.iter().fold((first, first), |(low, high), &end| (low.min(end), high.max(end)));
        let reach = Aabb::new(low, Vector::new(high.x, high.y, high.z.max(top) + SPAWN_LIFT_MOST));
        let blocking: Vec<&Collider> = self
            .level
            .iter()
            .filter(|handle| !self.hooks.loose_only.contains(handle))
            .filter_map(|&handle| self.colliders.get(handle))
            .filter(|collider| collider.compute_aabb().intersects(&reach))
            .collect();
        let below_top = |end: Vector| {
            let reach = top - end.z;
            let ray = Ray::new(Vector::new(end.x, end.y, top), Vector::NEG_Z);
            let floor = blocking.iter().filter(|collider| collider.user_data == ONE_SIDED).filter_map(|collider| collider.shape().cast_ray(collider.position(), &ray, reach, true)).min_by(f32::total_cmp)?;
            Some(reach - floor)
        };
        let under_face = |end: Vector| {
            let up = Ray::new(end, Vector::Z);
            let above = blocking.iter().filter_map(|collider| {
                let (shape, pose) = (collider.shape(), collider.position());
                let Some(mesh) = shape.as_trimesh() else {
                    return shape.contains_point(pose, end).then(|| shape.cast_ray(pose, &up, SPAWN_LIFT_MOST, false).map(|exit| (exit, true))).flatten();
                };
                let hit = shape.cast_ray(pose, &up, SPAWN_LIFT_MOST, false)?;
                let (projection, _) = mesh.project_local_point_and_get_feature(pose.inverse_transform_point(up.point_at(hit)));
                let triangle = mesh.triangle(projection.subshape);
                let [a, b, c] = [triangle.a, triangle.b, triangle.c].map(|corner| pose.transform_point(corner));
                Some((hit, (b - a).cross(c - a).z > 0.0))
            });
            above.min_by(|x, y| x.0.total_cmp(&y.0)).and_then(|(hit, floor)| floor.then_some(hit))
        };
        let depth = |end: Vector| below_top(end).filter(|_| end.z < top).into_iter().chain(under_face(end)).fold(0.0, f32::max);
        ends.into_iter().map(depth).fold(0.0, f32::max).min(SPAWN_LIFT_MOST)
    }

    pub fn add_ragdoll(&mut self, params: &RagdollParams) -> Vec<BodyId> {
        let lift = self.spawn_lift(&params.parts);
        let offset = p2_math::Vector::new(0.0, 0.0, if lift > 0.0 { lift + SPAWN_CLEARANCE } else { 0.0 });
        let masses = mass_properties(params);
        let mut activation = RigidBodyActivation::active();
        activation.normalized_linear_threshold = SLEEP_SPEED / self.parameters.length_unit;
        activation.angular_threshold = SLEEP_ANGULAR_SPEED;
        activation.time_until_sleep = SLEEP_TIME;
        let bodies: Vec<BodyId> = params.parts.iter().zip(masses).map(|(part, mass)| self.ragdoll_body(part, mass, offset, params, activation)).collect();
        for joint in &params.joints {
            self.ragdoll_joint(joint, &bodies);
        }
        let separating = self.exclude_self_contacts(params, &bodies);
        if params.asleep {
            for id in &bodies {
                if let Some(body) = self.bodies.get_mut(id.0) {
                    body.sleep();
                }
            }
        }
        self.ragdolls.push(Resting { parts: bodies.iter().map(|id| id.0).collect(), marks: Vec::new(), separating, steps: 0 });
        bodies
    }

    fn exclude_self_contacts(&mut self, params: &RagdollParams, bodies: &[BodyId]) -> Vec<(RigidBodyHandle, RigidBodyHandle)> {
        let mut separating = Vec::new();
        // Stock rigs often exclude a limb from every other shaped part.
        let shaped = params.parts.iter().filter(|part| !part.shapes.is_empty()).count();
        let mut excluded = vec![0; bodies.len()];
        for &[a, b] in &params.no_collision {
            if a < bodies.len() && b < bodies.len() && a != b {
                excluded[a] += 1;
                excluded[b] += 1;
            }
        }
        let joined: FxHashSet<_> = params.joints.iter().map(|j| (j.child.min(j.parent), j.child.max(j.parent))).collect();
        for &[a, b] in &params.no_collision {
            let (Some(&first), Some(&second)) = (bodies.get(a), bodies.get(b)) else { continue };
            let blanket = shaped > 2 && excluded[a].max(excluded[b]) == shaped - 1;
            let pair = body_pair(first.0, second.0);
            if blanket && !joined.contains(&(a.min(b), a.max(b))) {
                if !Self::parts_overlap(&self.bodies, &self.colliders, pair) {
                    continue;
                }
                separating.push(pair);
            }
            self.hooks.disabled.insert(pair);
        }
        separating
    }

    fn parts_overlap(bodies: &RigidBodySet, colliders: &ColliderSet, (a, b): (RigidBodyHandle, RigidBodyHandle)) -> bool {
        bodies[a].colliders().iter().any(|&i| {
            let first = &colliders[i];
            bodies[b].colliders().iter().any(|&j| {
                let second = &colliders[j];
                first.compute_aabb().intersects(&second.compute_aabb())
                    && rapier3d::parry::query::intersection_test(first.position(), first.shape(), second.position(), second.shape())
                        .map_or(true, |hit| hit.intersecting)
            })
        })
    }

    pub(crate) fn settle_ragdolls(&mut self) {
        let mut frozen = Vec::new();
        for ragdoll in &mut self.ragdolls {
            let awake = |&part: &RigidBodyHandle| self.bodies.get(part).filter(|body| body.is_dynamic() && !body.is_sleeping()).map(|body| *body.position());
            let poses = &mut self.rest_poses;
            poses.clear();
            poses.extend(ragdoll.parts.iter().map_while(awake));
            if poses.len() != ragdoll.parts.len() {
                ragdoll.marks.clear();
                continue;
            }
            // A folded spawn pose needs clearance once.
            ragdoll.separating.retain(|&pair| {
                if Self::parts_overlap(&self.bodies, &self.colliders, pair) {
                    return true;
                }
                self.hooks.disabled.remove(&pair);
                false
            });
            let moved = ragdoll.marks.iter().zip(poses.iter()).any(|(mark, pose)| mark.translation.distance(pose.translation) > REST_REACH);
            let turned = !moved && ragdoll.marks.iter().zip(poses.iter()).any(|(mark, pose)| mark.rotation.angle_between(pose.rotation) > REST_TURN);
            if ragdoll.marks.len() != poses.len() || moved || turned {
                self.rest_broken[0] += u32::from(moved);
                self.rest_broken[1] += u32::from(turned);
                std::mem::swap(&mut ragdoll.marks, poses);
                ragdoll.steps = 0;
            } else {
                ragdoll.steps += 1;
                if ragdoll.steps >= REST_STEPS {
                    frozen.extend(&ragdoll.parts);
                    ragdoll.marks.clear();
                    ragdoll.steps = 0;
                }
            }
        }
        for handle in frozen {
            self.sleep(BodyId(handle));
        }
    }

    pub(crate) fn forget_ragdoll_part(&mut self, handle: RigidBodyHandle) {
        for ragdoll in &mut self.ragdolls {
            ragdoll.parts.retain(|&part| part != handle);
            ragdoll.separating.retain(|&(a, b)| a != handle && b != handle);
        }
        self.ragdolls.retain(|ragdoll| !ragdoll.parts.is_empty());
    }

    pub(crate) fn is_ragdoll_part(&self, handle: RigidBodyHandle) -> bool {
        self.ragdolls.iter().any(|ragdoll| ragdoll.parts.contains(&handle))
    }

    pub(crate) fn dormant_pile(&self, handle: RigidBodyHandle) -> Vec<RigidBodyHandle> {
        if self.dormant.is_empty() {
            return Vec::new();
        }
        let is_dormant = |ragdoll: &Resting| ragdoll.parts.iter().any(|&part| self.dormant.contains(&part) && !self.out_of_collision(part));
        let Some(first) = self.ragdolls.iter().position(|ragdoll| ragdoll.parts.contains(&handle)).filter(|_| self.ragdolls.iter().any(is_dormant)) else {
            return Vec::new();
        };
        let part_boxes = |ragdoll: &Resting| {
            let colliders = ragdoll.parts.iter().filter_map(|&part| self.bodies.get(part)).flat_map(|body| body.colliders().iter());
            colliders.filter_map(|&c| self.colliders.get(c)).map(Collider::compute_aabb).reduce(|a, b| a.merged(&b))
        };
        let mut boxes: Vec<Option<Aabb>> = self.ragdolls.iter().enumerate().map(|(at, ragdoll)| (at == first || is_dormant(ragdoll)).then(|| part_boxes(ragdoll)).flatten()).collect();
        let mut pile = vec![(first, boxes[first].take())];
        let mut next = 0;
        while let Some(&(_, aabb)) = pile.get(next) {
            next += 1;
            let Some(reach) = aabb.map(|aabb| aabb.loosened(PILE_REACH)) else { continue };
            for (other, slot) in boxes.iter_mut().enumerate() {
                if slot.is_some_and(|aabb| aabb.intersects(&reach)) {
                    pile.push((other, slot.take()));
                }
            }
        }
        pile.into_iter().flat_map(|(ragdoll, _)| &self.ragdolls[ragdoll].parts).copied().filter(|part| self.dormant.contains(part)).collect()
    }

    fn ragdoll_body(&mut self, part: &PartParams, mass: MassProperties, offset: p2_math::Vector, params: &RagdollParams, activation: RigidBodyActivation) -> BodyId {
        let body = RigidBodyBuilder::dynamic()
            .pose(pose(part.location + offset, part.rotation))
            .linvel(to_rapier(part.velocity))
            .additional_mass_properties(mass)
            .linear_damping(params.linear_damping)
            .angular_damping(params.angular_damping)
            .build();
        let handle = self.bodies.insert(body);
        if let Some(body) = self.bodies.get_mut(handle) {
            *body.activation_mut() = activation;
        }
        for shape in &part.shapes {
            let Some(builder) = collider(shape) else { continue };
            let resting_contacts = ActiveCollisionTypes::default() | ActiveCollisionTypes::FIXED_FIXED;
            let collider = body_collider(builder.density(0.0), params.friction, params.restitution).active_collision_types(resting_contacts).build();
            self.colliders.insert_with_parent(collider, handle, &mut self.bodies);
        }
        if let Some(body) = self.bodies.get_mut(handle) {
            body.recompute_mass_properties_from_colliders(&self.colliders);
        }
        BodyId(handle)
    }

    fn ragdoll_joint(&mut self, joint: &JointParams, bodies: &[BodyId]) {
        let (Some(child), Some(parent)) = (bodies.get(joint.child), bodies.get(joint.parent)) else { return };
        let frame = |anchor: p2_math::Vector, [primary, orthogonal]: [p2_math::Vector; 2]| {
            Pose::from_parts(to_rapier(anchor), axes_rotation(to_rapier(primary), to_rapier(orthogonal)))
        };
        let (parent_frame, child_frame) = (frame(joint.parent_anchor, joint.parent_axes), frame(joint.child_anchor, joint.child_axes));
        let build = |axes: JointAxesMask| GenericJointBuilder::new(axes).local_frame1(parent_frame).local_frame2(child_frame).contacts_enabled(true);
        let locked = match joint.limit {
            JointLimit::Hinge(_) => JointAxesMask::LIN_AXES | JointAxesMask::ANG_Y | JointAxesMask::ANG_Z,
            JointLimit::Cone { .. } => JointAxesMask::LIN_AXES,
        };
        self.impulse_joints.insert(parent.0, child.0, build(locked).build(), true);
        let limit = || build(JointAxesMask::empty());
        let spring = |stop: AngularLimit| {
            let unit = crate::UNITS_PER_METER.powi(2);
            let s = self.limit_softness([parent.0, child.0], stop.stiffness * unit, stop.damping * unit);
            SpringCoefficients::new(s.natural_frequency.min(LIMIT_HZ), s.damping_ratio.max(LIMIT_DAMPING))
        };
        let insert = |world: &mut Self, limits: GenericJointBuilder, softness| {
            world.impulse_joints.insert(parent.0, child.0, limits.softness(softness).build(), true);
        };
        match joint.limit {
            JointLimit::Hinge(Some(stop)) if stop.stiffness > 0.0 => {
                let softness = spring(stop);
                insert(self, limit().limits(JointAxis::AngX, stop.angles), softness);
            }
            JointLimit::Hinge(_) => {}
            JointLimit::Cone { swing, twist } => {
                if let Some(stop) = swing.filter(|s| s.stiffness > 0.0) {
                    let softness = spring(stop);
                    let [y, z] = stop.angles;
                    if y > 0.0 && z > 0.0 {
                        self.cones.push(Cone { parent: parent.0, child: child.0, parent_frame: parent_frame.rotation, child_frame: child_frame.rotation, half_angles: stop.angles });
                    }
                    insert(self, limit().limits(JointAxis::AngY, [-y, y]).limits(JointAxis::AngZ, [-z, z]), softness);
                }
                if let Some(twist) = twist {
                    insert(self, limit().limits(JointAxis::AngX, [-twist, twist]), SpringCoefficients::new(LIMIT_HZ, LIMIT_DAMPING));
                }
            }
        }
    }

    pub fn remove_ragdoll(&mut self, bodies: &[BodyId]) {
        let removed: FxHashSet<RigidBodyHandle> = bodies.iter().map(|id| id.0).collect();
        self.hooks.disabled.retain(|(a, b)| !removed.contains(a) && !removed.contains(b));
        self.ragdolls.retain(|ragdoll| !ragdoll.parts.iter().any(|part| removed.contains(part)));
        for &id in bodies {
            self.take_out_body(id);
        }
    }

    pub fn is_slow(&self, id: BodyId) -> bool {
        self.bodies.get(id.0).is_some_and(|body| body.activation().is_eligible_for_sleep())
    }

    pub fn wake_ragdoll(&mut self, bodies: &[BodyId]) {
        for &id in bodies {
            self.wake(id);
        }
    }

    pub fn set_ragdoll_material(&mut self, bodies: &[BodyId], friction: f32, restitution: f32) {
        for &id in bodies {
            self.set_material(crate::Solid::Body(id), friction, restitution);
        }
    }

    /// Karma accumulates impulses separately from `KSetSkelVel` until the next solve.
    pub fn queue_ragdoll_impulse(&mut self, id: BodyId, impulse: p2_math::Vector, contact: Option<p2_math::Vector>) {
        self.wake(id);
        let Some(body) = self.bodies.get_mut(id.0) else { return };
        let impulse = to_rapier(impulse);
        *self.pending_impulses.entry(id.0).or_default() += impulse;
        // KSetSkelVel replaces only linear velocity, so spin can apply now.
        let Some(point) = contact.map(to_rapier) else { return };
        let closest = body.colliders().iter().map(|&handle| {
            let c = &self.colliders[handle];
            c.shape().project_point(c.position(), point, true).point
        }).min_by(|a, b| a.distance_squared(point).total_cmp(&b.distance_squared(point)));
        if let Some(at) = closest {
            body.apply_torque_impulse((at - body.center_of_mass()).cross(impulse), false);
        }
    }

    pub fn part_motion(&self, id: BodyId) -> Option<(p2_math::Vector, p2_math::Vector)> {
        let body = self.bodies.get(id.0)?;
        let (linear, angular) = self.held.get(&id.0).copied().unwrap_or_else(|| (body.linvel(), body.angvel()));
        // Preserve the pending kick if a cut rebuilds the body before the next step.
        let linear = self.pending_impulses.get(&id.0).map_or(linear, |j| linear + *j * body.mass_properties().effective_inv_mass);
        Some((crate::from_rapier(linear), crate::from_rapier(angular)))
    }

    /// Keeps a faster launch in the same direction while the killing hit's impulse is pending.
    pub fn set_ragdoll_velocity(&mut self, bodies: &[BodyId], velocity: p2_math::Vector, traced_followup: bool) {
        let velocity = to_rapier(velocity);
        if traced_followup && bodies.iter().any(|id| {
            self.pending_impulses.contains_key(&id.0) && self.bodies.get(id.0).is_some_and(|body| body.linvel().dot(velocity) > velocity.length_squared())
        }) {
            return;
        }
        for &id in bodies {
            if self.dormant.contains(&id.0) {
                self.held.entry(id.0).or_default().0 = velocity;
            } else if let Some(body) = self.bodies.get_mut(id.0) {
                body.set_linvel(velocity, false);
            }
        }
    }

    pub fn disable_ragdoll(&mut self, bodies: &[BodyId]) {
        for &id in bodies {
            self.disable(id);
            let Some(body) = self.bodies.get(id.0) else { continue };
            for &handle in body.colliders() {
                if let Some(collider) = self.colliders.get_mut(handle) {
                    collider.set_collision_groups(InteractionGroups::none());
                }
            }
        }
    }

    pub(crate) fn out_of_collision(&self, handle: RigidBodyHandle) -> bool {
        let colliders = self.bodies.get(handle).map_or(&[][..], RigidBody::colliders);
        colliders.iter().filter_map(|&c| self.colliders.get(c)).any(|c| c.collision_groups() == InteractionGroups::none())
    }

}

pub(crate) fn axes_rotation(primary: Vector, orthogonal: Vector) -> Rotation {
    let x = primary.try_normalize().unwrap_or(Vector::X);
    let y = (orthogonal - x * orthogonal.dot(x)).try_normalize().unwrap_or_else(|| x.any_orthonormal_vector());
    Rotation::from_mat3(&Mat3::from_cols(x, y, x.cross(y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inertia_from_shapes_is_the_shapes_at_the_parts_mass() {
        let inertia = shapes_inertia(&[Shape::Sphere(p2_math::Vector::ZERO, 10.0)], 2.0).expect("a sphere has inertia");
        for axis in [inertia[0], inertia[3], inertia[5]] {
            assert!((axis - 0.4 * 2.0 * 100.0).abs() < 1e-3, "{inertia:?}");
        }
        assert_eq!(shapes_inertia(&[], 2.0), None);
    }

    fn floor(world: &mut World) {
        let vertices = [[-2000.0, -2000.0, 0.0], [2000.0, -2000.0, 0.0], [2000.0, 2000.0, 0.0], [-2000.0, 2000.0, 0.0]];
        world.add_static_mesh(&vertices, vec![[0, 1, 2], [0, 2, 3]]).unwrap();
    }

    fn limb(location: p2_math::Vector, velocity: p2_math::Vector) -> PartParams {
        PartParams {
            shapes: vec![Shape::Capsule([0.0; 3].into(), [40.0, 0.0, 0.0].into(), 5.0)],
            location,
            rotation: [0.0, 0.0, 0.0, 1.0],
            mass: 0.07,
            center_of_mass: [20.0, 0.0, 0.0].into(),
            inertia: [2.0, 0.0, 0.0, 10.0, 0.0, 10.0],
            velocity,
        }
    }

    fn hinge(angles: [f32; 2]) -> JointLimit {
        JointLimit::Hinge(Some(AngularLimit { angles, stiffness: 100.0, damping: 0.0 }))
    }

    fn cone(angles: [f32; 2], twist: Option<f32>) -> JointLimit {
        JointLimit::Cone { swing: Some(AngularLimit { angles, stiffness: 100.0, damping: 1.0 }), twist }
    }

    fn chain(height: f32, limit: JointLimit, velocity: p2_math::Vector) -> RagdollParams {
        let parts = (0..3).map(|i| limb([i as f32 * 40.0, 0.0, height].into(), velocity)).collect();
        let joints = (1..3)
            .map(|i| JointParams {
                child: i,
                parent: i - 1,
                child_anchor: [0.0; 3].into(),
                child_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
                parent_anchor: [40.0, 0.0, 0.0].into(),
                parent_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
                limit,
            })
            .collect();
        RagdollParams {
            parts,
            joints,
            no_collision: vec![[0, 1], [1, 2]],
            linear_damping: 0.2,
            angular_damping: 0.2,
            friction: 0.8,
            restitution: 0.0,
            asleep: false,
        }
    }

    fn swing_between(world: &World, parent: BodyId, child: BodyId) -> f32 {
        let axis = |id: BodyId| {
            let [x, y, z, w] = world.pose(id).unwrap().1;
            Rotation::from_xyzw(x, y, z, w) * Vector::X
        };
        axis(parent).dot(axis(child)).clamp(-1.0, 1.0).acos()
    }

    #[test]
    fn blanket_exclusions_keep_joint_neighbours_and_initial_overlap() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
        params.no_collision.push([2, 0]);
        let ids = world.add_ragdoll(&params);
        assert!(world.hooks.disabled.contains(&body_pair(ids[0].0, ids[1].0)));
        assert!(!world.hooks.disabled.contains(&body_pair(ids[0].0, ids[2].0)));
        params.parts[2].location = params.parts[0].location;
        let folded = world.add_ragdoll(&params);
        assert!(world.hooks.disabled.contains(&body_pair(folded[0].0, folded[2].0)));
    }

    #[test]
    fn separated_parts_stop_at_each_other_even_with_blanket_exclusions() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
        params.no_collision.push([0, 2]);
        params.joints.clear();
        params.parts[2].location = params.parts[0].location;
        params.parts[1].location.y = 100.0;
        let ids = world.add_ragdoll(&params);
        let pair = body_pair(ids[0].0, ids[2].0);
        world.step(crate::STEP);
        assert!(world.hooks.disabled.contains(&pair));
        world.set_pose(ids[2], [80.0, 0.0, 0.0].into(), params.parts[2].rotation);
        world.step(crate::STEP);
        assert!(!world.hooks.disabled.contains(&pair));
        world.set_velocity(ids[2], [-200.0, 0.0, 0.0].into());
        for _ in 0..60 {
            world.step(crate::STEP);
            let gap = world.center_of_mass(ids[2]).unwrap().x - world.center_of_mass(ids[0]).unwrap().x;
            assert!(gap > 48.0, "capsules passed through each other, gap {gap}");
        }
        assert!(world.velocity(ids[0]).unwrap().x < -10.0);
    }

    #[test]
    fn exclusions_are_local_to_each_rig_and_removed_with_it() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
        params.no_collision = vec![[0, 2]];
        let a = world.add_ragdoll(&params);
        let b = world.add_ragdoll(&params);
        let pair = |i: BodyId, j: BodyId| body_pair(i.0, j.0);
        assert!(world.hooks.disabled.contains(&pair(a[0], a[2])));
        assert!(!world.hooks.disabled.contains(&pair(a[0], a[1])));
        assert!(!world.hooks.disabled.contains(&pair(a[0], b[2])));
        world.remove_ragdoll(&a);
        assert_eq!(world.hooks.disabled.len(), 1);
        assert!(world.hooks.disabled.contains(&pair(b[0], b[2])));
    }

    #[test]
    fn a_diagonal_swing_stops_at_the_ellipse_not_the_box_corner() {
        let mut world = World::new([0.0; 3].into());
        let limit = cone([0.5, 0.5], Some(0.1));
        let bodies = world.add_ragdoll(&chain(0.0, limit, [0.0; 3].into()));
        world.set_spin(bodies[2], [0.0, 6.0, 6.0].into());
        let mut widest = 0.0_f32;
        for _ in 0..90 {
            world.step(1.0 / 60.0);
            widest = widest.max(swing_between(&world, bodies[1], bodies[2]));
        }
        let last = swing_between(&world, bodies[1], bodies[2]);
        assert!(widest < 0.65 && last < 0.53, "swung {widest} rad, ended at {last}; the box corner is 0.7");
    }

    fn origin(world: &World, id: BodyId) -> p2_math::Vector {
        world.pose(id).unwrap().0
    }

    #[test]
    fn flung_corpse_lands_on_one_sided_ground() {
        for spin in [200.0_f32, 600.0, 1000.0] {
            let mut world = World::new([0.0, 0.0, -1500.0].into());
            let vertices = [[-4000.0, -4000.0, 0.0], [4000.0, -4000.0, 0.0], [4000.0, 4000.0, 0.0], [-4000.0, 4000.0, 0.0]];
            world.add_static_mesh(&vertices, vec![[0, 1, 2], [0, 2, 3]]).unwrap();
            let cone = cone([1.55, 1.55], Some(0.1));
            let mut params = chain(250.0, cone, [0.0; 3].into());
            params.parts = (0..6)
                .map(|i| {
                    let side = if i % 2 == 0 { spin } else { -spin };
                    let mut part = limb([i as f32 * 40.0, 0.0, 250.0].into(), [side, side * 0.5, -1000.0].into());
                    part.inertia = shapes_inertia(&part.shapes, part.mass).unwrap();
                    part
                })
                .collect();
            params.joints = (1..6)
                .map(|i| JointParams { child: i, parent: i - 1, ..params.joints[0].clone() })
                .collect();
            let bodies = world.add_ragdoll(&params);
            for _ in 0..120 {
                world.step(1.0 / 60.0);
            }
            for &b in &bodies {
                let z = origin(&world, b).z;
                assert!(z > -2.0, "spin {spin}: part at height {z}");
            }
        }
    }

    #[test]
    fn chain_falls_holds_together_and_sleeps() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let cone = cone([0.7, 0.7], Some(0.3));
        let bodies = world.add_ragdoll(&chain(150.0, cone, [0.0; 3].into()));
        let mut slept = None;
        for frame in 0..300 {
            world.step(1.0 / 30.0);
            if slept.is_none() && bodies.iter().all(|&b| world.is_sleeping(b)) {
                slept = Some(frame);
            }
        }
        for pair in bodies.windows(2) {
            let (a, b) = (world.pose(pair[0]).unwrap(), origin(&world, pair[1]));
            let end = rotate(a.1, [40.0, 0.0, 0.0].into());
            let gap = (0..3).map(|i| (a.0[i] + end[i] - b[i]).powi(2)).sum::<f32>().sqrt();
            assert!(gap < 1.0, "joint gap {gap}");
        }
        for &b in &bodies {
            let z = origin(&world, b).z;
            assert!((3.0..12.0).contains(&z), "part at height {z}");
        }
        assert!(slept.is_some_and(|f| f < 240), "slept at frame {slept:?}");
    }

    #[test]
    fn a_removed_body_leaves_its_ragdoll() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let cone = cone([0.7, 0.7], Some(0.3));
        let mut bodies = world.add_ragdoll(&chain(150.0, cone, [0.0; 3].into()));
        let removed = bodies.pop().unwrap();
        world.remove_body(removed);
        assert!(!world.is_ragdoll_part(removed.0));
        assert!(bodies.iter().all(|b| world.is_ragdoll_part(b.0)));
        for b in bodies {
            world.remove_body(b);
        }
        assert!(world.ragdolls.is_empty());
    }

    #[test]
    fn a_resting_corpse_keeps_its_ground_contacts_to_wake_from() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let cone = cone([0.7, 0.7], Some(0.3));
        let bodies = world.add_ragdoll(&chain(30.0, cone, [0.0; 3].into()));
        for _ in 0..600 {
            world.step(1.0 / 60.0);
        }
        assert!(bodies.iter().all(|b| world.dormant.contains(&b.0)), "the chain never came to rest");
        let held = bodies
            .iter()
            .flat_map(|b| world.bodies[b.0].colliders())
            .flat_map(|&c| world.narrow_phase.contact_pairs_with(c))
            .flat_map(|pair| pair.manifolds())
            .map(|manifold| manifold.points.len())
            .sum::<usize>();
        assert!(held > 0, "the resting chain lost the ground contacts it lies on");
    }

    fn midget_shoulders(neck_radius: f32) -> RagdollParams {
        let mass = 0.0647;
        let part = |shapes: Vec<Shape>, location: [f32; 3]| {
            let inertia = shapes_inertia(&shapes, mass).unwrap_or([32.35, 0.0, 0.0, 32.35, 0.0, 32.35]);
            PartParams { shapes, location: location.into(), rotation: [0.0, 0.0, 0.0, 1.0], mass, center_of_mass: [0.0; 3].into(), inertia, velocity: [0.0; 3].into() }
        };
        let arm = |side: f32| Shape::Capsule([0.0; 3].into(), [0.0, side * 11.5, 0.0].into(), 4.0);
        let parts = vec![
            part(vec![Shape::Sphere([0.0; 3].into(), 15.0)], [0.0, 0.0, 100.0]),
            part(vec![Shape::Sphere([0.0; 3].into(), neck_radius)], [0.0, 0.0, 115.3]),
            part(vec![Shape::Sphere([0.0; 3].into(), 7.5)], [0.0, 0.0, 121.6]),
            part(Vec::new(), [0.0, 3.4, 115.3]),
            part(Vec::new(), [0.0, -3.4, 115.3]),
            part(vec![arm(1.0)], [0.0, 13.9, 115.3]),
            part(vec![arm(-1.0)], [0.0, -13.9, 115.3]),
        ];
        let joint = |child: usize, parent: usize, limit: JointLimit| {
            let offset = [0, 1, 2].map(|k| parts[child].location[k] - parts[parent].location[k]);
            JointParams {
                child,
                parent,
                child_anchor: [0.0; 3].into(),
                child_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
                parent_anchor: offset.into(),
                parent_axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()],
                limit,
            }
        };
        let cone = cone([1.4, 0.4], Some(0.1));
        let joints = vec![
            joint(1, 0, hinge([-0.4, 0.4])),
            joint(2, 1, hinge([-0.4, 0.4])),
            joint(3, 1, hinge([-0.1, 0.1])),
            joint(4, 1, hinge([-0.1, 0.1])),
            joint(5, 3, cone),
            joint(6, 4, cone),
        ];
        let no_collision = vec![[0, 1], [0, 2], [1, 2], [1, 3], [1, 4], [3, 5], [4, 6]];
        RagdollParams { parts, joints, no_collision, linear_damping: 0.2, angular_damping: 0.2, friction: 0.8, restitution: 0.0, asleep: false }
    }

    #[test]
    fn a_tiny_part_between_heavy_ones_keeps_its_hinges() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let bodies = world.add_ragdoll(&midget_shoulders(1.7));
        world.set_spin(bodies[2], [0.0, 3.0, 2.0].into());
        let (mut bent, mut fastest) = (0.0_f32, 0.0_f32);
        for _ in 0..240 {
            world.step(1.0 / 60.0);
            for (parent, child) in [(0, 1), (1, 2), (1, 3), (1, 4)] {
                bent = bent.max(swing_between(&world, bodies[parent], bodies[child]));
            }
            fastest = fastest.max(world.bodies.get(bodies[1].0).map_or(0.0, |body| body.angvel().length()));
        }
        assert!(bent < 0.4 && fastest < 30.0, "a hinge's axes came {bent} rad apart, the neck spun at {fastest} rad/s; unheld it was 1.6 rad and 82");
    }

    #[test]
    fn hinge_bends_one_way_within_its_limits() {
        let hinge = hinge([0.0, 0.5]);
        let mut params = chain(500.0, hinge, [0.0; 3].into());
        params.parts.truncate(2);
        params.joints.truncate(1);
        params.linear_damping = 0.0;
        params.angular_damping = 0.0;
        for (spin, expected) in [(4.0, 0.5), (-4.0, 0.0)] {
            let mut world = World::new([0.0; 3].into());
            let bodies = world.add_ragdoll(&params);
            if let Some(body) = world.bodies.get_mut(bodies[1].0) {
                body.set_angvel(Vector::new(spin, 0.0, 0.0), true);
            }
            for _ in 0..30 {
                world.step(1.0 / 30.0);
            }
            let relative = Rotation::from_array(world.pose(bodies[0]).unwrap().1).inverse() * Rotation::from_array(world.pose(bodies[1]).unwrap().1);
            let (axis, angle) = relative.to_axis_angle();
            let signed = if axis.x < 0.0 { -angle } else { angle };
            assert!((signed - expected).abs() < 0.1, "spin {spin}: angle {signed}, expected {expected}");
        }
    }

    #[test]
    fn ragdolls_stack_on_each_other_and_carry_props() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let cone = cone([0.7, 0.7], None);
        let mut low = chain(5.0, cone, [0.0; 3].into());
        for (i, part) in low.parts.iter_mut().enumerate() {
            part.location = [60.0, i as f32 * 40.0 - 60.0, 5.0].into();
            part.rotation = [0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];
        }
        world.add_ragdoll(&low);
        let high = world.add_ragdoll(&chain(60.0, cone, [0.0; 3].into()));
        let prop = world.add_body(&crate::BodyParams {
            shapes: vec![Shape::Box([40.0, 40.0, 5.0].into())],
            location: [60.0, 0.0, 150.0].into(),
            rotation: [0.0, 0.0, 0.0, 1.0],
            mass: 0.1,
            linear_damping: 0.0,
            angular_damping: 0.0,
            friction: 0.8,
            restitution: 0.0,
            bounce: crate::Bounce::Multiplied,
            asleep: false,
            stay_upright: false,
            allow_yaw: false,
            inertia: crate::Inertia::Shape,
            com_offset: p2_math::Vector::ZERO,
        });
        for _ in 0..180 {
            world.step(1.0 / 60.0);
        }
        let middle = world.center_of_mass(high[1]).unwrap()[2];
        assert!(middle > 10.0, "middle part at {middle}");
        let plate = origin(&world, prop)[2];
        assert!(plate > 12.0, "prop at {plate}");
    }

    #[test]
    fn authored_masses_survive_large_joint_ratios() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let bodies = world.add_ragdoll(&uneven_chain(0.0));
        for (id, (mass, _)) in bodies.into_iter().zip(UNEVEN) {
            assert!((world.mass(id).unwrap() - mass).abs() < 1e-6);
        }
    }

    const UNEVEN: [(f32, f32); 4] = [(0.43, 435.0), (0.005, 0.05), (0.43, 435.0), (0.0027, 0.03)];

    fn uneven_chain(height: f32) -> RagdollParams {
        let cone = cone([0.7, 0.7], Some(0.3));
        let mut params = chain(height, cone, [0.0; 3].into());
        params.parts.push(limb([120.0, 0.0, height].into(), [0.0; 3].into()));
        params.no_collision.push([2, 3]);
        params.joints.push(JointParams { child: 3, parent: 2, ..params.joints[0].clone() });
        for (part, (mass, inertia)) in params.parts.iter_mut().zip(UNEVEN) {
            part.mass = mass;
            part.inertia = [inertia, 0.0, 0.0, inertia, 0.0, inertia];
        }
        params
    }

    fn max_gap(world: &World, bodies: &[BodyId]) -> f32 {
        bodies
            .windows(2)
            .map(|pair| {
                let (a, b) = (world.pose(pair[0]).unwrap(), origin(world, pair[1]));
                let end = rotate(a.1, [40.0, 0.0, 0.0].into());
                (0..3).map(|i| (a.0[i] + end[i] - b[i]).powi(2)).sum::<f32>().sqrt()
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn a_moving_ragdoll_has_intermediate_poses_between_solves() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let mut params = chain(0.0, JointLimit::Hinge(None), [120.0, 0.0, 0.0].into());
        params.linear_damping = 0.0;
        let bodies = world.add_ragdoll(&params);
        world.step(crate::STEP);
        let mut last = origin(&world, bodies[0]).x;
        for _ in 0..8 {
            world.step(crate::STEP / 4.0);
            let x = origin(&world, bodies[0]).x;
            assert!((x - last - 0.5).abs() < 0.001, "step from {last} to {x}");
            last = x;
        }
    }

    #[test]
    fn traced_impulses_turn_the_part_without_changing_linear_momentum() {
        let run = |offset| {
            let mut world = World::new(p2_math::Vector::ZERO);
            let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
            params.parts.truncate(1);
            params.joints.clear();
            params.no_collision.clear();
            params.linear_damping = 0.0;
            let ids = world.add_ragdoll(&params);
            let id = ids[0];
            let at = world.center_of_mass(id).unwrap() + p2_math::Vector::new(0.0, offset, 0.0);
            for _ in 0..2 {
                world.set_ragdoll_velocity(&ids, p2_math::Vector::ZERO, false);
                world.queue_ragdoll_impulse(id, [1.0, 0.0, 0.0].into(), Some(at));
            }
            world.step(crate::STEP);
            let (velocity, spin) = world.part_motion(id).unwrap();
            assert!((velocity.x * world.mass(id).unwrap() - 2.0).abs() < 0.001);
            spin.z
        };
        assert!(run(0.0).abs() < 0.001);
        let edge = run(5.0);
        assert!(edge < 0.0);
        assert!((run(-5.0) + edge).abs() < 0.001);
        assert!((run(500.0) - edge).abs() < 0.001);
    }

    #[test]
    fn traced_followup_preserves_launch_until_the_first_solve() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
        params.linear_damping = 0.0;
        let ids = world.add_ragdoll(&params);
        let launch = p2_math::Vector::new(-139.08842, 56.164143, 0.0);
        let followup = p2_math::Vector::new(-20.0, 20.0, -20.0);
        world.set_ragdoll_velocity(&ids, launch, false);
        world.queue_ragdoll_impulse(ids[0], [-50.0, 50.0, 0.0].into(), None);
        world.step(crate::STEP * 0.5);
        world.set_ragdoll_velocity(&ids, followup, true);
        world.queue_ragdoll_impulse(ids[1], [-50.0, 50.0, -50.0].into(), None);
        world.step(crate::STEP * 0.5);
        let momentum = ids.iter().map(|&id| world.velocity(id).unwrap() * world.mass(id).unwrap()).fold(p2_math::Vector::ZERO, |a, b| a + b);
        let expected = launch * 0.21 + p2_math::Vector::new(-100.0, 100.0, -50.0);
        assert!((momentum - expected).size() < 0.01, "{momentum:?}");
        world.set_ragdoll_velocity(&ids, followup, true);
        assert_eq!(world.velocity(ids[0]), Some(followup));
    }

    #[test]
    fn a_second_pellet_changes_base_velocity_without_erasing_the_first_impulse() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let mut params = uneven_chain(0.0);
        params.linear_damping = 0.0;
        let bodies = world.add_ragdoll(&params);
        let x = |v| p2_math::Vector::new(v, 0.0, 0.0);
        world.set_ragdoll_velocity(&bodies, x(150.0), false);
        world.queue_ragdoll_impulse(bodies[0], x(50.0), None);
        assert!(!world.step_into(crate::STEP * 0.5, &mut Vec::new()));
        world.set_ragdoll_velocity(&bodies, x(20.0), false);
        world.queue_ragdoll_impulse(bodies[1], x(25.0), None);
        world.queue_ragdoll_impulse(bodies[1], x(25.0), None);
        let expected = 20.0 * UNEVEN.iter().map(|p| p.0).sum::<f32>() + 100.0;
        let momentum = |w: &World| bodies.iter().map(|&id| w.part_motion(id).unwrap().0.x * w.mass(id).unwrap()).sum::<f32>();
        assert!((momentum(&world) - expected).abs() < 0.01);
        for dt in [crate::STEP * 0.5, crate::STEP] {
            world.step(dt);
            assert!((momentum(&world) - expected).abs() < 0.01, "momentum {}", momentum(&world));
        }
    }

    #[test]
    fn a_light_limb_shares_the_same_impulse_at_high_frame_rates() {
        let run = |frames| {
            let mut world = World::new(p2_math::Vector::ZERO);
            let bodies = world.add_ragdoll(&uneven_chain(0.0));
            world.queue_ragdoll_impulse(bodies[1], [0.0, 50.0, 0.0].into(), None);
            let mut steps = 0;
            for _ in 0..frames {
                if world.step_into(crate::STEP / frames as f32, &mut Vec::new()) {
                    steps += 1;
                    for &id in &bodies {
                        world.limit_speed(id, 1000.0);
                    }
                }
            }
            assert_eq!(steps, 1);
            bodies.iter().map(|&id| world.velocity(id).unwrap().y * world.mass(id).unwrap()).sum::<f32>()
        };
        let momentum = run(1);
        assert!(momentum > 49.0, "delivered {momentum}");
        for frames in [2, 4] {
            assert_eq!(run(frames), momentum);
        }
    }

    #[test]
    fn a_script_impulse_wakes_once_and_only_accelerates_the_selected_part() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let bodies = world.add_ragdoll(&uneven_chain(0.0));
        for &id in &bodies {
            world.sleep(id);
        }
        let velocity = p2_math::Vector::new(6.0, 0.0, 0.0);
        world.set_ragdoll_velocity(&bodies, velocity, false);
        assert_eq!(world.part_motion(bodies[1]), Some((velocity, p2_math::Vector::ZERO)));
        world.queue_ragdoll_impulse(bodies[1], [1.0, 0.0, 0.0].into(), None);
        assert_eq!(world.wakes, 1);
        for (i, &id) in bodies.iter().enumerate() {
            let expected = if i == 1 { velocity.x + 1.0 / UNEVEN[i].0 } else { velocity.x };
            assert!((world.part_motion(id).unwrap().0.x - expected).abs() < 0.001);
            assert_eq!(world.bodies[id.0].angvel(), Vector::ZERO);
        }
    }

    #[test]
    fn off_diagonal_inertia_keeps_the_authored_principal_frame() {
        let mut params = chain(0.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
        params.parts[0].inertia = [24.0, 2.0, 0.0, 32.0, 0.0, 40.0];
        let tensor = mass_properties(&params)[0].reconstruct_inertia_matrix();
        assert!((tensor - crate::bodies::symmetric_matrix(params.parts[0].inertia)).to_cols_array().iter().all(|v| v.abs() < 0.001));
    }

    #[test]
    fn impulse_on_a_new_ragdoll_changes_its_velocity_at_once() {
        let mut world = World::new([0.0; 3].into());
        let bodies = world.add_ragdoll(&uneven_chain(0.0));
        world.apply_impulse(bodies[0], [0.0, 43.0, 0.0].into(), None);
        let v = world.velocity(bodies[0]).unwrap();
        let expected = 43.0 / world.mass(bodies[0]).unwrap();
        assert!((v[1] - expected).abs() < 0.1, "velocity {v:?}, expected {expected}");
    }

    #[test]
    fn light_part_impulse_keeps_joints_together() {
        let mut world = World::new([0.0; 3].into());
        let bodies = world.add_ragdoll(&uneven_chain(0.0));
        world.apply_impulse(bodies[1], [0.0, 50.0, 0.0].into(), None);
        let mut gap = 0.0f32;
        for _ in 0..60 {
            world.step(1.0 / 60.0);
            gap = gap.max(max_gap(&world, &bodies));
            for &b in &bodies {
                world.limit_speed(b, 1000.0);
            }
        }
        let momentum: f32 = bodies.iter().map(|&b| world.velocity(b).unwrap()[1] * world.mass(b).unwrap()).sum();
        assert!(gap < 4.0, "joint gap {gap}");
        assert!((momentum - 50.0 * (-0.2f32).exp()).abs() < 1.0, "momentum {momentum}");
    }

    #[test]
    fn uneven_chain_falls_at_gravity_and_rests_together() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let mut params = uneven_chain(300.0);
        params.linear_damping = 0.0;
        let bodies = world.add_ragdoll(&params);
        for _ in 0..31 {
            world.step(1.0 / 60.0);
        }
        let drop = 300.0 - origin(&world, bodies[0])[2];
        assert!((drop - 118.75).abs() < 3.0, "fell {drop}");
        let mut gap = 0.0f32;
        for _ in 0..240 {
            world.step(1.0 / 60.0);
            gap = gap.max(max_gap(&world, &bodies));
            for &b in &bodies {
                world.limit_speed(b, 1000.0);
            }
        }
        assert!(gap < 8.0, "joint gap {gap}");
        for &b in &bodies {
            let z = origin(&world, b)[2];
            assert!((3.0..12.0).contains(&z), "part at height {z}");
        }
    }

    #[test]
    fn material_updates_reach_all_ragdoll_parts_without_waking_them() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let mut params = chain(20.0, JointLimit::Hinge(None), p2_math::Vector::ZERO);
        params.asleep = true;
        params.restitution = 0.25;
        let parts = world.add_ragdoll(&params);
        for (friction, restitution) in [(0.8, 0.25), (0.3, 0.6)] {
            if friction != params.friction {
                world.set_ragdoll_material(&parts, friction, restitution);
            }
            for &id in &parts {
                assert!(world.is_sleeping(id));
                for &handle in world.bodies[id.0].colliders() {
                    let c = &world.colliders[handle];
                    assert_eq!((c.friction(), c.restitution()), (friction, restitution));
                }
            }
        }
    }

    #[test]
    fn a_disabled_ragdoll_holds_still_without_collision_until_a_wake() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let cone = cone([0.7, 0.7], Some(0.3));
        let disabled = world.add_ragdoll(&chain(14.0, cone, [0.0; 3].into()));
        world.disable_ragdoll(&disabled);
        let held: Vec<p2_math::Vector> = disabled.iter().map(|&b| origin(&world, b)).collect();
        let falling = world.add_ragdoll(&chain(60.0, cone, [0.0; 3].into()));
        for _ in 0..90 {
            world.step(1.0 / 30.0);
        }
        for &b in &falling {
            let z = origin(&world, b).z;
            assert!(z < 12.0, "part at height {z} landed on the disabled ragdoll");
        }
        world.wake_ragdoll(&falling);
        world.step(1.0 / 30.0);
        assert!(disabled.iter().all(|&b| world.is_sleeping(b)));
        assert_eq!(disabled.iter().map(|&b| origin(&world, b)).collect::<Vec<_>>(), held);
        world.wake_ragdoll(&disabled);
        assert!(disabled.iter().all(|&b| !world.is_sleeping(b)));
    }

    fn rotate(q: [f32; 4], v: p2_math::Vector) -> p2_math::Vector {
        (Rotation::from_array(q) * Vector::from_array(v.into())).to_array().into()
    }

    fn slab(world: &mut World, thickness: f32) {
        const CELL: f32 = 64.0;
        const SIDE: u32 = 41;
        let half = (SIDE - 1) as f32 * CELL / 2.0;
        let grid = move |z: f32| (0..SIDE * SIDE).map(move |k| [(k % SIDE) as f32 * CELL - half, (k / SIDE) as f32 * CELL - half, z]);
        let vertices: Vec<[f32; 3]> = grid(0.0).chain(grid(-thickness)).collect();
        let under = SIDE * SIDE;
        let mut triangles = Vec::new();
        for j in 0..SIDE - 1 {
            for i in 0..SIDE - 1 {
                let [a, b, c, d] = [j * SIDE + i, j * SIDE + i + 1, (j + 1) * SIDE + i + 1, (j + 1) * SIDE + i];
                triangles.extend([[a, b, c], [a, c, d], [under + a, under + c, under + b], [under + a, under + d, under + c]]);
            }
        }
        world.add_static_mesh(&vertices, triangles).unwrap();
    }

    fn lowest_on_a_one_unit_slab(speed: f32) -> f32 {
        let cone = cone([0.7, 0.7], Some(0.3));
        let mut world = World::new([0.0, 0.0, -950.0].into());
        slab(&mut world, 1.0);
        let bodies = world.add_ragdoll(&chain(100.0, cone, [0.0, 0.0, -speed].into()));
        for _ in 0..300 {
            world.step(1.0 / 60.0);
        }
        bodies
            .iter()
            .flat_map(|&b| {
                let (location, rotation) = world.pose(b).unwrap();
                [[0.0; 3], [40.0, 0.0, 0.0]].map(|end| location.z + rotate(rotation, end.into()).z)
            })
            .fold(f32::MAX, f32::min)
    }

    #[test]
    fn a_corpse_started_under_a_slope_is_lifted_onto_it() {
        let rise = 15f32.to_radians().tan();
        let mut world = World::new([0.0, 0.0, -1500.0].into());
        let vertices = [-2000.0f32, 2000.0].map(|x| [[x, -2000.0, x * rise], [x, 2000.0, x * rise]]);
        world.add_static_mesh(&[vertices[0][0], vertices[1][0], vertices[1][1], vertices[0][1]], vec![[0, 1, 2], [0, 2, 3]]).unwrap();
        let cone = cone([0.7, 0.7], Some(0.3));
        let bodies = world.add_ragdoll(&chain(10.0, cone, [0.0; 3].into()));
        for &b in &bodies {
            let (location, rotation) = world.pose(b).unwrap();
            for end in [[0.0; 3], [40.0, 0.0, 0.0]] {
                let p = location + rotate(rotation, end.into());
                assert!(p.z >= p.x * rise, "an axis end starts {} under the slope", p.x * rise - p.z);
            }
        }
    }

    #[test]
    fn light_limbs_dropped_on_a_one_unit_slab_stay_on_top() {
        let lowest = lowest_on_a_one_unit_slab(0.0);
        assert!(lowest >= 0.0, "an axis end rests {lowest} under the top face");
    }

    #[test]
    fn light_limbs_thrown_onto_a_one_unit_slab_stay_on_top() {
        for speed in [600.0, 1200.0] {
            let lowest = lowest_on_a_one_unit_slab(speed);
            assert!(lowest >= 0.0, "thrown at {speed}: an axis end rests {lowest} under the top face");
        }
    }
}
