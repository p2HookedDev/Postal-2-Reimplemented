use super::*;

#[test]
fn segment_cells_cover_the_corridor_once() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move |low: f32, high: f32| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        low + (high - low) * ((state >> 40) as f32 / 16_777_216.0)
    };
    for _ in 0..300 {
        let (a, b) = ([random(-3000.0, 3000.0), random(-3000.0, 3000.0)], [random(-3000.0, 3000.0), random(-3000.0, 3000.0)]);
        let pad = random(0.0, 600.0);
        let cells: Vec<(i32, i32)> = segment_cells(a, b, pad, CELL).collect();
        let mut unique = cells.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), cells.len(), "repeats");
        for k in 0..=64 {
            let t = k as f32 / 64.0;
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            for q in [[p[0] - pad, p[1] - pad], [p[0] + pad, p[1] + pad], [p[0] - pad, p[1] + pad], [p[0] + pad, p[1] - pad], p] {
                assert!(unique.binary_search(&(cell(q[0]), cell(q[1]))).is_ok(), "{a:?} {b:?} {pad}: {q:?} missed");
            }
        }
    }
    let diagonal: Vec<_> = segment_cells([0.0, 0.0], [10_000.0, 10_000.0], 0.0, CELL).collect();
    assert!(diagonal.len() < 200, "{}", diagonal.len());
}

fn found(hash: &mut CollisionHash, at: [f32; 2]) -> Vec<ObjectId> {
    hash.near(at, at, Gather::All).into_iter().map(|e| e.actor).collect()
}

fn entries(hash: &CollisionHash, actor: ObjectId) -> usize {
    [&hash.traced, &hash.static_world].into_iter().flat_map(|grid| grid.cells.values().flatten().chain(&grid.always)).filter(|&&a| a == actor).count()
}

#[test]
fn wide_actors_fill_the_cells_they_cover() {
    let mut hash = CollisionHash::default();
    let (wide, huge) = (ObjectId(1), ObjectId(2));
    hash.insert(wide, [0.0; 3].into(), 1000.0, Layer::Traced);
    hash.insert(huge, [0.0; 3].into(), 5000.0, Layer::Traced);
    assert!(found(&mut hash, [990.0, -990.0]).contains(&wide));
    assert!(!found(&mut hash, [3000.0, 0.0]).contains(&wide));
    assert!(found(&mut hash, [100_000.0, 0.0]).contains(&huge));
}

#[test]
fn relocated_actors_leave_their_old_cells() {
    let mut hash = CollisionHash::default();
    for (actor, radius) in [(ObjectId(1), 50.0), (ObjectId(2), 1000.0)] {
        hash.insert(actor, [0.0; 3].into(), radius, Layer::Traced);
        assert!(hash.insert(actor, [10_000.0, 10_000.0, 0.0].into(), radius, Layer::Traced));
        assert!(found(&mut hash, [10_000.0, 10_000.0]).contains(&actor));
        assert!(!found(&mut hash, [0.0, 0.0]).contains(&actor));
    }
    let huge = ObjectId(3);
    hash.insert(huge, [0.0; 3].into(), 5000.0, Layer::Traced);
    hash.insert(huge, [0.0; 3].into(), 50.0, Layer::Traced);
    assert!(!found(&mut hash, [100_000.0, 0.0]).contains(&huge));
    assert_eq!(entries(&hash, huge), 1);
}

#[test]
fn removed_actors_are_not_found() {
    let mut hash = CollisionHash::default();
    let (narrow, wide, huge) = (ObjectId(1), ObjectId(2), ObjectId(3));
    hash.insert(narrow, [0.0; 3].into(), 50.0, Layer::Traced);
    hash.insert(wide, [0.0; 3].into(), 1000.0, Layer::Traced);
    hash.insert(huge, [0.0; 3].into(), 5000.0, Layer::Traced);
    for actor in [narrow, wide, huge, ObjectId(4)] {
        hash.remove(actor);
    }
    assert!(found(&mut hash, [0.0, 0.0]).is_empty());
    assert_eq!(entries(&hash, wide), 0);
}

#[test]
fn unchanged_relocate_keeps_one_entry() {
    let mut hash = CollisionHash::default();
    let actor = ObjectId(1);
    assert!(hash.insert(actor, [10.0, 10.0, 0.0].into(), 50.0, Layer::Traced));
    assert!(!hash.insert(actor, [20.0, 30.0, 5.0].into(), 50.0, Layer::Traced));
    assert_eq!(entries(&hash, actor), 1);
    assert_eq!(found(&mut hash, [0.0, 0.0]), [actor]);
}

#[test]
fn a_box_of_many_cells_finds_what_its_cells_hold() {
    let (mut few, mut many) = (CollisionHash::default(), CollisionHash::default());
    for (actor, x, radius) in [(1, 0.0, 50.0), (2, 600.0, 50.0), (3, 5000.0, 50.0), (4, 900.0, 1000.0), (5, 0.0, 5000.0)] {
        few.insert(ObjectId(actor), [x, 0.0, 0.0].into(), radius, Layer::Traced);
        many.insert(ObjectId(actor), [x, 0.0, 0.0].into(), radius, Layer::Traced);
    }
    for n in 0..40 {
        many.insert(ObjectId(100 + n), [100_000.0 + n as f32 * 1000.0, 100_000.0, 0.0].into(), 50.0, Layer::Traced);
    }
    let sorted = |hash: &mut CollisionHash| {
        let mut actors: Vec<ObjectId> = hash.near([0.0, 0.0], [256.0, 256.0], Gather::All).into_iter().map(|e| e.actor).collect();
        actors.sort_unstable();
        actors
    };
    assert_eq!(sorted(&mut few), sorted(&mut many));
}

#[test]
fn traced_gathers_leave_out_the_static_world_layer_alone() {
    let mut hash = CollisionHash::default();
    let (pawn, wall, huge_wall, prop) = (ObjectId(1), ObjectId(2), ObjectId(3), ObjectId(4));
    hash.insert(pawn, [10.0, 10.0, 0.0].into(), 50.0, Layer::Traced);
    hash.insert(wall, [300.0, 10.0, 0.0].into(), 50.0, Layer::StaticWorld);
    hash.insert(huge_wall, [0.0; 3].into(), 5000.0, Layer::StaticWorld);
    hash.insert(prop, [600.0, 10.0, 0.0].into(), 1000.0, Layer::Traced);
    let actors = |entries: Vec<Entry>| {
        let mut actors: Vec<ObjectId> = entries.into_iter().map(|e| e.actor).collect();
        actors.sort_unstable();
        actors
    };
    assert_eq!(actors(hash.near([0.0, 0.0], [400.0, 20.0], Gather::All)), [pawn, wall, huge_wall, prop]);
    assert_eq!(actors(hash.near([0.0, 0.0], [400.0, 20.0], Gather::Traced)), [pawn, prop]);
    assert_eq!(actors(hash.near([-1e6, -1e6], [1e6, 1e6], Gather::Traced)), [pawn, prop]);
    assert_eq!(actors(hash.near_segment([0.0, 10.0], [400.0, 10.0], 0.0)), [pawn, prop]);
    hash.insert(wall, [300.0, 10.0, 0.0].into(), 50.0, Layer::Traced);
    assert_eq!(actors(hash.near_segment([0.0, 10.0], [400.0, 10.0], 0.0)), [pawn, wall, prop]);
    assert_eq!(entries(&hash, wall), 1);
}
