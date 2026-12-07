use bevy::camera::visibility::RenderLayers;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::prelude::{Component, Entity, Resource};
use bevy::ecs::world::DeferredWorld;
use bevy::math::{Mat4, Quat, Vec3};
use bevy::transform::components::Transform;
use p2_bevy_assets::{rotator_matrix, unreal_mesh_matrix, unreal_to_bevy, unreal_transform};
use p2_math::{Rotator, Vector};
use p2_handoff::ObjectId;
use std::sync::Arc;

pub const SKY_LAYER: usize = 2;

pub const OVERLAY_LAYERS: [usize; 4] = [1, 4, 5, 6];

pub const SUN_VIEW_LAYER: usize = 7;

pub const CASTER_LAYER: usize = 8;

pub const MOVER_LAYER: usize = 9;

pub const STATIC_CASTER_LAYER: usize = 10;

pub const RESTING_PROP_LAYER: usize = 11;

pub const UNSEEN_LAYER: usize = 12;

pub const CHILD_SCENE_LAYER: usize = 13;

/// Drawn only by mirror and warp portal cameras: the viewer's own pawn, which the main view hides by the owner rule.
pub const MIRRORED_LAYER: usize = 14;

/// Drawn only by canvas portal cameras: the black behind everything in their rectangle.
pub const PORTAL_FILL_LAYER: usize = 15;

/// Moves an entity's draws from the world layer to `MIRRORED_LAYER`.
#[derive(Component)]
pub struct Mirrored;

#[derive(Component)]
pub struct SunShadow;

#[derive(Component, Clone, Copy)]
pub struct FollowActor {
    pub actor: ObjectId,
    pub scale: Vector,
    pub pre_pivot: Vector,
    pub skeletal: Option<(Vector, Vector, Rotator)>,
}

impl FollowActor {
    pub fn mesh_matrix(&self, location: Vector, rotation: Rotator) -> Option<Mat4> {
        let (mesh_scale, origin, rot_origin) = self.skeletal?;
        Some(unreal_mesh_matrix(location, rotator_matrix(rotation), self.scale, self.pre_pivot, mesh_scale, origin, rot_origin))
    }

    pub fn transform(&self, location: Vector, rotation: Rotator) -> Transform {
        match self.mesh_matrix(location, rotation) {
            Some(matrix) => unreal_to_bevy(matrix),
            None => unreal_transform(location, rotation, self.scale, self.pre_pivot),
        }
    }
}

#[derive(Component, Clone)]
pub struct StaticMeshLod {
    pub entries: Arc<[(f32, usize)]>,
    pub level: usize,
}

impl StaticMeshLod {
    pub fn drawn_at(&self, distance: Option<f32>) -> bool {
        distance.map_or(0, |distance| lod_level(&self.entries, distance)) == self.level
    }
}

fn lod_level(entries: &[(f32, usize)], distance: f32) -> usize {
    entries.iter().fold((0.0, 0), |best, &(reach, level)| if best.0 < reach && reach <= distance { (reach, level) } else { best }).1
}

#[derive(Component, Clone, Copy)]
pub struct CanvasDrawn(pub usize);

#[derive(Component, Clone, Copy, PartialEq, Eq)]
#[component(on_insert = follow_overlay_slot)]
#[require(RenderLayers)]
pub struct OverlaySlot(pub Option<usize>);

fn follow_overlay_slot(mut world: DeferredWorld, context: HookContext) {
    let Some(&OverlaySlot(slot)) = world.get::<OverlaySlot>(context.entity) else { return };
    if let Some(mut layers) = world.get_mut::<RenderLayers>(context.entity) {
        *layers = slot.and_then(|slot| OVERLAY_LAYERS.get(slot)).map_or_else(RenderLayers::default, |&layer| RenderLayers::layer(layer));
    }
}

#[derive(Component, Clone, Copy)]
pub struct FollowBone {
    pub actor: ObjectId,
    pub base: ObjectId,
    pub bone: usize,
    pub body: Mat4,
    pub base_follow: FollowActor,
    pub relative_location: Vector,
    pub relative_rotation: Rotator,
    pub scale: Vector,
    pub pre_pivot: Vector,
    pub mesh_scale: Vector,
    pub origin: Vector,
    pub rot_origin: Rotator,
}

#[derive(Component, Clone, Copy, Default)]
pub struct SceneView {
    pub position: Vec3,
    pub rotation: Quat,
}

#[derive(Resource, Default)]
pub struct OverlayLook(pub Option<Transform>);

#[derive(Component)]
pub(crate) struct CanvasLayer(pub(crate) usize);

#[derive(Component, Clone, Copy)]
pub struct ActorModel(pub ObjectId);

#[derive(Component)]
pub struct BaseModel(pub Option<Entity>);

#[derive(Component)]
pub struct MapScoped;

#[derive(Component)]
pub struct LeftCanvasActor;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_distance_not_beyond_the_view_picks_the_mesh() {
        let entries = [(1000.0, 1), (500.0, 2), (0.0, 3), (500.0, 4), (2000.0, 0)];
        let level = |distance| lod_level(&entries, distance);
        assert_eq!([level(499.0), level(500.0), level(999.0), level(1000.0), level(5000.0)], [0, 2, 2, 1, 0]);
    }

    #[test]
    fn without_a_view_actor_the_own_mesh_draws() {
        let entries: Arc<[(f32, usize)]> = Arc::from([(100.0, 1)]);
        let own = StaticMeshLod { entries: Arc::clone(&entries), level: 0 };
        let near = StaticMeshLod { entries, level: 1 };
        assert!(own.drawn_at(None) && !near.drawn_at(None));
        assert!(!own.drawn_at(Some(150.0)) && near.drawn_at(Some(150.0)) && own.drawn_at(Some(50.0)));
    }
}
