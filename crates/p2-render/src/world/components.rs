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

pub(crate) const OVERLAY_LIGHT_LAYER: usize = 1;

pub(crate) const HUD_PROXY_LAYER: usize = 4;

pub const SUN_VIEW_LAYER: usize = 7;

pub const CASTER_LAYER: usize = 8;

pub const MOVER_LAYER: usize = 9;

pub const STATIC_CASTER_LAYER: usize = 10;

pub const RESTING_PROP_LAYER: usize = 11;

pub const UNSEEN_LAYER: usize = 12;

pub(crate) const CHILD_SCENE_LAYER: usize = 13;

pub(crate) const MIRRORED_LAYER: usize = 14;

pub(crate) const PORTAL_FILL_LAYER: usize = 15;

// Keep fixed scene and lighting layers below the range owned by Canvas.
pub const FIRST_OVERLAY_LAYER: usize = PORTAL_FILL_LAYER + 1;

#[derive(Component)]
pub struct Mirrored;

#[derive(Component)]
#[require(SunCasts)]
pub struct SunShadow;

#[derive(Component, Clone, Copy, Default, PartialEq, Eq)]
pub struct SunCasts(pub bool);

#[derive(Component, Clone, Copy)]
pub struct StaticActor;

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
        *layers = slot.map_or_else(RenderLayers::default, |slot| RenderLayers::none().with(FIRST_OVERLAY_LAYER + slot));
    }
}

#[derive(Component, Clone, Copy)]
pub struct FollowBone {
    pub actor: ObjectId,
    pub base: ObjectId,
    pub bone: usize,
    pub tag: Mat4,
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

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/world/components.rs"]
mod tests;
