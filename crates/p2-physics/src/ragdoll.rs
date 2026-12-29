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
#[path = "../../p2-tests/unit/p2-physics/ragdoll.rs"]
mod tests;
