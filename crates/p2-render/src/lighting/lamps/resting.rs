use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::ecs::prelude::{DetectChanges, Entity, Local, Or, Query, Res, ResMut, Resource, With, Without};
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
use super::movers::{MoverCaster, SectionCasts};
use super::page_pool::PoolState;
use super::pages::{FACES, PageKey, pages_across};
use crate::world::components::{FollowActor, FollowBone, RESTING_PROP_LAYER, StaticActor, StaticMeshLod};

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
}

/// Pages drawn while one of their resting props was still loading, drawn again next frame.
#[derive(Resource, Default)]
pub(super) struct RestingRetry(pub(super) Vec<PageKey>);

/// Whether a model at rest casts into the lamp pages. A model with LOD levels shows one level by the eye's distance;
/// the pages are kept whatever the eye does, so its own mesh (level 0) casts while any level of it is shown.
fn casts_at_rest(level: Option<usize>, hidden: bool, actor_shown: bool) -> bool {
    match level {
        Some(level) => level == 0 && actor_shown,
        None => !hidden,
    }
}

#[expect(clippy::type_complexity, reason = "a Bevy query")]
pub(super) fn list_resting_props(
    meshes: Query<
        (Entity, &Mesh3d, &Aabb, &GlobalTransform, &RenderLayers, Option<&Visibility>, Option<&FollowActor>, Option<&StaticMeshLod>),
        (Or<(With<FollowActor>, With<FollowBone>)>, Without<StaticActor>, Without<SkinnedMesh>),
    >,
    section_casts: SectionCasts,
    mut held: ResMut<RestingProps>,
    mut next: Local<Vec<RestingProp>>,
) {
    let resting = RenderLayers::layer(RESTING_PROP_LAYER);
    let hidden = |seen: Option<&Visibility>| seen == Some(&Visibility::Hidden);
    let shown: FxHashSet<_> = meshes.iter().filter(|&(.., seen, _, lod)| lod.is_some() && !hidden(seen)).filter_map(|(.., follow, _)| Some(follow?.actor)).collect();
    next.clear();
    for (entity, mesh, aabb, placed, layers, seen, follow, lod) in &meshes {
        let actor_shown = follow.is_some_and(|follow| shown.contains(&follow.actor));
        if !layers.intersects(&resting) || !casts_at_rest(lod.map(|lod| lod.level), hidden(seen), actor_shown) {
            continue;
        }
        let Some(cut) = section_casts.of(entity) else { continue };
        let (min, max) = world_min_max(aabb, placed);
        let caster = MoverCaster { mesh: mesh.0.id(), world_from_mesh: placed.to_matrix(), joints: None, mover: 0, cut };
        next.push(RestingProp { entity, caster, center: (min + max) * 0.5, half: (max - min) * 0.5 });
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

/// Queues for drawing again every resident page a changed resting prop shades, and the pages left to retry.
pub(super) fn stale_resting_pages(props: Res<RestingProps>, atlas: Res<LampAtlas>, mut state: ResMut<PoolState>, mut retry: ResMut<RestingRetry>, mut last: Local<Vec<RestingProp>>) {
    let mut boxes = Vec::new();
    if props.is_changed() {
        boxes = changed_boxes(&last, &props.0);
        last.clone_from(&props.0);
    }
    let (Some(pool), Some(bake)) = (state.pool.as_mut(), atlas.bake.as_ref()) else { return };
    if boxes.is_empty() && retry.0.is_empty() {
        return;
    }
    let lamps = pool.layout().lamps.len() as u32;
    let mut rects: FxHashMap<(u32, u8), Vec<[f32; 4]>> = FxHashMap::default();
    for lamp in 0..lamps {
        let Some(casters) = bake.casters(lamp) else { continue };
        let at = Vec3::from(casters.position);
        let lit = |&&(center, half): &&(Vec3, Vec3)| center.distance(at) < casters.radius + half.length() && bake.casts_from(lamp, center - half, center + half);
        for &(center, half) in boxes.iter().filter(lit) {
            for face in 0..FACES as u8 {
                if let Some(rect) = box_rect(center - at, half, usize::from(face)) {
                    rects.entry((lamp, face)).or_default().push(rect);
                }
            }
        }
    }
    let levels: Vec<u8> = pool.layout().lamps.iter().map(|lamp| lamp.map_or(0, |pages| pages.levels)).collect();
    let touched = |key: PageKey| {
        retry.0.contains(&key) || rects.get(&(key.lamp, key.face)).is_some_and(|rects| rects.iter().any(|&rect| touches_page(levels[key.lamp as usize], key, rect)))
    };
    pool.redraw_where(touched);
    retry.0.clear();
}

#[cfg(test)]
mod tests {
    use bevy::math::Mat4;

    use super::*;

    fn prop(entity: u32, x: f32) -> RestingProp {
        let caster = MoverCaster { mesh: Default::default(), world_from_mesh: Mat4::IDENTITY, joints: None, mover: 0, cut: None };
        RestingProp { entity: Entity::from_raw_u32(entity).unwrap(), caster, center: Vec3::new(x, 0.0, 0.0), half: Vec3::ONE }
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
