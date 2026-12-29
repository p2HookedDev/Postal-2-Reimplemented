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
