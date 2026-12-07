//! As Karma, a shape behind a level triangle is pushed to its front; Rapier alone would push it further in.

use rapier3d::prelude::*;

pub(crate) const ONE_SIDED: u128 = 1;
const SAME_FACE: Real = 0.99;
const KARMA_SLOP: Real = 0.75;
/// Ours applies Karma's push depth limit to capsules (ragdoll limbs) only; boxes and hulls keep the whole depth.
const KARMA_PUSH_DEPTH: Real = 5.0;
const KARMA_ROW_COMPLIANCE: Real = 0.001 + 0.005 / crate::STEP;
const SOFT_STOP: Real = 1.0 / (2.0 * crate::KARMA_CONTACT.damping_ratio * std::f32::consts::TAU * crate::KARMA_CONTACT.natural_frequency);
/// Slower impacts are settling corpses, which a rigid stop between soft pushes would set trembling.
const IMPACT_SPEED: Real = 150.0;

fn axis(collider: &Collider) -> ([Vector; 2], Option<f32>) {
    let pose = collider.position();
    if let Some(capsule) = collider.shape().as_capsule() {
        return ([pose.transform_point(capsule.segment.a), pose.transform_point(capsule.segment.b)], Some(capsule.radius));
    }
    let centre = collider.compute_aabb().center();
    ([centre; 2], collider.shape().as_ball().map(|ball| ball.radius))
}

fn over_triangle(point: Vector, [a, b, c]: [Vector; 3], front: Vector) -> bool {
    [(a, b), (b, c), (c, a)].into_iter().all(|(from, to)| (to - from).cross(point - from).dot(front) >= 0.0)
}

/// Karma's level contact has one stiffness for every body, while Rapier's scales with the effective mass.
fn inverse_effective_mass(props: &RigidBodyMassProps, point: Vector, normal: Vector) -> Real {
    let lever = (point - props.world_com).cross(normal);
    (props.effective_inv_mass * normal).dot(normal) + lever.dot(props.effective_world_inv_inertia * lever)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum FaceRule {
    Keep,
    InFront { normal: Vector },
    Drop,
    Front { normal: Vector, dist: Real },
}

fn face_rule(level: &Collider, mesh: &TriMesh, part: &Collider, triangle: u32, normal: Vector, outward: Real) -> FaceRule {
    let triangle = mesh.triangle(triangle);
    let corners = [triangle.a, triangle.b, triangle.c].map(|corner| level.position().transform_point(corner));
    let Some(front) = (corners[1] - corners[0]).cross(corners[2] - corners[0]).try_normalize() else { return FaceRule::Keep };
    let (ends, radius) = axis(part);
    let heights = ends.map(|end| front.dot(end - corners[0]));
    let (low, high) = (heights[0].min(heights[1]), heights[0].max(heights[1]));
    if low >= 0.0 {
        return FaceRule::InFront { normal: front * outward };
    }
    let reach = radius.or_else(|| part.shape().as_support_map().map(|shape| front.dot(ends[0] - shape.support_point(part.position(), -front))));
    let Some(radius) = reach.filter(|&radius| high >= -radius) else { return FaceRule::Drop };
    let nearest = if heights[0] * heights[1] < 0.0 {
        ends[0] + (ends[1] - ends[0]) * (heights[0] / (heights[0] - heights[1]))
    } else if heights[0].abs() < heights[1].abs() {
        ends[0]
    } else {
        ends[1]
    };
    let over = |point: Vector| over_triangle(point - front * front.dot(point - corners[0]), corners, front);
    if over(nearest) || over(ends[0]) || over(ends[1]) {
        FaceRule::Front { normal: front * outward, dist: low - radius }
    } else if normal.dot(front) * outward < 0.0 {
        FaceRule::Drop
    } else {
        FaceRule::Keep
    }
}

/// Rapier merges same-normal manifolds, mixing a slab's top and underside: each point is judged by its triangle.
pub(crate) fn push_to_front(context: &mut ContactModificationContext) {
    let ModifiableContacts::Rigid(contacts) = &mut context.contacts else { return };
    let (Some(first), Some(second)) = (context.colliders.get(context.collider1), context.colliders.get(context.collider2)) else { return };
    let (level, part, outward, body) = if first.user_data == ONE_SIDED {
        (first, second, 1.0, context.rigid_body2)
    } else if second.user_data == ONE_SIDED {
        (second, first, -1.0, context.rigid_body1)
    } else {
        return;
    };
    let Some(mesh) = level.shape().as_trimesh() else { return };
    let normal = *contacts.normal;
    let rule = |contact: &SolverContact| {
        let on_level = if outward > 0.0 { contact.anchor1 } else { contact.anchor2 };
        let (projection, _) = mesh.project_local_point_and_get_feature(level.position().inverse_transform_point(on_level));
        face_rule(level, mesh, part, projection.subshape, normal, outward)
    };
    let in_front = contacts.solver_contacts.iter().find_map(|contact| match rule(contact) {
        FaceRule::InFront { normal: face } => Some(face),
        _ => None,
    });
    let nearest_side = contacts
        .solver_contacts
        .iter()
        .filter_map(|contact| match rule(contact) {
            FaceRule::Front { normal: face, dist } => Some((face, dist)),
            _ => None,
        })
        .max_by(|a, b| a.1.total_cmp(&b.1));
    match (in_front, nearest_side) {
        (Some(side), _) => contacts.solver_contacts.retain(|contact| match rule(contact) {
            FaceRule::Drop => false,
            FaceRule::Front { normal: face, .. } => face.dot(side) > 0.0,
            FaceRule::Keep | FaceRule::InFront { .. } => true,
        }),
        (None, None) => contacts.solver_contacts.retain(|contact| rule(contact) != FaceRule::Drop),
        (None, Some((pushed, _))) => {
            contacts.solver_contacts.retain_mut(|contact| match rule(contact) {
                FaceRule::Front { normal: face, dist } if face.dot(pushed) > SAME_FACE => {
                    contact.dist = dist;
                    true
                }
                FaceRule::Keep => normal.dot(pushed) > SAME_FACE,
                _ => false,
            });
            *contacts.normal = pushed;
        }
    }
    let Some(body) = body.and_then(|handle| context.bodies.get(handle)).filter(|body| body.is_dynamic()) else { return };
    let deepest = if part.shape().as_capsule().is_some() { body.linvel().length() * crate::STEP + KARMA_PUSH_DEPTH } else { Real::MAX };
    let normal = *contacts.normal;
    for contact in contacts.solver_contacts.iter_mut() {
        let point = (contact.anchor1 + contact.anchor2) * 0.5;
        let inverse_mass = inverse_effective_mass(body.mass_properties(), point, normal);
        if contact.dist < -KARMA_SLOP {
            contact.dist = -(-contact.dist - KARMA_SLOP).min(deepest) * inverse_mass - KARMA_SLOP;
        }
        let approach = -body.velocity_at_point(point).dot(normal * outward);
        let travel = approach * crate::STEP * KARMA_ROW_COMPLIANCE / inverse_mass;
        if approach > IMPACT_SPEED && travel < approach * SOFT_STOP && contact.dist < travel {
            contact.dist = travel;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tenth_of_the_mass_takes_ten_times_the_depth() {
        let depth = |mass: Real| {
            let mut props = RigidBodyMassProps::from(MassProperties::new(Vector::ZERO, mass, Vector::splat(10.0 * mass)));
            props.update_world_mass_properties(RigidBodyType::Dynamic, &Pose::IDENTITY);
            -0.5 * inverse_effective_mass(&props, Vector::new(0.0, 0.0, -5.0), Vector::Z)
        };
        let (light, heavy) = (depth(0.1), depth(1.0));
        assert!((heavy + 0.5).abs() < 1e-5 && (light - 10.0 * heavy).abs() < 1e-4, "0.1 takes {light}, 1 takes {heavy}");
    }
}
