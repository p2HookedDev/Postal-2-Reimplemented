use p2_math::{Bounds, Vector};

const LEAF_TRIANGLES: usize = 8;
const BINS: usize = 12;
const STEP_COST: f32 = 1.0;
/// Below this depth the split picks the cheapest walk; deeper ones halve, so every walk fits in `STACK`.
const CHEAPEST_DEPTH: usize = 64;
const STACK: usize = 128;

const SEGMENT_MARGIN: f32 = 1.0;

#[derive(Debug, Clone, Copy)]
struct Node {
    bounds: Bounds,
    first: u32,
    count: u32,
}

fn box_entry(bounds: Bounds, start: Vector, inverse: [f32; 3], limit: f32) -> Option<f32> {
    let (mut enter, mut exit) = (0.0_f32, limit);
    for i in 0..3 {
        let a = (bounds.min[i] - SEGMENT_MARGIN - start[i]) * inverse[i];
        let b = (bounds.max[i] + SEGMENT_MARGIN - start[i]) * inverse[i];
        enter = enter.max(a.min(b));
        exit = exit.min(a.max(b));
    }
    (enter <= exit).then_some(enter)
}

pub fn segment_near_box(start: Vector, end: Vector, min: Vector, max: Vector) -> bool {
    let inverse = [0, 1, 2].map(|i| 1.0 / (end[i] - start[i]));
    min[0] <= max[0] && box_entry(Bounds { min, max }, start, inverse, 1.0).is_some()
}

#[derive(Debug, Clone, Default)]
pub struct TriangleTree {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

impl TriangleTree {
    pub fn new<const CORNERS: usize>(triangles: &[[[f32; 3]; CORNERS]]) -> Self {
        let mut tree = Self { nodes: Vec::new(), order: (0..triangles.len() as u32).collect() };
        if !triangles.is_empty() {
            let boxes: Vec<Bounds> = triangles.iter().map(|corners| Bounds::from_points(corners.iter().map(|&corner| Vector::from(corner)))).collect();
            tree.build(&boxes, 0, triangles.len(), 0);
        }
        tree
    }

    /// Fits every box to the triangles again, children before parents (a child always follows its parent).
    pub(crate) fn refit<const CORNERS: usize>(&mut self, triangles: &[[[f32; 3]; CORNERS]]) {
        for index in (0..self.nodes.len()).rev() {
            let Node { first, count, .. } = self.nodes[index];
            self.nodes[index].bounds = if count == 0 {
                self.nodes[index + 1].bounds.union(self.nodes[first as usize].bounds)
            } else {
                let leaf = &self.order[first as usize..(first + count) as usize];
                leaf.iter().fold(Bounds::EMPTY, |all, &triangle| all.union(Bounds::from_points(triangles[triangle as usize].iter().map(|&corner| Vector::from(corner)))))
            };
        }
    }

    pub(crate) fn root_box(&self) -> Option<Bounds> {
        self.nodes.first().map(|root| root.bounds)
    }

    fn build(&mut self, boxes: &[Bounds], first: usize, count: usize, depth: usize) {
        let bounds = self.order[first..first + count].iter().fold(Bounds::EMPTY, |all, &triangle| all.union(boxes[triangle as usize]));
        let index = self.nodes.len();
        self.nodes.push(Node { bounds, first: first as u32, count: count as u32 });
        let Some(left) = split(&mut self.order[first..first + count], boxes, bounds, depth) else { return };
        self.build(boxes, first, left, depth + 1);
        self.nodes[index].first = self.nodes.len() as u32;
        self.nodes[index].count = 0;
        self.build(boxes, first + left, count - left, depth + 1);
    }

    pub fn any(&self, min: Vector, max: Vector, mut visit: impl FnMut(usize) -> bool) -> bool {
        let mut stack = [0u32; STACK];
        let mut top = usize::from(!self.nodes.is_empty());
        while top > 0 {
            top -= 1;
            let index = stack[top];
            let node = &self.nodes[index as usize];
            if !node.bounds.overlaps(Bounds { min, max }) {
                continue;
            }
            if node.count == 0 {
                stack[top] = node.first;
                stack[top + 1] = index + 1;
                top += 2;
            } else {
                let first = node.first as usize;
                for &triangle in &self.order[first..first + node.count as usize] {
                    if visit(triangle as usize) {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn along(&self, start: Vector, end: Vector, limit: f32, mut visit: impl FnMut(usize) -> f32) {
        self.along_slots(start, end, limit, |slot| visit(self.order[slot] as usize));
    }

    pub fn order(&self) -> &[u32] {
        &self.order
    }

    pub fn along_slots(&self, start: Vector, end: Vector, limit: f32, visit: impl FnMut(usize) -> f32) {
        self.walk(start, end, limit, |bounds| bounds, visit);
    }

    pub fn along_swept(&self, start: Vector, end: Vector, extent: Vector, limit: f32, mut visit: impl FnMut(usize) -> f32) {
        self.walk(start, end, limit, |bounds| Bounds { min: bounds.min - extent, max: bounds.max + extent }, |slot| visit(self.order[slot] as usize));
    }

    fn walk(&self, start: Vector, end: Vector, mut limit: f32, grown: impl Fn(Bounds) -> Bounds, mut visit: impl FnMut(usize) -> f32) {
        let inverse = [0, 1, 2].map(|i| 1.0 / (end[i] - start[i]));
        let entry = |node: u32, limit: f32| box_entry(grown(self.nodes[node as usize].bounds), start, inverse, limit).map(|time| (node, time));
        if self.nodes.is_empty() {
            return;
        }
        let Some(root) = entry(0, limit) else { return };
        let mut stack = [root; STACK];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let (index, time) = stack[top];
            if time > limit {
                continue;
            }
            let node = &self.nodes[index as usize];
            if node.count == 0 {
                let (a, b) = (entry(index + 1, limit), entry(node.first, limit));
                let [near, far] = if b.is_some_and(|b| a.is_none_or(|a| b.1 < a.1)) { [b, a] } else { [a, b] };
                for child in [far, near].into_iter().flatten() {
                    stack[top] = child;
                    top += 1;
                }
            } else {
                let first = node.first as usize;
                for slot in first..first + node.count as usize {
                    limit = visit(slot);
                }
            }
        }
    }
}

fn half_area(bounds: Bounds) -> f32 {
    let [x, y, z] = [0, 1, 2].map(|axis| bounds.max[axis] - bounds.min[axis]);
    x * y + y * z + z * x
}

fn box_middle(bounds: Bounds) -> Vector {
    (bounds.min + bounds.max) * 0.5
}

fn split(triangles: &mut [u32], boxes: &[Bounds], bounds: Bounds, depth: usize) -> Option<usize> {
    let count = triangles.len();
    let centres = Bounds::from_points(triangles.iter().map(|&triangle| box_middle(boxes[triangle as usize])));
    let bin_of = |triangle: u32, axis: usize| {
        let (low, size) = (centres.min[axis], centres.max[axis] - centres.min[axis]);
        (((box_middle(boxes[triangle as usize])[axis] - low) / size * BINS as f32) as usize).min(BINS - 1)
    };
    let mut cheapest: Option<(f32, usize, usize)> = None;
    for axis in (0..3).filter(|&axis| depth < CHEAPEST_DEPTH && centres.max[axis] > centres.min[axis]) {
        let mut bins = [(0, Bounds::EMPTY); BINS];
        for &triangle in triangles.iter() {
            let bin = &mut bins[bin_of(triangle, axis)];
            *bin = (bin.0 + 1, bin.1.union(boxes[triangle as usize]));
        }
        let mut above = [0.0; BINS];
        let (mut held, mut held_box) = (0, Bounds::EMPTY);
        for bin in (1..BINS).rev() {
            (held, held_box) = (held + bins[bin].0, held_box.union(bins[bin].1));
            above[bin] = if held > 0 { held as f32 * half_area(held_box) } else { 0.0 };
        }
        let (mut held, mut held_box) = (0, Bounds::EMPTY);
        for bin in 0..BINS - 1 {
            (held, held_box) = (held + bins[bin].0, held_box.union(bins[bin].1));
            let cost = held as f32 * half_area(held_box) + above[bin + 1];
            if held > 0 && held < count && cheapest.is_none_or(|(least, ..)| cost < least) {
                cheapest = Some((cost, axis, bin));
            }
        }
    }
    if let Some((cost, axis, last)) = cheapest {
        if count <= LEAF_TRIANGLES && count as f32 <= STEP_COST + cost / half_area(bounds).max(f32::MIN_POSITIVE) {
            return None;
        }
        let mut left = 0;
        for at in 0..count {
            if bin_of(triangles[at], axis) <= last {
                triangles.swap(at, left);
                left += 1;
            }
        }
        return Some(left);
    }
    if count <= LEAF_TRIANGLES {
        return None;
    }
    let axis = (0..3).fold(0, |longest, axis| if centres.max[axis] - centres.min[axis] > centres.max[longest] - centres.min[longest] { axis } else { longest });
    let half = count / 2;
    triangles.select_nth_unstable_by(half, |&a, &b| box_middle(boxes[a as usize])[axis].total_cmp(&box_middle(boxes[b as usize])[axis]));
    Some(half)
}

#[cfg(test)]
mod tests {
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
}
