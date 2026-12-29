use bevy::app::{App, Plugin, PostUpdate};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Camera, Camera3d};
use bevy::core_pipeline::core_3d::{Transparent3d, TransparentSortingInfo3d};
use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
use bevy::ecs::prelude::{Changed, Component, Entity, Local, Query, RemovedComponents, Res, ResMut, Resource, With};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::{Quat, Vec3, Vec4};
use bevy::pbr::{MeshInputUniform, MeshUniform, RenderMeshInstances, get_mesh_instance_world_from_local};
use bevy::render::batching::gpu_preprocessing::BatchedInstanceBuffers;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::{SortedPhaseItem, SortedRenderPhase, ViewSortedRenderPhases, sort_phase_system};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::ExtractedView;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::transform::TransformSystems;
use bevy::transform::components::GlobalTransform;
use p2_assets::Model;
use p2_bevy_assets::to_bevy;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

use crate::world::level_collision::LevelCollision;
use crate::world::view::{SKY_LAYER, ShownScene};

#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub(crate) struct SortedBspNode {
    node: usize,
    plane: Vec4,
}

impl SortedBspNode {
    pub(crate) fn new(node: usize, plane: [f32; 4], center: Vec3) -> Self {
        let normal = Vec3::from(to_bevy([plane[0], plane[1], plane[2]]));
        Self { node, plane: normal.extend(plane[3] - normal.dot(center)) }
    }

    fn side(&self, point: Vec3) -> f32 {
        self.plane.truncate().dot(point) - self.plane.w
    }
}

#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub enum TranslucentDraw {
    Terrain(u32),
    Part { actor: Entity, order: u32 },
}

type NodeRanks = Arc<FxHashMap<usize, usize>>;

#[derive(Resource, Clone, Default, PartialEq, ExtractResource)]
#[extract_app(RenderApp)]
struct TranslucentOrder {
    ranks: FxHashMap<Entity, NodeRanks>,
    nodes: Arc<FxHashMap<Entity, SortedBspNode>>,
    draws: Arc<FxHashMap<Entity, TranslucentDraw>>,
    sky: Arc<FxHashSet<Entity>>,
    sky_ranks: Option<NodeRanks>,
    sky_place: Option<(Vec3, Quat)>,
}

#[derive(PartialEq)]
struct RankInputs {
    model: Option<usize>,
    origin: Vec3,
    sky_place: Option<(Vec3, Quat)>,
    eyes: Vec<(Entity, Vec3)>,
}

impl TranslucentOrder {
    fn view_ranks(&self, before: Option<&RankInputs>, inputs: &RankInputs, rank: impl Fn(Vec3) -> NodeRanks) -> (FxHashMap<Entity, NodeRanks>, Option<NodeRanks>) {
        // The BSP traversal depends on the eye position only.
        let prior = before.filter(|old| old.model == inputs.model && old.origin == inputs.origin);
        let mut walked: Vec<(Vec3, NodeRanks)> = Vec::new();
        let mut ranks_at = |eye: Vec3| {
            if let Some((_, ranks)) = walked.iter().find(|(seen, _)| *seen == eye) {
                return Arc::clone(ranks);
            }
            let previous = prior.and_then(|old| {
                if old.sky_place.is_some_and(|(at, _)| at == eye) {
                    return self.sky_ranks.as_ref();
                }
                old.eyes.iter().find(|(_, at)| *at == eye).and_then(|(entity, _)| self.ranks.get(entity))
            });
            let ranks = previous.map_or_else(|| rank(eye), Arc::clone);
            walked.push((eye, Arc::clone(&ranks)));
            ranks
        };
        let views = inputs.eyes.iter().map(|&(entity, eye)| (entity, ranks_at(eye))).collect();
        (views, inputs.sky_place.map(|(eye, _)| ranks_at(eye)))
    }

    fn set_sky(&mut self, entity: Entity, layers: Option<&RenderLayers>, sky_layer: &RenderLayers) -> bool {
        let in_sky = layers.is_some_and(|layers| layers.intersects(sky_layer));
        if in_sky == self.sky.contains(&entity) {
            return false;
        }
        let sky = Arc::make_mut(&mut self.sky);
        if in_sky { sky.insert(entity) } else { sky.remove(&entity) }
    }
}

pub struct TranslucentOrderPlugin;

impl Plugin for TranslucentOrderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TranslucentOrder>()
            .init_resource::<ShownScene>()
            .init_resource::<LevelCollision>()
            .add_plugins(ExtractResourcePlugin::<TranslucentOrder>::default())
            .add_systems(PostUpdate, rank_sorted_nodes.after(TransformSystems::Propagate));
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(Render, engine_translucent_order.in_set(RenderSystems::PhaseSort).after(sort_phase_system::<Transparent3d>));
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn rank_sorted_nodes(
    shown: Res<ShownScene>,
    level: Res<LevelCollision>,
    cameras: Query<(Entity, &Camera, &GlobalTransform, Option<&RenderLayers>), With<Camera3d>>,
    sections: Query<(Entity, &SortedBspNode)>,
    draws: Query<(Entity, &TranslucentDraw)>,
    changed_sections: Query<(), Changed<SortedBspNode>>,
    changed_draws: Query<(), Changed<TranslucentDraw>>,
    mut removed_sections: RemovedComponents<SortedBspNode>,
    mut removed_draws: RemovedComponents<TranslucentDraw>,
    sky_layers: Query<(Entity, &RenderLayers), Changed<RenderLayers>>,
    mut removed_layers: RemovedComponents<RenderLayers>,
    mut order: ResMut<TranslucentOrder>,
    mut cached: Local<Option<(usize, WantedNodes)>>,
    mut ranked: Local<Option<RankInputs>>,
) {
    let nodes = (removed_sections.read().count() > 0 || !changed_sections.is_empty())
        .then(|| sections.iter().map(|(entity, node)| (entity, *node)).collect::<FxHashMap<Entity, SortedBspNode>>());
    let draws = (removed_draws.read().count() > 0 || !changed_draws.is_empty())
        .then(|| draws.iter().map(|(entity, draw)| (entity, *draw)).collect::<FxHashMap<Entity, TranslucentDraw>>());
    if nodes.is_some() || level.is_changed() {
        *cached = None;
    }
    let kept = nodes.as_ref().unwrap_or(&order.nodes);
    let inputs = RankInputs {
        model: level.model().filter(|_| !kept.is_empty()).map(|model| model.nodes.as_ptr() as usize),
        origin: shown.origin,
        sky_place: shown.sky_place,
        eyes: cameras
            .iter()
            .filter(|(_, camera, _, layers)| camera.is_active && layers.is_none_or(|layers| *layers != RenderLayers::none()))
            .map(|(entity, _, transform, _)| (entity, transform.translation()))
            .collect(),
    };
    let walked_ranks = if nodes.is_none() && !level.is_changed() && ranked.as_ref() == Some(&inputs) {
        None
    } else {
        Some(match level.model().filter(|_| !kept.is_empty()) {
            Some(model) => {
                let key = model.nodes.as_ptr() as usize;
                if cached.as_ref().is_none_or(|(at, _)| *at != key) {
                    *cached = Some((key, WantedNodes::new(model, kept.values().map(|section| section.node).collect())));
                }
                let Some((_, wanted)) = cached.as_ref() else { return };
                let prior = ranked.as_ref().filter(|_| nodes.is_none() && !level.is_changed());
                order.view_ranks(prior, &inputs, |eye| {
                    let eye = to_bevy((eye - shown.origin).to_array());
                    Arc::new(back_to_front(model, eye, wanted).into_iter().enumerate().map(|(rank, node)| (node, rank)).collect())
                })
            }
            None => (FxHashMap::default(), None),
        })
    };
    let held = order.bypass_change_detection();
    let mut changed = false;
    if let Some((ranks, sky_ranks)) = walked_ranks {
        changed = held.ranks != ranks || held.sky_ranks != sky_ranks;
        held.ranks = ranks;
        held.sky_ranks = sky_ranks;
        *ranked = Some(inputs);
    }
    changed |= held.sky_place != shown.sky_place;
    held.sky_place = shown.sky_place;
    let sky_layer = RenderLayers::layer(SKY_LAYER);
    for entity in removed_layers.read() {
        changed |= held.set_sky(entity, None, &sky_layer);
    }
    for (entity, layers) in &sky_layers {
        changed |= held.set_sky(entity, Some(layers), &sky_layer);
    }
    if let Some(nodes) = nodes && *held.nodes != nodes {
        changed = true;
        held.nodes = Arc::new(nodes);
    }
    if let Some(draws) = draws && *held.draws != draws {
        changed = true;
        held.draws = Arc::new(draws);
    }
    if changed {
        order.set_changed();
    }
}

pub(crate) fn back_to_front(model: &Model, eye: [f32; 3], wanted: &WantedNodes) -> Vec<usize> {
    enum Step {
        Visit(usize),
        Emit(usize),
    }
    let mut out = Vec::new();
    let mut stack = if model.nodes.is_empty() { Vec::new() } else { vec![Step::Visit(0)] };
    let mut visits = 0;
    while let Some(step) = stack.pop().filter(|_| visits <= 2 * model.nodes.len()) {
        visits += 1;
        match step {
            Step::Visit(n) => {
                let Some(node) = model.nodes.get(n).filter(|_| wanted.holding.get(n).copied().unwrap_or(false)) else { continue };
                let [x, y, z, w] = node.plane;
                let (near, far) = if x * eye[0] + y * eye[1] + z * eye[2] - w > 0.0 { (node.front, node.back) } else { (node.back, node.front) };
                stack.extend(near.map(Step::Visit));
                stack.push(Step::Emit(n));
                stack.extend(far.map(Step::Visit));
            }
            Step::Emit(n) => {
                let start = out.len();
                out.extend(std::iter::successors(Some(n), |&m| model.nodes.get(m)?.coplanar).take(model.nodes.len()).filter(|m| wanted.wanted.contains(m)));
                out[start..].reverse();
            }
        }
    }
    out
}

pub(crate) struct WantedNodes {
    wanted: FxHashSet<usize>,
    holding: Vec<bool>,
}

impl WantedNodes {
    pub(crate) fn new(model: &Model, wanted: FxHashSet<usize>) -> Self {
        let mut parent = vec![None; model.nodes.len()];
        for (n, node) in model.nodes.iter().enumerate() {
            for child in [node.front, node.back, node.coplanar].into_iter().flatten() {
                if let Some(slot) = parent.get_mut(child) {
                    *slot = Some(n);
                }
            }
        }
        let mut holding = vec![false; model.nodes.len()];
        for &node in &wanted {
            let mut at = Some(node);
            while let Some(n) = at.filter(|&n| holding.get(n) == Some(&false)) {
                holding[n] = true;
                at = parent[n];
            }
        }
        Self { wanted, holding }
    }
}

#[cfg(test)]
enum Entry {
    Node(SortedBspNode),
    Actor { distance: f32 },
}

#[cfg(test)]
fn insert_at(list: &[Entry], eye: Vec3, center: Vec3, distance: f32) -> usize {
    list.iter()
        .position(|entry| match entry {
            Entry::Actor { distance: other, .. } => *other <= distance,
            Entry::Node(node) => node.side(eye) * node.side(center) <= 0.0,
        })
        .unwrap_or(list.len())
}

type ItemKey = (Entity, MainEntity);

#[derive(Default)]
struct Partition {
    sky: Vec<(ItemKey, TransparentSortingInfo3d)>,
    level: Vec<(ItemKey, TransparentSortingInfo3d)>,
    lists: ListScratch,
}

type ActorParts = (f32, Vec3, Vec<(u32, ItemKey)>);
type RankedNode = (usize, ItemKey, SortedBspNode);

// Actors arrive farthest first, so only an equal distance can put a later actor before another.
fn actor_slots(nodes: &[RankedNode], actors: &[ActorParts], eye: Vec3, slots: &mut Vec<(usize, usize)>) {
    slots.clear();
    let mut start = 0;
    for group in actors.chunk_by(|a, b| a.0 == b.0) {
        let mut limit = nodes.len();
        for (_, center, _) in group {
            limit = nodes[..limit].iter().position(|(_, _, node)| node.side(eye) * node.side(*center) <= 0.0).unwrap_or(limit);
            slots.push((limit, slots.len()));
        }
        slots[start..].reverse();
        start = slots.len();
    }
    slots.sort_by_key(|&(before, _)| before);
}

#[derive(Default)]
struct ListScratch {
    terrain: Vec<(u32, ItemKey)>,
    nodes: Vec<RankedNode>,
    after: Vec<ItemKey>,
    grouped: FxHashMap<Entity, (Vec3, Vec<(u32, ItemKey)>)>,
    spare_parts: Vec<Vec<(u32, ItemKey)>>,
    actors: Vec<ActorParts>,
    slots: Vec<(usize, usize)>,
    out: Vec<ItemKey>,
}

/// Bevy keeps a sorted item's centre from when it was queued, so a moving draw (the sky) needs it read anew.
fn engine_translucent_order(
    views: Query<&ExtractedView>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    order: Res<TranslucentOrder>,
    instances: Res<RenderMeshInstances>,
    buffers: Option<Res<BatchedInstanceBuffers<MeshUniform, MeshInputUniform>>>,
    meshes: Res<RenderAssets<RenderMesh>>,
    mut partition: Local<Partition>,
) {
    let center_now = |entity: MainEntity| {
        let queued = instances.render_mesh_queue_data(entity)?;
        let mesh = meshes.get(queued.mesh_asset_id())?;
        Some(get_mesh_instance_world_from_local(entity, queued.current_uniform_index, &instances, buffers.as_deref()).transform_point3(mesh.aabb_center))
    };
    for view in &views {
        let Some(phase) = phases.get_mut(&view.retained_view_entity) else { continue };
        let ranks = order.ranks.get(&view.retained_view_entity.main_entity.id()).map(Arc::as_ref);
        order_phase(phase, &order, view.world_from_view.translation(), ranks, &center_now, &mut partition);
    }
}

fn order_phase(
    phase: &mut SortedRenderPhase<Transparent3d>,
    order: &TranslucentOrder,
    eye: Vec3,
    ranks: Option<&FxHashMap<usize, usize>>,
    center_now: &impl Fn(MainEntity) -> Option<Vec3>,
    partition: &mut Partition,
) {
    if phase.items.is_empty() {
        return;
    }
    for (&key, item) in &phase.items {
        let side = if order.sky.contains(&key.1.id()) { &mut partition.sky } else { &mut partition.level };
        let sorting = match item.sorting_info {
            TransparentSortingInfo3d::Sorted { mesh_center, depth_bias } => {
                TransparentSortingInfo3d::Sorted { mesh_center: center_now(key.1).unwrap_or(mesh_center), depth_bias }
            }
            TransparentSortingInfo3d::AlwaysOnTop => TransparentSortingInfo3d::AlwaysOnTop,
        };
        side.push((key, sorting));
    }
    partition.lists.out.clear();
    match order.sky_place {
        Some((sky_eye, turn)) => {
            engine_list(order, partition.sky.drain(..), order.sky_ranks.as_deref(), sky_eye, |center| sky_eye + turn * (center - eye), &mut partition.lists);
        }
        None => engine_list(order, partition.sky.drain(..), ranks, eye, |center| center, &mut partition.lists),
    }
    engine_list(order, partition.level.drain(..), ranks, eye, |center| center, &mut partition.lists);
    for (place, key) in partition.lists.out.iter().enumerate() {
        if let Some(item) = phase.items.get_mut(key) {
            item.distance = place as f32;
        }
    }
    phase.items.sort_by_key(|_, item| item.sort_key());
}

fn engine_list(
    known: &TranslucentOrder,
    items: impl IntoIterator<Item = (ItemKey, TransparentSortingInfo3d)>,
    ranks: Option<&FxHashMap<usize, usize>>,
    eye: Vec3,
    true_center: impl Fn(Vec3) -> Vec3,
    scratch: &mut ListScratch,
) {
    let ListScratch { terrain, nodes, after, grouped: actors, spare_parts, actors: sorted_actors, slots, out } = scratch;
    for (key, sorting) in items {
        let section = known.nodes.get(&key.1.id()).filter(|section| ranks.is_some_and(|ranks| ranks.contains_key(&section.node)));
        match (section, known.draws.get(&key.1.id()), sorting) {
            (Some(section), ..) => nodes.push((ranks.and_then(|ranks| ranks.get(&section.node)).copied().unwrap_or_default(), key, *section)),
            (None, Some(TranslucentDraw::Terrain(layer)), _) => terrain.push((*layer, key)),
            (None, _, TransparentSortingInfo3d::AlwaysOnTop) => after.push(key),
            (None, part, TransparentSortingInfo3d::Sorted { mesh_center, .. }) => {
                let (actor, order) = match part {
                    Some(&TranslucentDraw::Part { actor, order }) => (actor, order),
                    _ => (key.1.id(), 0),
                };
                actors.entry(actor).or_insert_with(|| (true_center(mesh_center), spare_parts.pop().unwrap_or_default())).1.push((order, key));
            }
        }
    }
    terrain.sort_by_key(|(layer, _)| *layer);
    nodes.sort_by_key(|(rank, ..)| *rank);
    sorted_actors.extend(actors.drain().map(|(_, (center, parts))| (center.distance(eye), center, parts)));
    sorted_actors.sort_by(|a, b| b.0.total_cmp(&a.0));
    actor_slots(nodes, sorted_actors, eye, slots);
    out.extend(terrain.drain(..).map(|(_, key)| key));
    let mut next = 0;
    for &(before, index) in slots.iter() {
        out.extend(nodes[next..before].iter().map(|(_, key, _)| *key));
        next = before;
        let parts = &mut sorted_actors[index].2;
        parts.sort_by_key(|(order, _)| *order);
        out.extend(parts.iter().map(|&(_, key)| key));
    }
    out.extend(nodes[next..].iter().map(|(_, key, _)| *key));
    nodes.clear();
    out.append(after);
    for (_, _, mut parts) in sorted_actors.drain(..) {
        parts.clear();
        spare_parts.push(parts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(plane: Vec4) -> Entry {
        Entry::Node(SortedBspNode { node: 0, plane })
    }

    #[test]
    fn an_actor_goes_before_nearer_actors_and_nodes_it_is_behind() {
        let eye = Vec3::ZERO;
        let far_wall = node(Vec4::new(0.0, 0.0, 1.0, 100.0));
        let list = [Entry::Actor { distance: 300.0 }, far_wall, Entry::Actor { distance: 50.0 }];
        assert_eq!(insert_at(&list, eye, Vec3::Z * 500.0, 500.0), 0);
        assert_eq!(insert_at(&list, eye, Vec3::Z * 200.0, 200.0), 1, "behind the wall plane: before it");
        assert_eq!(insert_at(&list, eye, Vec3::Z * 80.0, 80.0), 2, "in front of the wall, farther than the near actor");
        assert_eq!(insert_at(&list, eye, Vec3::Z * 10.0, 10.0), 3);
    }

    #[test]
    fn slots_match_sequential_insertions() {
        for n in [0, 1, 7, 64] {
            for a in [0, 1, 8, 257] {
                let (nodes, actors) = sample(n, a);
                let mut slots = Vec::new();
                actor_slots(&nodes, &actors, Vec3::ZERO, &mut slots);
                assert_eq!(slots, reference(&nodes, &actors));
            }
        }
    }

    fn sample(n: usize, a: usize) -> (Vec<RankedNode>, Vec<ActorParts>) {
        let key = (Entity::PLACEHOLDER, MainEntity::from(Entity::PLACEHOLDER));
        let nodes = (0..n).map(|i| (i, key, SortedBspNode { node: i, plane: Vec4::new(1.0, 0.0, 0.0, (n - i) as f32) })).collect();
        let actors = (0..a).map(|i| (((a - i) / 4) as f32, Vec3::X * ((i * 37) % (n + 2)) as f32, Vec::new())).collect();
        (nodes, actors)
    }

    fn reference(nodes: &[RankedNode], actors: &[ActorParts]) -> Vec<(usize, usize)> {
        let mut keys = Vec::new();
        insert_sequentially(nodes, actors, &mut Vec::new(), &mut keys);
        keys.into_iter().enumerate().filter_map(|(i, key)| key.map(|k| (i, k)))
            .enumerate().map(|(prior, (i, k))| (i - prior, k)).collect()
    }

    fn insert_sequentially(nodes: &[RankedNode], actors: &[ActorParts], list: &mut Vec<Entry>, keys: &mut Vec<Option<usize>>) {
        list.clear();
        keys.clear();
        list.extend(nodes.iter().map(|&(_, _, node)| Entry::Node(node)));
        keys.resize(nodes.len(), None);
        for (i, &(distance, center, _)) in actors.iter().enumerate() {
            let at = insert_at(list, Vec3::ZERO, center, distance);
            list.insert(at, Entry::Actor { distance });
            keys.insert(at, Some(i));
        }
    }

    #[test]
    #[ignore = "CPU timing probe"]
    fn ordering_cpu_probe() {
        use std::{hint::black_box, time::Instant};
        let map: FxHashMap<_, _> = (0..4096usize).map(|id| (id, id)).collect();
        let shared = Arc::new(map);
        let start = Instant::now();
        for _ in 0..1000 { black_box((*shared).clone()); }
        let old = start.elapsed();
        let start = Instant::now();
        for _ in 0..1000 { black_box(shared.clone()); }
        eprintln!("1000 rank copies {old:?} -> {:?}", start.elapsed());
        for (n, a) in [(0, 256), (32, 128), (128, 1024)] {
            let (nodes, actors) = sample(n, a);
            let mut slots = Vec::new();
            let (mut list, mut keys) = (Vec::new(), Vec::new());
            let start = Instant::now();
            for _ in 0..100 {
                insert_sequentially(&nodes, &actors, &mut list, &mut keys);
                black_box(&keys);
            }
            let old = start.elapsed();
            let start = Instant::now();
            for _ in 0..100 {
                actor_slots(&nodes, &actors, Vec3::ZERO, &mut slots);
                black_box(&slots);
            }
            eprintln!("{n} nodes {a} actors, 100 iterations {old:?} -> {:?}", start.elapsed());
        }
    }

    #[test]
    fn the_walk_lists_the_far_side_first() {
        let mut model = crate::world::view::two_zone_model();
        model.nodes[0].coplanar = None;
        let wanted = WantedNodes::new(&model, FxHashSet::from_iter([0]));
        assert_eq!(back_to_front(&model, [0.0, 0.0, 10.0], &wanted), [0]);
        model.nodes.push(p2_assets::BspNode { plane: [0.0, 0.0, 1.0, 50.0], ..model.nodes[0] });
        model.nodes[0].front = Some(1);
        let wanted = WantedNodes::new(&model, FxHashSet::from_iter([0, 1]));
        assert_eq!(back_to_front(&model, [0.0, 0.0, -10.0], &wanted), [1, 0], "eye below both planes: the upper node is farther");
        assert_eq!(back_to_front(&model, [0.0, 0.0, 100.0], &wanted), [0, 1], "eye above both: the lower node is farther");
    }

    fn item(id: u32, sorting_info: TransparentSortingInfo3d) -> (ItemKey, Transparent3d) {
        let entity = Entity::from_raw_u32(id).unwrap();
        let key = (entity, MainEntity::from(entity));
        let item = Transparent3d {
            sorting_info,
            distance: -1.0,
            pipeline: bevy::render::render_resource::CachedRenderPipelineId::INVALID,
            entity: key,
            draw_function: bevy::render::render_phase::DrawFunctionId(0),
            batch_range: 0..1,
            extra_index: bevy::render::render_phase::PhaseItemExtraIndex::None,
            indexed: false,
        };
        (key, item)
    }

    #[test]
    fn camera_rank_reuse_requires_the_same_bsp_origin_and_eye() {
        let mut order = TranslucentOrder::default();
        let [main, mirror, other] = [1, 2, 3].map(|i| Entity::from_raw_u32(i).unwrap());
        let before = RankInputs { model: Some(1), origin: Vec3::ZERO, sky_place: Some((Vec3::Y, Quat::IDENTITY)), eyes: vec![(main, Vec3::ZERO), (mirror, Vec3::X)] };
        let count = std::cell::Cell::new(0);
        let rank = |_| {
            count.set(count.get() + 1);
            Arc::new(FxHashMap::default())
        };
        (order.ranks, order.sky_ranks) = order.view_ranks(None, &before, rank);
        assert_eq!(count.get(), 3);
        let mut after = RankInputs { model: before.model, origin: before.origin, sky_place: before.sky_place, eyes: vec![(main, Vec3::ZERO), (other, Vec3::ZERO), (mirror, Vec3::Z)] };
        let (ranks, sky) = order.view_ranks(Some(&before), &after, rank);
        assert_eq!(count.get(), 4);
        assert!(Arc::ptr_eq(&ranks[&main], &order.ranks[&main]));
        assert!(Arc::ptr_eq(&ranks[&main], &ranks[&other]));
        assert!(Arc::ptr_eq(&sky.unwrap(), order.sky_ranks.as_ref().unwrap()));
        after.origin = Vec3::Z;
        order.view_ranks(Some(&before), &after, rank);
        assert_eq!(count.get(), 7);
        after.origin = Vec3::ZERO;
        after.model = Some(2);
        order.view_ranks(Some(&before), &after, rank);
        assert_eq!(count.get(), 10);
    }

    #[test]
    fn an_empty_view_is_skipped_and_the_next_view_is_ordered() {
        let order = TranslucentOrder::default();
        let mut partition = Partition::default();
        let mut empty = SortedRenderPhase::<Transparent3d>::default();
        order_phase(&mut empty, &order, Vec3::ZERO, None, &|_| None, &mut partition);
        assert!(empty.items.is_empty());

        let sorted = |z: f32| TransparentSortingInfo3d::Sorted { mesh_center: Vec3::Z * z, depth_bias: 0.0 };
        let mut phase = SortedRenderPhase::<Transparent3d>::default();
        phase.items.extend([item(1, sorted(10.0)), item(2, TransparentSortingInfo3d::AlwaysOnTop), item(3, sorted(500.0))]);
        order_phase(&mut phase, &order, Vec3::ZERO, None, &|_| None, &mut partition);
        let drawn: Vec<_> = phase.items.values().map(|item| (item.entity.0.index_u32(), item.distance)).collect();
        assert_eq!(drawn, [(3, 0.0), (1, 1.0), (2, 2.0)]);
        assert!(partition.sky.is_empty() && partition.level.is_empty());
    }

    #[test]
    fn a_draw_sorts_by_where_it_is_now_not_where_it_was_queued() {
        let order = TranslucentOrder::default();
        let mut partition = Partition::default();
        let sorted = |z: f32| TransparentSortingInfo3d::Sorted { mesh_center: Vec3::Z * z, depth_bias: 0.0 };
        let mut phase = SortedRenderPhase::<Transparent3d>::default();
        phase.items.extend([item(1, sorted(10.0)), item(2, sorted(500.0))]);
        let moved = |entity: MainEntity| (entity.id().index_u32() == 1).then_some(Vec3::Z * 900.0);
        order_phase(&mut phase, &order, Vec3::ZERO, None, &moved, &mut partition);
        let drawn: Vec<_> = phase.items.values().map(|item| item.entity.0.index_u32()).collect();
        assert_eq!(drawn, [1, 2]);
    }
}
