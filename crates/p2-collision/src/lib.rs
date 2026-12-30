#![forbid(unsafe_code)]

use std::borrow::Borrow;

use p2_assets::{BspNode, Model, StaticMesh, Terrain, poly_flags};
use p2_math::{Bounds, Plane, Rotator, Vector};

mod extent;
mod fast_line;
mod primitive;
mod reach;
mod static_world;
mod sweep;
mod tree;
pub use extent::{BspHulls, box_check, point_check, point_overlaps, point_solid};
pub use fast_line::fast_line_check;
pub use reach::{light_zones, radius_multiplier, zone_hops};
pub use primitive::{CYLINDER_PULL_BACK, Primitive, cylinder_contact, line_pull_back_units, pull_back, pull_back_units, segment_cylinder, world_to_local};
pub use static_world::{LineOverlay, LineShape, LineSource, StaticCylinder, StaticShape, StaticWorld, Struck, HitSurface, segment_cells};
pub use tree::{TriangleTree, segment_near_box};
pub use sweep::{box_overlaps_triangle, mesh_box_check, mesh_box_check_at, mesh_box_overlaps, terrain_box_check, triangle_reaches};
const NOT_CSG: u8 = 0x21;
const MAX_TREE_DEPTH: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub time: f32,
    pub location: Vector,
    pub normal: Vector,
}

fn walk(model: &Model, point: Vector, on_plane: PlaneSide) -> impl Iterator<Item = (&BspNode, bool)> {
    let classify = move |n: &BspNode| {
        let distance = Plane::from(n.plane).distance(point);
        match on_plane {
            PlaneSide::Front => distance >= 0.0,
            PlaneSide::Back => distance > 0.0,
        }
    };
    let first = model.nodes.first().map(|n| (n, classify(n)));
    std::iter::successors(first, move |&(n, front)| {
        let next = model.nodes.get(child(n, PlaneSide::of(front))?)?;
        Some((next, classify(next)))
    })
    .take(model.nodes.len())
}

pub fn point_zone(model: &Model, point: Vector) -> u8 {
    if model.zones.is_empty() {
        return 0;
    }
    walk(model, point, PlaneSide::Front).last().map_or(0, |(n, front)| n.zones[usize::from(front)])
}

pub fn point_leaf(model: &Model, point: Vector) -> Option<usize> {
    let leaf = walk(model, point, PlaneSide::Front).last().map_or(-1, |(n, front)| n.leaves[usize::from(front)]);
    usize::try_from(leaf).ok().filter(|&leaf| leaf < model.leaves.len())
}

pub fn box_zones(model: &Model, min: Vector, max: Vector) -> Vec<u8> {
    let mut seen = [0u64; 4];
    each_box_leaf(model, min, max, |leaf| {
        if let Ok(zone) = u8::try_from(model.leaves[leaf].zone) {
            seen[usize::from(zone / 64)] |= 1 << (zone % 64);
        }
    });
    (0..=u8::MAX).filter(|&zone| seen[usize::from(zone / 64)] >> (zone % 64) & 1 != 0).collect()
}

pub fn box_leaves(model: &Model, min: Vector, max: Vector) -> Vec<usize> {
    let mut leaves = Vec::new();
    each_box_leaf(model, min, max, |leaf| leaves.push(leaf));
    leaves
}

thread_local! {
    static LEAF_STACK: std::cell::Cell<Vec<usize>> = const { std::cell::Cell::new(Vec::new()) };
}

fn each_box_leaf(model: &Model, min: Vector, max: Vector, mut found: impl FnMut(usize)) {
    let (center, extent) = ((min + max) * 0.5, (max - min) * 0.5);
    let mut stack = LEAF_STACK.take();
    stack.clear();
    if !model.nodes.is_empty() {
        stack.push(0);
    }
    let mut visits = 0;
    while let Some(i) = stack.pop().filter(|_| visits < model.nodes.len()) {
        visits += 1;
        let Some(n) = model.nodes.get(i) else { continue };
        let plane = Plane::from(n.plane);
        let (dist, reach) = (plane.distance(center), extent_reach(plane.normal, extent));
        for (side, touches) in [(PlaneSide::Back, dist - reach < 0.0), (PlaneSide::Front, dist + reach >= 0.0)] {
            match (touches, child(n, side)) {
                (false, _) => {}
                (true, Some(child)) => stack.push(child),
                (true, None) => {
                    if let Some(leaf) = usize::try_from(n.leaves[side as usize]).ok().filter(|&leaf| leaf < model.leaves.len()) {
                        found(leaf);
                    }
                }
            }
        }
    }
    LEAF_STACK.set(stack);
}

fn extent_reach(normal: Vector, extent: Vector) -> f32 {
    extent.x * normal.x.abs() + extent.y * normal.y.abs() + extent.z * normal.z.abs()
}

pub fn is_sky(model: &Model, node: usize) -> bool {
    model.nodes.get(node).and_then(|node| model.surfaces.get(node.surface)).is_some_and(|surface| surface.poly_flags & poly_flags::FAKE_BACKDROP != 0)
}

pub fn line_check(model: &Model, start: Vector, end: Vector) -> Option<Hit> {
    line_check_node(model, start, end).map(|(hit, _)| hit)
}

pub fn line_check_node(model: &Model, start: Vector, end: Vector) -> Option<(Hit, Option<usize>)> {
    if model.nodes.is_empty() {
        return None;
    }
    let (a, b) = (LinePoint { at: start, time: 0.0 }, LinePoint { at: end, time: 1.0 });
    let entry = Entry { normal: Vector::new(0.0, 0.0, 1.0), node: None };
    let (time, entry) = check(model, 0, model.root_outside, a, b, entry, model.nodes.len().min(MAX_TREE_DEPTH))?;
    Some((Hit { time, location: start.lerp(end, time), normal: entry.normal }, entry.node))
}

pub fn coplanar_node_at(model: &Model, node: usize, point: Vector) -> Option<usize> {
    std::iter::successors(Some(node), |&i| model.nodes.get(i)?.coplanar).take(model.nodes.len()).find(|&i| polygon_holds(model, i, point))
}

/// 0 is a polygon without a material. `None` means no polygon holds `point`.
pub fn coplanar_material(model: &Model, node: usize, point: Vector) -> Option<i32> {
    let node = coplanar_node_at(model, node, point)?;
    Some(model.surfaces.get(model.nodes.get(node)?.surface)?.material)
}

fn polygon_holds(model: &Model, index: usize, point: Vector) -> bool {
    let Some(node) = model.nodes.get(index) else { return false };
    let [x, y, z, _] = model.surfaces.get(node.surface).map_or([0.0; 4], |surface| surface.plane);
    let normal = Vector::new(x, y, z);
    let corner = |i: usize| model.verts.get(node.vert_pool.checked_add(i)?).and_then(|vert| model.points.get(vert.point)).map(|&p| Vector::from(p));
    let count = usize::from(node.num_vertices);
    if count == 0 {
        return true;
    }
    let Some(mut previous) = corner(count - 1) else { return false };
    let mut side = 0.0;
    for i in 0..count {
        let Some(current) = corner(i) else { return false };
        let distance = normal.cross(current - previous).dot(point - current);
        if (distance < 0.0 && side > 0.0) || (distance > 0.0 && side < 0.0) {
            return false;
        }
        side = distance;
        previous = current;
    }
    true
}

#[derive(Clone, Copy)]
enum PlaneSide {
    Back,
    Front,
}

impl PlaneSide {
    fn of(front: bool) -> Self {
        if front { Self::Front } else { Self::Back }
    }
}

fn child_outside(node: &BspNode, side: PlaneSide, outside: bool) -> bool {
    let csg = node.num_vertices != 0 && node.node_flags & NOT_CSG == 0;
    match side {
        PlaneSide::Front => outside || csg,
        PlaneSide::Back => outside && !csg,
    }
}

fn child(node: &BspNode, side: PlaneSide) -> Option<usize> {
    match side {
        PlaneSide::Front => node.front,
        PlaneSide::Back => node.back,
    }
}

#[derive(Clone, Copy)]
struct LinePoint {
    at: Vector,
    time: f32,
}

#[derive(Clone, Copy)]
struct Entry {
    normal: Vector,
    node: Option<usize>,
}

fn check(model: &Model, index: usize, outside: bool, a: LinePoint, b: LinePoint, entry: Entry, depth: usize) -> Option<(f32, Entry)> {
    let node = model.nodes.get(index).filter(|_| depth > 0)?;
    let (da, db) = (Plane::from(node.plane).distance(a.at), Plane::from(node.plane).distance(b.at));
    let descend = |side: PlaneSide, a: LinePoint, b: LinePoint, entry: Entry| {
        let outside = child_outside(node, side, outside);
        match child(node, side) {
            Some(next) => check(model, next, outside, a, b, entry, depth - 1),
            None => (!outside).then_some((a.time, entry)),
        }
    };
    if da >= 0.0 && db >= 0.0 {
        return descend(PlaneSide::Front, a, b, entry);
    }
    if da < 0.0 && db < 0.0 {
        return descend(PlaneSide::Back, a, b, entry);
    }
    let t = da / (da - db);
    let mid = LinePoint { at: a.at.lerp(b.at, t), time: a.time + (b.time - a.time) * t };
    let near_front = da >= 0.0;
    let [x, y, z, _] = node.plane;
    let crossing = Entry { normal: if near_front { Vector::new(x, y, z) } else { Vector::new(-x, -y, -z) }, node: Some(index) };
    descend(PlaneSide::of(near_front), a, mid, entry).or_else(|| descend(PlaneSide::of(!near_front), mid, b, crossing))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sides {
    Both,
    FrontOnly,
}

fn terrain_ready(terrain: &Terrain) -> bool {
    terrain.vertices.len() == terrain.width * terrain.height && terrain.width >= 2 && terrain.height >= 2
}

pub fn terrain_line_check(terrain: &Terrain, start: Vector, end: Vector, sides: Sides) -> Option<Hit> {
    terrain_line_contact(terrain, start, end, sides).map(|(hit, _)| hit)
}

fn terrain_line_contact(terrain: &Terrain, start: Vector, end: Vector, sides: Sides) -> Option<(Hit, (usize, usize))> {
    terrain_first_hit(terrain, start, end, [0.0; 2], TIE_SLACK, |triangle| {
        let [a, b, c] = triangle.map(|i| Vector::from(terrain.vertices[i]));
        if sides == Sides::FrontOnly && !terrain_front(terrain, [a, b, c], end - start) {
            return None;
        }
        let t = segment_triangle(start, end, a, b, c)?;
        Some((t, facing(triangle_normal(a, b, c), start, end)))
    })
}

pub(crate) fn terrain_front(terrain: &Terrain, [a, b, c]: [Vector; 3], delta: Vector) -> bool {
    let up = triangle_normal(a, c, b);
    let front = if terrain.inverted { -up } else { up };
    front.dot(delta) < -1e-4
}

fn terrain_first_hit(terrain: &Terrain, start: Vector, end: Vector, extent: [f32; 2], row_slack: f32, hit: impl Fn([usize; 3]) -> Option<(f32, Vector)>) -> Option<(Hit, (usize, usize))> {
    if !terrain_ready(terrain) {
        return None;
    }
    let mut best: Option<(f32, (usize, usize, usize), Vector)> = None;
    for (entry, y, xs) in terrain_rows(terrain, start, end, extent) {
        if best.is_some_and(|(t, ..)| entry > t + row_slack) {
            break;
        }
        for x in xs {
            for (k, triangle) in terrain.quad_triangles(x, y).enumerate() {
                if let Some((t, normal)) = hit(triangle)
                    && best.is_none_or(|(best, key, _)| t.total_cmp(&best).then((y, x, k).cmp(&key)).is_lt())
                {
                    best = Some((t, (y, x, k), normal));
                }
            }
        }
    }
    best.map(|(time, (y, x, _), normal)| (Hit { time, location: start.lerp(end, time), normal }, (x, y)))
}

const CELL_MARGIN: f32 = 1e-3;

const TIE_SLACK: f32 = 1e-4;

fn terrain_rows(terrain: &Terrain, start: Vector, end: Vector, pad: [f32; 2]) -> impl Iterator<Item = (f32, usize, std::ops::RangeInclusive<usize>)> {
    let sizes = [terrain.width, terrain.height];
    let cell = |p: Vector| [0, 1].map(|k| (p[k] - terrain.location[k]) / terrain.scale[k] + (sizes[k] / 2) as f32);
    let ([ax, ay], [bx, by]) = (cell(start), cell(end));
    let [px, py] = [0, 1].map(|k| (pad[k] / terrain.scale[k]).abs() + CELL_MARGIN);
    let span = |low: f32, high: f32, size: usize| {
        let (low, high) = (low.floor().max(0.0), high.floor().min((size - 2) as f32));
        (low <= high).then_some(low as usize..=high as usize)
    };
    let finite = [ax, ay, bx, by, px, py].iter().all(|v| v.is_finite());
    let rows = span(ay.min(by) - py, ay.max(by) + py, terrain.height).filter(|_| finite);
    let (first, last) = rows.map_or((1, 0), |rows| (*rows.start(), *rows.end()));
    let (dx, dy) = (bx - ax, by - ay);
    (first..=last).map(move |i| if dy < 0.0 { first + last - i } else { i }).filter_map(move |y| {
        let (s0, s1) = if dy == 0.0 {
            (0.0, 1.0)
        } else {
            let (a, b) = ((y as f32 - py - ay) / dy, (y as f32 + 1.0 + py - ay) / dy);
            (a.min(b).max(0.0), a.max(b).min(1.0))
        };
        let (x0, x1) = (ax + s0 * dx, ax + s1 * dx);
        Some((s0, y, span(x0.min(x1) - px, x0.max(x1) + px, terrain.width)?))
    })
}

fn triangle_normal(a: Vector, b: Vector, c: Vector) -> Vector {
    let n = (b - a).cross(c - a);
    let length = n.size();
    if length > 0.0 { n / length } else { Vector::new(0.0, 0.0, 1.0) }
}

fn facing(normal: Vector, start: Vector, end: Vector) -> Vector {
    if normal.dot(end - start) > 0.0 { -normal } else { normal }
}

pub fn segment_triangle(start: Vector, end: Vector, a: Vector, b: Vector, c: Vector) -> Option<f32> {
    let direction = end - start;
    let (e1, e2) = (b - a, c - a);
    let p = direction.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-8 {
        return None;
    }
    let s = start - a;
    let u = s.dot(p) / det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = direction.dot(q) / det;
    if v >= 0.0 && u + v <= 1.0 {
        let t = e2.dot(q) / det;
        (0.0..=1.0).contains(&t).then_some(t)
    } else {
        None
    }
}
#[derive(Clone, Copy)]
pub enum MeshTrace {
    Line,
    Box,
}

impl MeshTrace {
    pub fn simple_model<'a>(self, mesh: &StaticMesh, model: Option<&'a Model>) -> Option<&'a Model> {
        model.filter(|_| match self {
            Self::Line => mesh.use_simple_line_collision,
            Self::Box => mesh.use_simple_box_collision,
        })
    }
}

pub fn static_mesh_collision(mesh: &StaticMesh, collision_model: Option<&Model>, trace: MeshTrace) -> (Vec<[[f32; 3]; 3]>, Vec<u32>) {
    if let Some(model) = trace.simple_model(mesh, collision_model) {
        return (model_triangles(model), Vec::new());
    }
    if mesh.collision_nodes == 0 {
        return (Vec::new(), Vec::new());
    }
    let corner = |i: u32| mesh.positions.get(i as usize).copied();
    let corners = |t: &[u32; 3]| Some([corner(t[0])?, corner(t[1])?, corner(t[2])?]);
    let triangles = mesh.collision_triangles.iter().filter_map(corners).collect();
    let slots = mesh.collision_triangles.iter().zip(&mesh.collision_materials).filter(|(t, _)| corners(t).is_some()).map(|(_, &slot)| slot).collect();
    (triangles, slots)
}

pub fn model_triangles(model: &Model) -> Vec<[[f32; 3]; 3]> {
    model_fans(model).flat_map(|(_, verts)| {
        p2_assets::fan_triangles(verts.len()).map(move |t| t.map(|i| model.points[verts[i].point]))
    }).collect()
}

pub fn model_triangle_heads(model: &Model) -> Vec<u32> {
    let heads = coplanar_heads(model);
    model_fans(model).flat_map(|(node, verts)| std::iter::repeat_n(heads[node], verts.len() - 2)).collect()
}

fn model_fans(model: &Model) -> impl Iterator<Item = (usize, &[p2_assets::Vert])> {
    model.nodes.iter().enumerate().filter_map(|(index, node)| {
        let verts = model.verts.get(node.vert_pool..)?.get(..usize::from(node.num_vertices))?;
        (verts.len() >= 3 && verts.iter().all(|v| v.point < model.points.len())).then_some((index, verts))
    })
}

fn coplanar_heads(model: &Model) -> Vec<u32> {
    let mut heads: Vec<u32> = (0..model.nodes.len() as u32).collect();
    let mut follows = vec![false; model.nodes.len()];
    for next in model.nodes.iter().filter_map(|node| node.coplanar) {
        if let Some(follows) = follows.get_mut(next) {
            *follows = true;
        }
    }
    for head in (0..model.nodes.len()).filter(|&node| !follows[node]) {
        let mut next = model.nodes[head].coplanar;
        while let Some(node) = next.filter(|&node| heads.get(node) == Some(&(node as u32))) {
            heads[node] = head as u32;
            next = model.nodes[node].coplanar;
        }
    }
    heads
}

#[derive(Debug, Clone)]
pub struct MeshCollision {
    triangles: Vec<[[f32; 3]; 3]>,
    tree: TriangleTree,
    slots: std::sync::Arc<[u32]>,
}

impl MeshCollision {
    pub fn new(mesh: &StaticMesh, location: Vector, rotation: Rotator, scale: Vector, pre_pivot: Vector) -> Self {
        let (mut local, mut slots) = (Vec::new(), Vec::new());
        for (slot, section) in mesh.sections.iter().enumerate() {
            for corners in mesh.section_triangles(*section) {
                local.push(corners.map(|i| mesh.positions[usize::from(i)]));
                slots.push(slot as u32);
            }
        }
        Self::placed(local, location, rotation, scale, pre_pivot).with_slots(slots)
    }

    pub fn with_slots(mut self, slots: impl Into<std::sync::Arc<[u32]>>) -> Self {
        let slots: std::sync::Arc<[u32]> = slots.into();
        if slots.len() == self.triangles.len() {
            self.slots = slots;
        }
        self
    }

    pub fn slot(&self, triangle: usize) -> Option<u32> {
        self.slots.get(triangle).copied()
    }

    pub fn placed(local: impl AsRef<[[[f32; 3]; 3]]>, location: Vector, rotation: Rotator, scale: Vector, pre_pivot: Vector) -> Self {
        let world = to_world(location, rotation, scale, pre_pivot);
        let triangles: Vec<[[f32; 3]; 3]> = local.as_ref().iter().map(|t| t.map(&world)).collect();
        let tree = TriangleTree::new(&triangles);
        Self { triangles, tree, slots: std::sync::Arc::default() }
    }

    pub fn place_again(&mut self, local: impl AsRef<[[[f32; 3]; 3]]>, location: Vector, rotation: Rotator, scale: Vector, pre_pivot: Vector) {
        let local = local.as_ref();
        if local.len() != self.triangles.len() {
            *self = Self::placed(local, location, rotation, scale, pre_pivot);
            return;
        }
        let world = to_world(location, rotation, scale, pre_pivot);
        for (placed, triangle) in self.triangles.iter_mut().zip(local) {
            *placed = triangle.map(&world);
        }
        self.tree.refit(&self.triangles);
    }

    pub fn placed_box(min: [f32; 3], max: [f32; 3], location: Vector, rotation: Rotator, scale: Vector, pre_pivot: Vector) -> (Vector, Vector) {
        let world = to_world(location, rotation, scale, pre_pivot);
        let corners = (0..8).map(|i: usize| Vector::from(world([0, 1, 2].map(|axis| if i >> axis & 1 == 0 { min[axis] } else { max[axis] }))));
        let Bounds { min, max } = Bounds::from_points(corners);
        (min, max)
    }

    pub fn placed_bounds(local: impl AsRef<[[[f32; 3]; 3]]>, location: Vector, rotation: Rotator, scale: Vector, pre_pivot: Vector) -> (Vector, Vector) {
        let world = to_world(location, rotation, scale, pre_pivot);
        let Bounds { min, max } = Bounds::from_points(local.as_ref().iter().flatten().map(|&p| Vector::from(world(p))));
        (min, max)
    }

    pub fn triangles(&self) -> &[[[f32; 3]; 3]] {
        &self.triangles
    }

    pub fn bounds(&self) -> (Vector, Vector) {
        let Bounds { min, max } = self.tree.root_box().unwrap_or(Bounds::EMPTY);
        (min, max)
    }

    fn touches(&self, min: Vector, max: Vector) -> bool {
        self.tree.root_box().unwrap_or(Bounds::EMPTY).overlaps(Bounds { min, max })
    }
}

fn to_world(location: Vector, rotation: Rotator, scale: Vector, pre_pivot: Vector) -> impl Fn([f32; 3]) -> [f32; 3] {
    let axes = rotation.axes();
    move |p| {
        let local = [0, 1, 2].map(|i| (p[i] - pre_pivot[i]) * scale[i]);
        [0, 1, 2].map(|c| location[c] + local[0] * axes[0][c] + local[1] * axes[1][c] + local[2] * axes[2][c])
    }
}

#[derive(Debug, Clone, Default)]
pub struct MeshSet {
    tree: TriangleTree,
}

impl MeshSet {
    pub fn new<M: Borrow<MeshCollision>>(meshes: &[M]) -> Self {
        let boxes: Vec<[[f32; 3]; 2]> = meshes
            .iter()
            .map(|mesh| {
                let (min, max) = Borrow::<MeshCollision>::borrow(mesh).bounds();
                [min.into(), max.into()]
            })
            .collect();
        Self { tree: TriangleTree::new(&boxes) }
    }

    pub fn line_check_at<M: Borrow<MeshCollision>>(&self, meshes: &[M], start: Vector, end: Vector) -> Option<(Hit, usize, usize)> {
        let mut best = None;
        self.tree.along(start, end, 1.0, |index| earliest_in(Borrow::<MeshCollision>::borrow(&meshes[index]), index, start, end, &mut best));
        best
    }
}

pub fn mesh_line_check<'a>(meshes: impl IntoIterator<Item = &'a MeshCollision>, start: Vector, end: Vector) -> Option<Hit> {
    mesh_line_check_at(meshes, start, end).map(|(hit, ..)| hit)
}

pub fn mesh_line_check_at<'a>(meshes: impl IntoIterator<Item = &'a MeshCollision>, start: Vector, end: Vector) -> Option<(Hit, usize, usize)> {
    let mut best = None;
    for (index, mesh) in meshes.into_iter().enumerate() {
        earliest_in(mesh, index, start, end, &mut best);
    }
    best
}

fn earliest_in(mesh: &MeshCollision, index: usize, start: Vector, end: Vector, best: &mut Option<(Hit, usize, usize)>) -> f32 {
    let limit = best.map_or(1.0, |(first, ..)| first.time);
    if let Some((hit, triangle)) = nearest_triangle(mesh, start, end, limit)
        && best.is_none_or(|(first, first_mesh, _)| (hit.time, index) < (first.time, first_mesh))
    {
        *best = Some((hit, index, triangle));
    }
    best.map_or(1.0, |(first, ..)| first.time)
}

fn nearest_triangle(mesh: &MeshCollision, start: Vector, end: Vector, mut limit: f32) -> Option<(Hit, usize)> {
    let mut best: Option<(usize, Vector)> = None;
    mesh.tree.along(start, end, limit, |triangle| {
        let [a, b, c] = mesh.triangles[triangle].map(Vector::from);
        if let Some(t) = segment_triangle(start, end, a, b, c)
            && (t < limit || t == limit && best.is_none_or(|(first, _)| triangle < first))
        {
            limit = t;
            best = Some((triangle, facing(triangle_normal(a, b, c), start, end)));
        }
        limit
    });
    best.map(|(triangle, normal)| (Hit { time: limit, location: start.lerp(end, limit), normal }, triangle))
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-collision/lib.rs"]
pub(crate) mod tests;
