use p2_assets::Terrain;

use p2_math::Vector;

use crate::{Hit, MeshCollision, extent_reach};

const UNITS: [Vector; 3] = [Vector::new(1.0, 0.0, 0.0), Vector::new(0.0, 1.0, 0.0), Vector::new(0.0, 0.0, 1.0)];

fn triangle_axes([a, b, c]: [Vector; 3]) -> [Vector; 13] {
    let edges = [b - a, c - b, a - c];
    let mut axes = [Vector::ZERO; 13];
    axes[..3].copy_from_slice(&UNITS);
    axes[3] = edges[0].cross(edges[1]);
    for (i, unit) in UNITS.iter().enumerate() {
        for (j, edge) in edges.iter().enumerate() {
            axes[4 + i * 3 + j] = unit.cross(*edge);
        }
    }
    axes
}

fn box_triangle(start: Vector, delta: Vector, extent: Vector, tri: [[f32; 3]; 3]) -> Option<(f32, Vector)> {
    let [a, b, c] = tri.map(Vector::from);
    let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
    let mut normal = Vector::ZERO;
    for axis in triangle_axes([a, b, c]) {
        let length_squared = axis.size_squared();
        if length_squared < 1e-12 {
            continue;
        }
        let projected = [a, b, c].map(|p| axis.dot(p - start));
        let reach = extent_reach(axis, extent);
        let low = projected.iter().copied().fold(f32::INFINITY, f32::min) - reach;
        let high = projected.iter().copied().fold(f32::NEG_INFINITY, f32::max) + reach;
        let speed = axis.dot(delta);
        if speed * speed < 1e-18 * length_squared {
            if low > 0.0 || high < 0.0 {
                return None;
            }
            continue;
        }
        let (t0, t1) = if speed > 0.0 { (low / speed, high / speed) } else { (high / speed, low / speed) };
        if t0 > enter {
            enter = t0;
            normal = if speed > 0.0 { -axis } else { axis };
        }
        exit = exit.min(t1);
        if enter > exit {
            return None;
        }
    }
    (enter > -1.0 && enter <= 1.0 && exit > 0.0).then(|| (enter.max(0.0), normal / normal.size()))
}

pub fn box_overlaps_triangle(center: Vector, extent: Vector, tri: [[f32; 3]; 3]) -> bool {
    let tri = tri.map(Vector::from);
    triangle_axes(tri).into_iter().all(|axis| {
        let projected = tri.map(|p| axis.dot(p - center));
        let reach = extent_reach(axis, extent);
        let low = projected.iter().copied().fold(f32::INFINITY, f32::min);
        let high = projected.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        low <= reach && high >= -reach
    })
}

fn nearest(hits: impl Iterator<Item = (f32, Vector)>, start: Vector, end: Vector) -> Option<Hit> {
    hits.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(time, normal)| Hit { time, location: start.lerp(end, time), normal })
}

fn swept_bounds(start: Vector, end: Vector, extent: Vector) -> (Vector, Vector) {
    ([0, 1, 2].map(|i| start[i].min(end[i]) - extent[i]).into(), [0, 1, 2].map(|i| start[i].max(end[i]) + extent[i]).into())
}

pub fn triangle_reaches(min: Vector, max: Vector, tri: &[[f32; 3]; 3]) -> bool {
    (0..3).all(|i| tri.iter().any(|p| p[i] >= min[i]) && tri.iter().any(|p| p[i] <= max[i]))
}

pub fn mesh_box_check<'a>(meshes: impl IntoIterator<Item = &'a MeshCollision>, start: Vector, end: Vector, extent: Vector) -> Option<Hit> {
    let (min, max) = swept_bounds(start, end, extent);
    let hits = meshes.into_iter()
        .filter(|mesh| mesh.touches(min, max))
        .filter_map(|mesh| mesh_first_hit(mesh, start, end, extent, (min, max)))
        .map(|(time, _, normal)| (time, normal));
    nearest(hits, start, end)
}

pub fn mesh_box_check_at(mesh: &MeshCollision, start: Vector, end: Vector, extent: Vector) -> Option<(Hit, usize)> {
    let bounds = swept_bounds(start, end, extent);
    if !mesh.touches(bounds.0, bounds.1) {
        return None;
    }
    let (time, triangle, normal) = mesh_first_hit(mesh, start, end, extent, bounds)?;
    Some((Hit { time, location: start.lerp(end, time), normal }, triangle))
}

fn mesh_first_hit(mesh: &MeshCollision, start: Vector, end: Vector, extent: Vector, (min, max): (Vector, Vector)) -> Option<(f32, usize, Vector)> {
    let delta = end - start;
    let mut first: Option<(f32, usize, Vector)> = None;
    mesh.tree.along_swept(start, end, extent, 1.0, |triangle| {
        let tri = mesh.triangles[triangle];
        if triangle_reaches(min, max, &tri)
            && let Some((time, normal)) = box_triangle(start, delta, extent, tri)
            && first.is_none_or(|(best, lowest, _)| time.total_cmp(&best).then(triangle.cmp(&lowest)).is_lt())
        {
            first = Some((time, triangle, normal));
        }
        first.map_or(1.0, |(time, ..)| time)
    });
    first
}

pub fn mesh_box_overlaps<'a>(meshes: impl IntoIterator<Item = &'a MeshCollision>, center: Vector, extent: Vector) -> bool {
    let (min, max) = swept_bounds(center, center, extent);
    meshes.into_iter().filter(|mesh| mesh.touches(min, max)).any(|mesh| {
        mesh.tree.any(min, max, |triangle| {
            let tri = mesh.triangles[triangle];
            triangle_reaches(min, max, &tri) && box_overlaps_triangle(center, extent, tri)
        })
    })
}

pub fn terrain_box_check(terrain: &Terrain, start: Vector, end: Vector, extent: Vector) -> Option<Hit> {
    terrain_box_contact(terrain, start, end, extent).map(|(hit, _)| hit)
}

pub(super) fn terrain_box_contact(terrain: &Terrain, start: Vector, end: Vector, extent: Vector) -> Option<(Hit, (usize, usize))> {
    let (min, max) = swept_bounds(start, end, extent);
    let delta = end - start;
    crate::terrain_first_hit(terrain, start, end, [extent.x, extent.y], 0.0, |triangle| {
        let tri = triangle.map(|i| terrain.vertices[i]);
        let front = crate::terrain_front(terrain, tri.map(Vector::from), delta);
        if front && triangle_reaches(min, max, &tri) { box_triangle(start, delta, extent, tri) } else { None }
    })
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-collision/sweep.rs"]
mod tests;
