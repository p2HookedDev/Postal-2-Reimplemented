use super::*;

fn floor() -> TriangleTree {
    let cell = |x: f32, y: f32| [[x * 100.0, y * 100.0, 0.0], [x * 100.0 + 100.0, y * 100.0, 0.0], [x * 100.0, y * 100.0 + 100.0, 0.0]];
    let triangles: Vec<[[f32; 3]; 3]> = (0..64).flat_map(|y| (0..64).map(move |x| cell(x as f32, y as f32))).collect();
    TriangleTree::new(&triangles)
}

fn visits(tree: &TriangleTree, start: Vector, end: Vector, next_limit: f32) -> Vec<usize> {
    let mut visited = Vec::new();
    tree.along(start, end, 1.0, |triangle| {
        visited.push(triangle);
        next_limit
    });
    visited
}

#[test]
fn a_segment_visits_few_triangles() {
    let tree = floor();
    let drop = visits(&tree, Vector::new(3210.0, 3240.0, 50.0), Vector::new(3210.0, 3240.0, -50.0), 1.0);
    assert!(drop.contains(&(32 * 64 + 32)) && drop.len() < 256, "{} triangles", drop.len());
    let run = visits(&tree, Vector::new(-100.0, 3250.0, 0.5), Vector::new(6500.0, 3250.0, 0.5), 1.0);
    assert!((64..1024).contains(&run.len()), "{} triangles", run.len());
}

#[test]
fn the_nearest_leaf_comes_first_and_the_limit_ends_the_walk() {
    let tree = floor();
    let visited = visits(&tree, Vector::new(-100.0, 3250.0, 0.5), Vector::new(6500.0, 3250.0, 0.5), 0.0);
    assert!((1..=LEAF_TRIANGLES).contains(&visited.len()), "{visited:?}");
    assert!(visited.iter().all(|triangle| triangle % 64 < 10), "{visited:?}");
}

#[test]
fn long_walls_across_a_floor_leave_drops_beside_them_a_short_walk() {
    let cell = |x: f32, y: f32| [[x * 100.0, y * 100.0, 0.0], [x * 100.0 + 100.0, y * 100.0, 0.0], [x * 100.0, y * 100.0 + 100.0, 0.0]];
    let wall = |y: f32| [[0.0, y, 500.0], [6400.0, y, 500.0], [0.0, y, 900.0]];
    let mut triangles: Vec<[[f32; 3]; 3]> = (0..64).flat_map(|y| (0..64).map(move |x| cell(x as f32, y as f32))).collect();
    triangles.extend((0..256).map(|wall_at| wall(wall_at as f32 * 25.0 + 12.0)));
    let tree = TriangleTree::new(&triangles);
    let walked: usize = (0..64).map(|drop| visits(&tree, Vector::new(drop as f32 * 100.0 + 31.0, 3205.0, 300.0), Vector::new(drop as f32 * 100.0 + 31.0, 3205.0, -50.0), 1.0).len()).sum();
    assert!(walked < 64 * 4, "{walked} triangles for 64 drops");
}

#[test]
fn a_segment_off_the_boxes_visits_nothing() {
    let tree = floor();
    assert!(visits(&tree, Vector::new(-50.0, -50.0, 50.0), Vector::new(-50.0, -50.0, -50.0), 1.0).is_empty());
    assert!(visits(&tree, Vector::new(100.0, 100.0, 2.0), Vector::new(200.0, 100.0, 2.0), 1.0).is_empty());
    assert!(!visits(&tree, Vector::new(150.0, 150.0, 0.0), Vector::new(250.0, 150.0, 0.0), 1.0).is_empty());
    assert!(TriangleTree::new::<3>(&[]).nodes.is_empty());
    assert!(visits(&TriangleTree::new::<3>(&[]), Vector::ZERO, Vector::new(1.0, 1.0, 1.0), 1.0).is_empty());
}

#[test]
fn a_segment_meets_a_box_it_passes_within_a_unit_of() {
    let (min, max) = (Vector::new(0.0, 0.0, 0.0), Vector::new(10.0, 10.0, 10.0));
    assert!(segment_near_box(Vector::new(-5.0, 5.0, 5.0), Vector::new(15.0, 5.0, 5.0), min, max));
    assert!(segment_near_box(Vector::new(-5.0, 10.5, 5.0), Vector::new(15.0, 10.5, 5.0), min, max));
    assert!(!segment_near_box(Vector::new(-5.0, 12.0, 5.0), Vector::new(15.0, 12.0, 5.0), min, max));
    assert!(!segment_near_box(Vector::new(-20.0, 5.0, 5.0), Vector::new(-5.0, 5.0, 5.0), min, max));
    assert!(segment_near_box(Vector::new(5.0, 5.0, 5.0), Vector::new(5.0, 5.0, 5.0), min, max));
    assert!(!segment_near_box(Vector::new(-5.0, 5.0, 5.0), Vector::new(15.0, 5.0, 5.0), Bounds::EMPTY.min, Bounds::EMPTY.max));
}
