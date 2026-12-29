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
mod tests {
    use super::*;
    use super::super::sprites::fill_sprites;
    use bevy::asset::RenderAssetUsages;
    use bevy::camera::primitives::MeshAabb;
    use bevy::mesh::PrimitiveTopology;
    use p2_particles::SpriteParticle;

    #[test]
    fn emitter_meshes_sort_by_the_actors_centre_without_padding_any_vertices() {
        let sprite = |x: f32| SpriteParticle {
            location: [x, 0.0, 0.0].into(),
            previous: [x, 0.0, 0.0].into(),
            size: [2.0; 2],
            up: [0.0, 0.0, 2.0].into(),
            right: [0.0, 2.0, 0.0].into(),
            color: [255; 4],
            uv: [0.0, 0.0, 1.0, 1.0],
            blend: None,
            serial: 0,
        };
        let mut meshes = [sprite(0.0), sprite(100.0)].map(|s| {
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
            fill_sprites(&mut mesh, &[s]);
            mesh
        });
        let own: Vec<Vec3> = meshes.iter().map(|m| Vec3::from(m.get_aabb().expect("bounds").center)).collect();
        assert_ne!(own[0], own[1]);
        let (min, max) = (Vec3::new(-2.0, -2.0, -2.0), Vec3::new(102.0, 2.0, 2.0));
        for mesh in &mut meshes {
            pad_bounds(mesh, min, max);
            assert_eq!(Vec3::from(mesh.get_aabb().expect("bounds").center), (min + max) / 2.0);
            assert_eq!(mesh.count_vertices(), 4);
            assert!(mesh.attributes().all(|(_, values)| values.len() == 4));
            assert_eq!(mesh.indices().unwrap().len(), 6);
        }
    }

    #[test]
    fn floor_sprites_are_not_occluded_by_their_floor() {
        let puddle = SpriteParticle {
            location: [10.0, 20.0, -0.3].into(),
            previous: [10.0, 20.0, -0.3].into(),
            size: [30.0; 2],
            up: [30.0, 0.0, 0.0].into(),
            right: [0.0, 30.0, 0.0].into(),
            color: [255; 4],
            uv: [0.0, 0.0, 1.0, 1.0],
            blend: None,
            serial: 0,
        };
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        fill_sprites(&mut mesh, &[puddle]);
        let own = mesh.get_aabb().expect("bounds");
        let (min, max) = (Vec3::from(own.min()), Vec3::from(own.max()));
        assert_eq!((min.y, max.y), (-0.3, -0.3), "flat, under the floor");
        let culled = occlusion_aabb(min, max);
        assert!(culled.max().y > 1.0, "{culled:?}");
        assert!(Vec3::from(culled.center).abs_diff_eq((min + max) / 2.0, 1e-4), "{culled:?}");
        assert!(culled.min().x < -19.0 && culled.max().z > 49.0, "the puddle's extent in Bevy X / Z: {culled:?}");
    }
}
