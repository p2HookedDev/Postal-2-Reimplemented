use bevy::camera::primitives::Aabb;
use bevy::math::Vec3;
use bevy::mesh::Mesh;

use super::sprites::grid_place;
use crate::effects::particle_frame::OCCLUSION_MARGIN;
use super::{ActorDraw, EmitterMesh, MeshWrites};

/// Keeps the sort centre common to all the actor's translucent draws.
pub fn pad_bounds(mesh: &mut Mesh, min: Vec3, max: Vec3) {
    mesh.final_aabb = Some(bevy::shape::Aabb3d { min: min.into(), max: max.into() });
}

pub(crate) fn occlusion_aabb(min: Vec3, max: Vec3) -> Aabb {
    Aabb::from_min_max(min - Vec3::splat(OCCLUSION_MARGIN), max + Vec3::splat(OCCLUSION_MARGIN))
}

pub(super) fn apply_bounds(writes: &mut MeshWrites, actor: &mut ActorDraw, previous: Option<(Vec3, Vec3)>, newly_shown: bool) {
    let changed = newly_shown || previous != actor.drawn_bounds;
    if let Some((min, max)) = actor.drawn_bounds {
        for draw in &mut actor.emitters {
            let Some(EmitterMesh { entity, mesh, shown: true, written, .. }) = &mut draw.mesh else { continue };
            if draw.grid.is_some() {
                if changed {
                    let (transform, bounds) = grid_place(min, max);
                    if !newly_shown && previous.is_some_and(|(lo, hi)| (lo + hi) / 2.0 == transform.translation) {
                        writes.commands.entity(*entity).insert(bounds);
                    } else {
                        writes.commands.entity(*entity).insert((transform, bounds));
                    }
                }
                continue;
            }
            if !std::mem::take(written) && !changed {
                continue;
            }
            if let Some(mut mesh) = writes.meshes.get_mut(&*mesh) {
                pad_bounds(&mut mesh, min, max);
            }
            if changed {
                writes.commands.entity(*entity).insert(occlusion_aabb(min, max));
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/effects/particle_draw/bounds.rs"]
mod tests;
