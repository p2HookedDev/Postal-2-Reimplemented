use bevy::asset::{AssetId, UntypedAssetId};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::ecs::prelude::{Added, Changed, Component, DetectChanges, Entity, Local, Or, Query, RemovedComponents, Res, ResMut, Resource, With, Without};
use bevy::ecs::system::SystemParam;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::math::Vec3;
use bevy::mesh::Mesh3d;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::RenderApp;
use bevy::transform::components::GlobalTransform;
use rustc_hash::{FxHashMap, FxHashSet};

use super::LampAtlas;
use super::mover_pick::world_min_max;
use super::movers::{MoverCaster, SectionCasts, SectionChanges};
use crate::world::components::{FollowActor, FollowBone, RESTING_PROP_LAYER, StaticActor, StaticMeshLod, SunCasts, SunShadow};
use crate::lighting::actor_light::reaches_sky;
use crate::world::level_collision::LevelCollision;
use crate::world::view::ShownScene;

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct RestingProps(pub(super) Vec<RestingProp>);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RestingProp {
    pub(super) entity: Entity,
    pub(super) caster: MoverCaster,
    pub(super) center: Vec3,
    pub(super) half: Vec3,
    pub(super) light: PropLight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PropLight {
    Sun,
    Lamp(u32),
    #[default]
    Unlit,
}

/// Whether a model at rest casts into the shadow atlas. A model with LOD levels shows one level by the eye's distance;
/// the atlas is kept whatever the eye does, so its own mesh (level 0) casts while any level of it is shown.
fn casts_at_rest(level: Option<usize>, hidden: bool, actor_shown: bool) -> bool {
    match level {
        Some(level) => level == 0 && actor_shown,
        None => !hidden,
    }
}

fn drained<T: Component>(removed: &mut RemovedComponents<T>, follower: &impl Fn(Entity) -> bool) -> bool {
    removed.read().fold(false, |any, entity| any | follower(entity))
}

#[derive(SystemParam)]
pub(super) struct RestingChanges<'w, 's> {
    changed: Query<
        'w,
        's,
        (),
        (
            Or<(With<FollowActor>, With<FollowBone>)>,
            Without<StaticActor>,
            Without<SkinnedMesh>,
            Or<(Changed<Mesh3d>, Changed<Aabb>, Changed<RenderLayers>, Changed<Visibility>, Changed<FollowActor>, Changed<FollowBone>, Changed<StaticMeshLod>)>,
        ),
    >,
    moved: Query<'w, 's, &'static RenderLayers, (Or<(With<FollowActor>, With<FollowBone>)>, Without<StaticActor>, Without<SkinnedMesh>, Changed<GlobalTransform>)>,
    joined: Query<'w, 's, (), (Or<(With<FollowActor>, With<FollowBone>)>, Or<(Added<StaticActor>, Added<SkinnedMesh>)>)>,
    taken: (
        RemovedComponents<'w, 's, Mesh3d>,
        RemovedComponents<'w, 's, Aabb>,
        RemovedComponents<'w, 's, RenderLayers>,
        RemovedComponents<'w, 's, Visibility>,
        RemovedComponents<'w, 's, FollowActor>,
        RemovedComponents<'w, 's, FollowBone>,
        RemovedComponents<'w, 's, StaticMeshLod>,
        RemovedComponents<'w, 's, StaticActor>,
        RemovedComponents<'w, 's, SkinnedMesh>,
    ),
    materials: SectionChanges<'w, 's>,
}

impl RestingChanges<'_, '_> {
    fn any(&mut self, resting: &RenderLayers, used: &FxHashMap<UntypedAssetId, Option<(AlphaMode, Option<AssetId<Image>>)>>, follower: &impl Fn(Entity) -> bool) -> bool {
        let (mesh, aabb, layer, seen, actor, bone, lod, fixed, skinned) = &mut self.taken;
        let taken = [
            drained(mesh, follower),
            drained(aabb, follower),
            drained(layer, follower),
            drained(seen, follower),
            drained(actor, follower),
            drained(bone, follower),
            drained(lod, follower),
            drained(fixed, follower),
            drained(skinned, follower),
        ]
        .contains(&true);
        let moved = self.moved.iter().any(|layers| layers.intersects(resting));
        taken | self.materials.any(used, follower) | moved | !self.changed.is_empty() | !self.joined.is_empty()
    }
}

#[expect(clippy::type_complexity, reason = "a Bevy query")]
pub(super) fn list_resting_props(
    meshes: Query<
        (Entity, &Mesh3d, &Aabb, &GlobalTransform, &RenderLayers, Option<&Visibility>, Option<&FollowActor>, Option<&StaticMeshLod>),
        (Or<(With<FollowActor>, With<FollowBone>)>, Without<StaticActor>, Without<SkinnedMesh>),
    >,
    section_casts: SectionCasts,
    mut changes: RestingChanges,
    mut held: ResMut<RestingProps>,
    (mut next, mut used, mut walked, mut listed_sun): (Local<Vec<RestingProp>>, Local<FxHashMap<UntypedAssetId, Option<(AlphaMode, Option<AssetId<Image>>)>>>, Local<FxHashSet<Entity>>, Local<Option<Vec3>>),
    (atlas, level, shown, suns): (Res<LampAtlas>, Option<Res<LevelCollision>>, Option<Res<ShownScene>>, Query<(&GlobalTransform, &SunCasts), With<SunShadow>>),
) {
    let resting = RenderLayers::layer(RESTING_PROP_LAYER);
    // A sun that comes after the props were listed, or turns, lists them again: one listed before it took a lamp or none.
    let toward_sun = suns.iter().filter(|_| atlas.image.is_some()).find(|(_, casts)| casts.0).map(|(place, _)| place.back().as_vec3()).filter(|toward| toward.y > 0.0);
    let sun_moved = std::mem::replace(&mut *listed_sun, toward_sun) != toward_sun;
    if !changes.any(&resting, &used, &|entity| walked.contains(&entity) || meshes.contains(entity)) && !atlas.is_changed() && !sun_moved {
        return;
    }
    let walls = level.as_deref().and_then(|level| level.0.as_deref()).zip(shown.as_deref().map(|shown| shown.origin));
    let sun_reaches = |at: Vec3| walls.zip(toward_sun).is_some_and(|((level, origin), toward)| reaches_sky(level, p2_bevy_assets::scene_to_unreal(at, origin), p2_bevy_assets::from_bevy(toward).into()));
    let light_of = |center: Vec3, half: Vec3| {
        if sun_reaches(center) {
            return PropLight::Sun;
        }
        atlas.bake.as_ref().and_then(|bake| bake.brightest_owner(center, half)).map_or(PropLight::Unlit, PropLight::Lamp)
    };
    walked.clear();
    walked.extend(meshes.iter().map(|(entity, ..)| entity));
    let hidden = |seen: Option<&Visibility>| seen == Some(&Visibility::Hidden);
    let shown: FxHashSet<_> = meshes.iter().filter(|&(.., seen, _, lod)| lod.is_some() && !hidden(seen)).filter_map(|(.., follow, _)| Some(follow?.actor)).collect();
    next.clear();
    used.clear();
    for (entity, mesh, aabb, placed, layers, seen, follow, lod) in &meshes {
        let actor_shown = follow.is_some_and(|follow| shown.contains(&follow.actor));
        if !layers.intersects(&resting) || !casts_at_rest(lod.map(|lod| lod.level), hidden(seen), actor_shown) {
            continue;
        }
        used.extend(section_casts.materials(entity));
        let Some(cut) = section_casts.of(entity) else { continue };
        let (min, max) = world_min_max(aabb, placed);
        let caster = MoverCaster { mesh: mesh.0.id(), world_from_mesh: placed.to_matrix(), joints: None, mover: 0, cut };
        let (center, half) = ((min + max) * 0.5, (max - min) * 0.5);
        next.push(RestingProp { entity, caster, center, half, light: light_of(center, half) });
    }
    next.sort_unstable_by_key(|prop| prop.entity);
    if held.0 != *next {
        std::mem::swap(&mut held.0, &mut next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_with_lod_levels_casts_from_its_own_mesh_while_any_level_is_shown() {
        assert!(casts_at_rest(None, false, false) && !casts_at_rest(None, true, false));
        assert!(casts_at_rest(Some(0), true, true), "its own mesh casts while the eye's distance shows a coarser level");
        assert!(!casts_at_rest(Some(1), false, true), "a coarser level never casts");
        assert!(!casts_at_rest(Some(0), true, false), "a hidden actor casts nothing");
    }
}
