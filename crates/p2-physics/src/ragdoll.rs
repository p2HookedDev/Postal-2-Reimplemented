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
    pub inertia: p2_math::Vector,
    pub velocity: p2_math::Vector,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JointLimit {
    Hinge(Option<[f32; 2]>),
    Cone { swing: Option<[f32; 2]>, twist: Option<f32> },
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
const SLEEP_TIME: f32 = 1.0;
const MASS_RATIO: [f32; 2] = [0.8, 1.2];
const LIMIT_HZ: f32 = 15.0;
const LIMIT_DAMPING: f32 = 5.0;
const CONE_HOLD: f32 = 0.3;
const CONE_RESTING: f32 = 1.0;

/// A mid-rest one-step freeze makes a limb held only while frozen slide at once, not on a later wake.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rest {
    Settling,
    Frozen,
    Woken,
}

pub(crate) struct Resting {
    parts: Vec<RigidBodyHandle>,
    marks: Vec<Pose>,
    steps: u32,
    rest: Rest,
}

/// Rapier limits swing per axis, a box reaching about 1.4 times past Karma's elliptical cone.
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

fn stabilize(parts: &[PartParams], joints: &[JointParams]) -> Vec<(f32, p2_math::Vector)> {
    let n = parts.len();
    let mut parent = vec![None; n];
    for joint in joints.iter().filter(|j| j.child < n && j.parent < n) {
        parent[joint.child].get_or_insert(joint.parent);
    }
    let walks: Vec<(usize, f32)> = (0..n)
        .map(|mut i| {
            let (mut depth, mut ratio) = (0, 1.0);
            while let Some(p) = parent[i].filter(|_| depth < n) {
                let own = parts[i].mass / parts[p].mass;
                ratio *= if own.is_nan() { 1.0 } else { own.clamp(MASS_RATIO[0], MASS_RATIO[1]) };
                (i, depth) = (p, depth + 1);
            }
            (i, ratio)
        })
        .collect();
    let (mut total, mut ratios) = (vec![0.0; n], vec![0.0; n]);
    for (part, &(root, ratio)) in parts.iter().zip(&walks) {
        total[root] += part.mass;
        ratios[root] += ratio;
    }
    let mut evened: Vec<(f32, p2_math::Vector)> = parts
        .iter()
        .zip(&walks)
        .map(|(part, &(root, ratio))| {
            let mass = ratio * total[root] / ratios[root];
            let scale = mass / part.mass;
            let scale = if scale.is_finite() { scale } else { 1.0 };
            (mass, part.inertia * scale)
        })
        .collect();
    let largest = |inertia: p2_math::Vector| inertia.x.max(inertia.y).max(inertia.z);
    let mut least = vec![0.0_f32; n];
    for joint in joints.iter().filter(|j| j.child < n && j.parent < n) {
        least[joint.child] = least[joint.child].max(largest(evened[joint.parent].1) / INERTIA_RATIO);
        least[joint.parent] = least[joint.parent].max(largest(evened[joint.child].1) / INERTIA_RATIO);
    }
    for ((_, inertia), least) in evened.iter_mut().zip(least) {
        *inertia = inertia.map(|axis| axis.max(least));
    }
    evened
}

pub fn shapes_inertia(shapes: &[Shape], mass: f32) -> Option<p2_math::Vector> {
    let props = shapes.iter().filter_map(collider).map(|builder| builder.build().mass_properties()).reduce(|a, b| a + b)?;
    let scale = mass / props.mass();
    let mean = props.principal_inertia().element_sum() * scale / 3.0;
    scale.is_finite().then(|| [mean; 3].into())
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
            let (speed, wanted) = (spin.dot(axis), if spin.length() > CONE_RESTING { -CONE_HOLD * excess / dt } else { 0.0 });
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

    /// Lift so no part's axis starts behind a level face or in a blocking static: thin floors let parts through.
    fn spawn_lift(&self, parts: &[PartParams]) -> f32 {
        let top = parts.iter().map(|part| part.location.z).fold(f32::MIN, f32::max);
        let ends = parts.iter().flat_map(|part| {
            let turn = Rotation::from_array(part.rotation);
            part.shapes.iter().flat_map(move |shape| match shape {
                Shape::Capsule(a, b, _) => vec![*a, *b],
                Shape::Sphere(centre, _) => vec![*centre],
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
        let lifted;
        let params = if lift > 0.0 {
            let parts = params.parts.iter().map(|part| PartParams { location: part.location + p2_math::Vector::new(0.0, 0.0, lift + SPAWN_CLEARANCE), ..part.clone() }).collect();
            lifted = RagdollParams { parts, ..params.clone() };
            &lifted
        } else {
            params
        };
        let masses = stabilize(&params.parts, &params.joints);
        let mut activation = RigidBodyActivation::active();
        activation.normalized_linear_threshold = SLEEP_SPEED / self.parameters.length_unit;
        activation.angular_threshold = SLEEP_ANGULAR_SPEED;
        activation.time_until_sleep = SLEEP_TIME;
        let bodies: Vec<BodyId> = params.parts.iter().zip(masses).map(|(part, (mass, inertia))| self.ragdoll_body(part, mass, inertia, params, activation)).collect();
        for joint in &params.joints {
            self.ragdoll_joint(joint, &bodies);
        }
        self.filter_self_collision(&params.joints, &bodies);
        if params.asleep {
            for id in &bodies {
                if let Some(body) = self.bodies.get_mut(id.0) {
                    body.sleep();
                }
            }
        }
        self.ragdolls.push(Resting { parts: bodies.iter().map(|id| id.0).collect(), marks: Vec::new(), steps: 0, rest: Rest::Settling });
        bodies
    }

    pub(crate) fn settle_ragdolls(&mut self) {
        let (mut frozen, mut woken) = (Vec::new(), Vec::new());
        for ragdoll in &mut self.ragdolls {
            if ragdoll.rest == Rest::Frozen {
                ragdoll.rest = Rest::Woken;
                woken.extend(&ragdoll.parts);
                continue;
            }
            let awake = |&part: &RigidBodyHandle| self.bodies.get(part).filter(|body| body.is_dynamic() && !body.is_sleeping()).map(|body| *body.position());
            let Some(poses) = ragdoll.parts.iter().map(awake).collect::<Option<Vec<Pose>>>() else {
                ragdoll.marks.clear();
                ragdoll.rest = Rest::Settling;
                continue;
            };
            let moved = ragdoll.marks.iter().zip(&poses).any(|(mark, pose)| mark.translation.distance(pose.translation) > REST_REACH);
            let turned = ragdoll.marks.iter().zip(&poses).any(|(mark, pose)| mark.rotation.angle_between(pose.rotation) > REST_TURN);
            if ragdoll.marks.len() != poses.len() || moved || turned {
                self.rest_broken[0] += u32::from(moved);
                self.rest_broken[1] += u32::from(turned && !moved);
                (ragdoll.marks, ragdoll.steps, ragdoll.rest) = (poses, 0, Rest::Settling);
            } else {
                ragdoll.steps += 1;
                match ragdoll.rest {
                    Rest::Settling if ragdoll.steps >= REST_STEPS / 2 => {
                        frozen.extend(&ragdoll.parts);
                        ragdoll.rest = Rest::Frozen;
                    }
                    Rest::Woken if ragdoll.steps >= REST_STEPS => frozen.extend(&ragdoll.parts),
                    _ => {}
                }
            }
        }
        for handle in frozen {
            self.sleep(BodyId(handle));
        }
        for handle in woken {
            if self.dormant.contains(&handle) && !self.out_of_collision(handle) {
                self.wake_body(handle);
            }
        }
    }

    pub(crate) fn forget_ragdoll_part(&mut self, handle: RigidBodyHandle) {
        for ragdoll in &mut self.ragdolls {
            ragdoll.parts.retain(|&part| part != handle);
        }
        self.ragdolls.retain(|ragdoll| !ragdoll.parts.is_empty());
    }

    pub(crate) fn is_ragdoll_part(&self, handle: RigidBodyHandle) -> bool {
        self.ragdolls.iter().any(|ragdoll| ragdoll.parts.contains(&handle))
    }

    pub(crate) fn dormant_pile(&self, handle: RigidBodyHandle) -> Vec<RigidBodyHandle> {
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

    fn ragdoll_body(&mut self, part: &PartParams, mass: f32, inertia: p2_math::Vector, params: &RagdollParams, activation: RigidBodyActivation) -> BodyId {
        let mass = MassProperties::new(to_rapier(part.center_of_mass), mass, to_rapier(inertia));
        let body = RigidBodyBuilder::dynamic()
            .pose(pose(part.location, part.rotation))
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
        let build = |axes: JointAxesMask| GenericJointBuilder::new(axes).local_frame1(parent_frame).local_frame2(child_frame).contacts_enabled(false);
        let locked = match joint.limit {
            JointLimit::Hinge(_) => JointAxesMask::LIN_AXES | JointAxesMask::ANG_Y | JointAxesMask::ANG_Z,
            JointLimit::Cone { .. } => JointAxesMask::LIN_AXES,
        };
        self.impulse_joints.insert(parent.0, child.0, build(locked).build(), true);
        if let JointLimit::Cone { swing: Some(half_angles), .. } = joint.limit
            && half_angles.iter().all(|&a| a > 0.0)
        {
            self.cones.push(Cone { parent: parent.0, child: child.0, parent_frame: parent_frame.rotation, child_frame: child_frame.rotation, half_angles });
        }
        let limits = match joint.limit {
            JointLimit::Hinge(None) | JointLimit::Cone { swing: None, twist: None } => None,
            JointLimit::Hinge(Some(limits)) => Some(build(JointAxesMask::empty()).limits(JointAxis::AngX, limits)),
            JointLimit::Cone { swing, twist } => {
                let mut cone = build(JointAxesMask::empty());
                if let Some([y, z]) = swing {
                    cone = cone.limits(JointAxis::AngY, [-y, y]).limits(JointAxis::AngZ, [-z, z]);
                }
                if let Some(twist) = twist {
                    cone = cone.limits(JointAxis::AngX, [-twist, twist]);
                }
                Some(cone)
            }
        };
        if let Some(limits) = limits {
            self.impulse_joints.insert(parent.0, child.0, limits.softness(SpringCoefficients::new(LIMIT_HZ, LIMIT_DAMPING)).build(), true);
        }
    }

    fn filter_self_collision(&mut self, joints: &[JointParams], bodies: &[BodyId]) {
        let n = bodies.len();
        let mut jointed = vec![false; n * n];
        for joint in joints {
            if joint.child < n && joint.parent < n {
                jointed[joint.child * n + joint.parent] = true;
                jointed[joint.parent * n + joint.child] = true;
            }
        }
        let two_hops = |i: usize, j: usize| (0..n).any(|k| jointed[i * n + k] && jointed[k * n + j]);
        for (i, a) in bodies.iter().enumerate() {
            for (j, b) in bodies.iter().enumerate().skip(i + 1) {
                if jointed[i * n + j] || (two_hops(i, j) && self.overlapping(*a, *b)) {
                    self.hooks.disabled.insert(body_pair(a.0, b.0));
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

    /// Wakes nothing, as Karma: a disabled part keeps the velocity for its next wake.
    pub fn set_ragdoll_velocity(&mut self, bodies: &[BodyId], velocity: p2_math::Vector) {
        for &id in bodies {
            if self.dormant.contains(&id.0) {
                self.held.entry(id.0).or_default().0 = to_rapier(velocity);
            } else if let Some(body) = self.bodies.get_mut(id.0) {
                body.set_linvel(to_rapier(velocity), false);
            }
        }
    }

    /// As retail, parts leave collision, so no contact or waking neighbour enables them; a script wake still does.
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

    fn overlapping(&self, a: BodyId, b: BodyId) -> bool {
        let colliders = |id: BodyId| self.bodies.get(id.0).map_or(&[][..], RigidBody::colliders);
        let (first, second) = (colliders(a), colliders(b));
        first.iter().filter_map(|&h| self.colliders.get(h)).any(|c1| {
            second.iter().filter_map(|&h| self.colliders.get(h)).any(|c2| {
                rapier3d::parry::query::intersection_test(c1.position(), c1.shape(), c2.position(), c2.shape())
                    .is_ok_and(|hit| hit.intersecting)
            })
        })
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
        for axis in <[f32; 3]>::from(inertia) {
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
            inertia: [2.0, 10.0, 10.0].into(),
            velocity,
        }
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
    fn a_diagonal_swing_stops_at_the_ellipse_not_the_box_corner() {
        let mut world = World::new([0.0; 3].into());
        let limit = JointLimit::Cone { swing: Some([0.5, 0.5]), twist: Some(0.1) };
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
            let cone = JointLimit::Cone { swing: Some([1.55, 1.55]), twist: Some(0.1) };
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
        let cone = JointLimit::Cone { swing: Some([0.7, 0.7]), twist: Some(0.3) };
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
        let cone = JointLimit::Cone { swing: Some([0.7, 0.7]), twist: Some(0.3) };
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
        let cone = JointLimit::Cone { swing: Some([0.7, 0.7]), twist: Some(0.3) };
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
            let inertia = shapes_inertia(&shapes, mass).unwrap_or([32.35; 3].into());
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
        let cone = JointLimit::Cone { swing: Some([1.4, 0.4]), twist: Some(0.1) };
        let joints = vec![
            joint(1, 0, JointLimit::Hinge(Some([-0.4, 0.4]))),
            joint(2, 1, JointLimit::Hinge(Some([-0.4, 0.4]))),
            joint(3, 1, JointLimit::Hinge(Some([-0.1, 0.1]))),
            joint(4, 1, JointLimit::Hinge(Some([-0.1, 0.1]))),
            joint(5, 3, cone),
            joint(6, 4, cone),
        ];
        RagdollParams { parts, joints, linear_damping: 0.2, angular_damping: 0.2, friction: 0.8, restitution: 0.0, asleep: false }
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
        let hinge = JointLimit::Hinge(Some([0.0, 0.5]));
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
        let cone = JointLimit::Cone { swing: Some([0.7, 0.7]), twist: None };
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
    fn stabilize_evens_masses_and_keeps_the_total() {
        let params = uneven_chain(0.0);
        let stable = stabilize(&params.parts, &params.joints);
        let total: f32 = stable.iter().map(|s| s.0).sum();
        assert!((total - UNEVEN.iter().map(|u| u.0).sum::<f32>()).abs() < 1e-5, "total {total}");
        for joint in &params.joints {
            let ratio = stable[joint.child].0 / stable[joint.parent].0;
            assert!((0.8 - 1e-5..=1.2 + 1e-5).contains(&ratio), "ratio {ratio}");
        }
    }

    const UNEVEN: [(f32, f32); 4] = [(0.43, 435.0), (0.005, 0.05), (0.43, 435.0), (0.0027, 0.03)];

    fn uneven_chain(height: f32) -> RagdollParams {
        let cone = JointLimit::Cone { swing: Some([0.7, 0.7]), twist: Some(0.3) };
        let mut params = chain(height, cone, [0.0; 3].into());
        params.parts.push(limb([120.0, 0.0, height].into(), [0.0; 3].into()));
        params.joints.push(JointParams { child: 3, parent: 2, ..params.joints[0].clone() });
        for (part, (mass, inertia)) in params.parts.iter_mut().zip(UNEVEN) {
            part.mass = mass;
            part.inertia = [inertia; 3].into();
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
    fn a_disabled_ragdoll_holds_still_without_collision_until_a_wake() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let cone = JointLimit::Cone { swing: Some([0.7, 0.7]), twist: Some(0.3) };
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
        let cone = JointLimit::Cone { swing: Some([0.7, 0.7]), twist: Some(0.3) };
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
        let cone = JointLimit::Cone { swing: Some([0.7, 0.7]), twist: Some(0.3) };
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
