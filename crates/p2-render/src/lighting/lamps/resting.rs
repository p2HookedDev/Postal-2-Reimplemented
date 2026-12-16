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
use super::mover_pass::{PAGE_EDGE, box_rect};
use super::mover_pick::world_min_max;
use super::movers::{MoverCaster, SectionCasts, SectionChanges};
use super::page_pool::PoolState;
use super::pages::{FACES, PageKey, pages_across};
use crate::world::components::{FollowActor, FollowBone, RESTING_PROP_LAYER, StaticActor, StaticMeshLod, SunCasts, SunShadow};
use crate::lighting::actor_light::reaches_sky;
use crate::world::level_collision::LevelCollision;
use crate::world::view::ShownScene;

/// Every prop at rest, wherever the eye is: drawn into the lamp pages with the level, not into the movers' overlay.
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

/// Resting props whose casts wait to load, and the boxes of those since loaded to cast, whose pages draw again.
#[derive(Resource, Default)]
pub(super) struct RestingRetry {
    pub(super) waiting: FxHashSet<Entity>,
    pub(super) ready: Vec<(Vec3, Vec3)>,
}

/// Whether a model at rest casts into the lamp pages. A model with LOD levels shows one level by the eye's distance;
/// the pages are kept whatever the eye does, so its own mesh (level 0) casts while any level of it is shown.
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
    (mut next, mut used, mut walked): (Local<Vec<RestingProp>>, Local<FxHashMap<UntypedAssetId, Option<(AlphaMode, Option<AssetId<Image>>)>>>, Local<FxHashSet<Entity>>),
    (atlas, level, shown, suns): (Res<LampAtlas>, Option<Res<LevelCollision>>, Option<Res<ShownScene>>, Query<(&GlobalTransform, &SunCasts), With<SunShadow>>),
) {
    let resting = RenderLayers::layer(RESTING_PROP_LAYER);
    if !changes.any(&resting, &used, &|entity| walked.contains(&entity) || meshes.contains(entity)) && !atlas.is_changed() {
        return;
    }
    let walls = level.as_deref().and_then(|level| level.0.as_deref()).zip(shown.as_deref().map(|shown| shown.origin));
    let toward_sun = suns.iter().filter(|_| atlas.pool_on()).find(|(_, casts)| casts.0).map(|(place, _)| place.back().as_vec3()).filter(|toward| toward.y > 0.0);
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

/// Whether a box's rectangle on the page's face (`box_rect`) reaches the page or the taps at its edge.
pub(super) fn touches_page(levels: u8, key: PageKey, [u0, v0, u1, v1]: [f32; 4]) -> bool {
    let across = pages_across(levels, key.mip) as f32;
    let (x, y) = (f32::from(key.x), f32::from(key.y));
    x + 1.0 > u0 * across - PAGE_EDGE && x < u1 * across + PAGE_EDGE && y + 1.0 > v0 * across - PAGE_EDGE && y < v1 * across + PAGE_EDGE
}

/// The boxes, as middle and half sides, of props that came to rest, woke, moved while resting, appeared or went away
/// since `last`.
fn changed_boxes(last: &[RestingProp], now: &[RestingProp]) -> Vec<(Vec3, Vec3)> {
    let mut boxes = Vec::new();
    let (mut old, mut new) = (last.iter().peekable(), now.iter().peekable());
    loop {
        match (old.peek(), new.peek()) {
            (Some(a), Some(b)) if a.entity == b.entity => {
                if a != b {
                    boxes.extend([(a.center, a.half), (b.center, b.half)]);
                }
                old.next();
                new.next();
            }
            (Some(a), Some(b)) if a.entity < b.entity => {
                boxes.push((a.center, a.half));
                old.next();
            }
            (Some(a), None) => {
                boxes.push((a.center, a.half));
                old.next();
            }
            (_, Some(b)) => {
                boxes.push((b.center, b.half));
                new.next();
            }
            (None, None) => return boxes,
        }
    }
}

/// Queues for drawing again every resident page, a lamp's or a sun square's, a changed or newly resolved resting prop
/// shades.
pub(super) fn stale_resting_pages(props: Res<RestingProps>, atlas: Res<LampAtlas>, mut state: ResMut<PoolState>, mut retry: ResMut<RestingRetry>, mut last: Local<Vec<RestingProp>>) {
    let mut boxes = Vec::new();
    if props.is_changed() {
        boxes = changed_boxes(&last, &props.0);
        last.clone_from(&props.0);
    }
    let state = &mut *state;
    let (Some(pool), Some(bake)) = (state.pool.as_mut(), atlas.bake.as_ref()) else { return };
    boxes.append(&mut retry.ready);
    if boxes.is_empty() {
        return;
    }
    let lamps = pool.layout().lamps.len() as u32;
    let mut rects: FxHashMap<(u32, u8), Vec<[f32; 4]>> = FxHashMap::default();
    for lamp in 0..lamps {
        let Some(casters) = bake.casters(lamp) else { continue };
        let at = Vec3::from(casters.position);
        for &(center, half) in boxes.iter().filter(|&&(center, half)| bake.casts_on(lamp, center, half)) {
            for face in 0..FACES as u8 {
                if let Some(rect) = box_rect(center - at, half, usize::from(face)) {
                    rects.entry((lamp, face)).or_default().push(rect);
                }
            }
        }
    }
    for (at, square) in state.squares.iter().enumerate().filter_map(|(at, square)| Some((at, (*square)?))) {
        rects.entry((pool.layout().square_owner(at), 0)).or_default().extend(boxes.iter().filter_map(|&(center, half)| square.rect(center, half)));
    }
    let levels: Vec<u8> = pool.layout().lamps.iter().map(|lamp| lamp.map_or(0, |pages| pages.levels)).collect();
    pool.redraw_where(|key| rects.get(&(key.lamp, key.face)).is_some_and(|rects| rects.iter().any(|&rect| touches_page(levels[key.lamp as usize], key, rect))));
}

#[cfg(test)]
mod tests {
    use bevy::math::Mat4;

    use super::*;

    fn prop(entity: u32, x: f32) -> RestingProp {
        let caster = MoverCaster { mesh: Default::default(), world_from_mesh: Mat4::IDENTITY, joints: None, mover: 0, cut: None };
        RestingProp { entity: Entity::from_raw_u32(entity).unwrap(), caster, center: Vec3::new(x, 0.0, 0.0), half: Vec3::ONE, light: PropLight::Unlit }
    }

    #[test]
    fn a_prop_that_moved_counts_where_it_was_and_where_it_is_and_one_that_came_or_went_where_it_lies() {
        let mut last = [prop(1, 0.0), prop(2, 10.0), prop(4, 40.0)];
        let mut now = [prop(2, 12.0), prop(3, 30.0), prop(4, 40.0)];
        last.sort_unstable_by_key(|prop| prop.entity);
        now.sort_unstable_by_key(|prop| prop.entity);
        let mut centers: Vec<f32> = changed_boxes(&last, &now).iter().map(|(center, _)| center.x).collect();
        centers.sort_by(f32::total_cmp);
        assert_eq!(centers, [0.0, 10.0, 12.0, 30.0]);
        assert!(changed_boxes(&now, &now).is_empty());
    }

    #[test]
    fn a_model_with_lod_levels_casts_from_its_own_mesh_while_any_level_is_shown() {
        assert!(casts_at_rest(None, false, false) && !casts_at_rest(None, true, false));
        assert!(casts_at_rest(Some(0), true, true), "its own mesh casts while the eye's distance shows a coarser level");
        assert!(!casts_at_rest(Some(1), false, true), "a coarser level never casts");
        assert!(!casts_at_rest(Some(0), true, false), "a hidden actor casts nothing");
    }

    #[test]
    fn a_box_reaches_the_pages_its_rectangle_covers() {
        let key = |mip: u8, x: u16, y: u16| PageKey { lamp: 0, face: 0, mip, x, y };
        let rect = [0.3, 0.3, 0.45, 0.45];
        assert!(touches_page(3, key(0, 1, 1), rect));
        assert!(!touches_page(3, key(0, 2, 1), rect));
        assert!(touches_page(3, key(2, 0, 0), rect));
    }
}
