use p2_assets::{BspNode, Model};

use p2_math::Vector;

use crate::{Hit, MAX_TREE_DEPTH, PlaneSide, child, child_outside, line_check, walk};

const MAX_HULL_PLANES: usize = 64;
const HULL_FLIPPED: i32 = 0x4000_0000;
const WALK_SCALE: f32 = 1.1;

type Plane = [f32; 4];

pub fn box_check(model: &Model, hulls: &BspHulls, start: Vector, end: Vector, extent: Vector) -> Option<Hit> {
    if extent == Vector::ZERO {
        return line_check(model, start, end);
    }
    if model.nodes.is_empty() {
        return None;
    }
    let mut sweep = Sweep { model, hulls, start, end, extent, walk: extent * WALK_SCALE, best: None, steps: model.nodes.len() };
    sweep.node(0, Some(0), model.root_outside, MAX_TREE_DEPTH);
    let (time, normal) = sweep.best?;
    let dist = (end - start).size();
    let back = if 0.1 / dist > 0.1 {
        0.1 / dist
    } else if 4.0 / dist > 0.1 {
        0.1
    } else {
        4.0 / dist
    };
    let time = (time - back).clamp(0.0, 1.0);
    // The engine reports "no hit" when the clamped time is exactly 1.
    (time != 1.0).then(|| Hit { time, location: start.lerp(end, time), normal })
}

pub fn point_check(model: &Model, hulls: &BspHulls, point: Vector, extent: Vector) -> Option<Hit> {
    let blocked = Hit { time: 0.0, location: point, normal: Vector::ZERO };
    if model.nodes.is_empty() || extent == Vector::ZERO {
        return point_overlaps(model, point).then_some(blocked);
    }
    let mut overlap = Overlap { model, hulls, point, extent, walk: extent * WALK_SCALE, nearest: 100_000.0, hit: blocked, steps: model.nodes.len() };
    (!overlap.node(0, Some(0), model.root_outside, MAX_TREE_DEPTH)).then_some(overlap.hit)
}

/// Region lookup assigns points on a partition to its front child.
pub fn point_solid(model: &Model, point: Vector) -> bool {
    solid_at(model, point, PlaneSide::Front)
}

/// Zero-extent collision assigns points on a partition to its back child.
pub fn point_overlaps(model: &Model, point: Vector) -> bool {
    solid_at(model, point, PlaneSide::Back)
}

fn solid_at(model: &Model, point: Vector, on_plane: PlaneSide) -> bool {
    !walk(model, point, on_plane).fold(model.root_outside, |outside, (n, front)| child_outside(n, PlaneSide::of(front), outside))
}

fn radius(plane: Plane, extent: Vector) -> f32 {
    (plane[0] * extent[0]).abs() + (plane[1] * extent[1]).abs() + (plane[2] * extent[2]).abs()
}

struct Sweep<'a> {
    model: &'a Model,
    hulls: &'a BspHulls,
    start: Vector,
    end: Vector,
    extent: Vector,
    walk: Vector,
    best: Option<(f32, Vector)>,
    steps: usize,
}

impl Sweep<'_> {
    fn node(&mut self, mut parent: usize, mut node: Option<usize>, mut outside: bool, depth: usize) {
        let model = self.model;
        while let Some(index) = node {
            let Some(n) = model.nodes.get(index).filter(|_| self.steps > 0 && depth > 0) else { return };
            self.steps -= 1;
            let r = radius(n.plane, self.walk);
            let (ds, de) = (p2_math::Plane::from(n.plane).distance(self.start), p2_math::Plane::from(n.plane).distance(self.end));
            let back = ds <= r || de <= r;
            let front = ds >= -r || de >= -r;
            let near_front = ds >= de;
            let (near, far) = if near_front { (front, back) } else { (back, front) };
            let (near_side, far_side) = (PlaneSide::of(near_front), PlaneSide::of(!near_front));
            if near {
                self.node(index, child(n, near_side), child_outside(n, near_side, outside), depth - 1);
            }
            if !far {
                return;
            }
            parent = index;
            node = child(n, far_side);
            outside = child_outside(n, far_side, outside);
        }
        if outside {
            return;
        }
        let Some(planes) = self.hulls.planes(parent) else { return };
        let mut clip = Clip { t0: -1.0, t1: self.best.map_or(2.0, |(time, _)| time), normal: Vector::ZERO };
        let (start, end, extent) = (self.start, self.end, self.extent);
        if planes.iter().all(|&plane| clip.plane(plane, start, end, extent))
            && clip.t0 > -1.0
            && clip.t1 > clip.t0
            && clip.t1 > 0.0
        {
            self.best = Some((clip.t0, clip.normal));
        }
    }
}

struct Clip {
    t0: f32,
    t1: f32,
    normal: Vector,
}

impl Clip {
    fn plane(&mut self, plane: Plane, start: Vector, end: Vector, extent: Vector) -> bool {
        let r = radius(plane, extent);
        let (d1, d2) = (p2_math::Plane::from(plane).distance(start), p2_math::Plane::from(plane).distance(end));
        let mut num = d1 - r;
        if d1 > d2 && num >= -r && num < 0.0 {
            num = 0.0;
        }
        let den = d1 - d2;
        let t = num / den;
        if den < -1e-5 {
            if t < self.t1 {
                self.t1 = t;
            }
        } else if den > 1e-5 {
            if t > self.t0 {
                self.t0 = t;
                self.normal = normal(plane);
            }
        } else if d1 > r && d2 > r {
            return false;
        }
        self.t1 > self.t0
    }
}

struct Overlap<'a> {
    model: &'a Model,
    hulls: &'a BspHulls,
    point: Vector,
    extent: Vector,
    walk: Vector,
    nearest: f32,
    hit: Hit,
    steps: usize,
}

impl Overlap<'_> {
    fn node(&mut self, mut parent: usize, mut node: Option<usize>, mut outside: bool, depth: usize) -> bool {
        let model = self.model;
        let mut free = true;
        while let Some(index) = node {
            let Some(n) = model.nodes.get(index).filter(|_| self.steps > 0 && depth > 0) else { return free };
            self.steps -= 1;
            let r = radius(n.plane, self.walk);
            let d = p2_math::Plane::from(n.plane).distance(self.point);
            if d > -r {
                free &= self.node(index, n.front, child_outside(n, PlaneSide::Front, outside), depth - 1);
            }
            parent = index;
            node = n.back;
            outside = child_outside(n, PlaneSide::Back, outside);
            if d > r {
                return free;
            }
        }
        if outside {
            return free;
        }
        let hulls = self.hulls;
        let blocked = hulls.planes(parent).is_some_and(|planes| planes.iter().all(|&plane| self.plane(plane)));
        free && !blocked
    }

    fn plane(&mut self, plane: Plane) -> bool {
        let r = radius(plane, self.extent);
        let d = p2_math::Plane::from(plane).distance(self.point);
        if d > 0.0 && d < self.nearest && d < r {
            self.nearest = d;
            let push = (r - d) * 1.02;
            self.hit.location = self.point + normal(plane) * push;
            self.hit.normal = normal(plane);
        }
        r > d
    }
}

#[derive(Default)]
pub struct BspHulls {
    planes: Vec<Plane>,
    nodes: Vec<Option<(usize, usize)>>,
}

impl BspHulls {
    pub fn new(model: &Model) -> Self {
        let mut hulls = Self { planes: Vec::new(), nodes: Vec::with_capacity(model.nodes.len()) };
        let (mut planes, mut signs) = (Vec::new(), Vec::new());
        for node in &model.nodes {
            let range = hull_planes(model, node, &mut planes, &mut signs).map(|()| {
                let start = hulls.planes.len();
                hulls.planes.extend_from_slice(&planes);
                (start, hulls.planes.len())
            });
            hulls.nodes.push(range);
        }
        hulls
    }

    fn planes(&self, node: usize) -> Option<&[Plane]> {
        let (start, end) = (*self.nodes.get(node)?)?;
        self.planes.get(start..end)
    }
}

fn hull_planes(model: &Model, node: &BspNode, planes: &mut Vec<Plane>, signs: &mut Vec<u8>) -> Option<()> {
    const EPS: f64 = 0.1;
    let first = node.collision_bound?;
    let list = model.leaf_hulls.get(first..)?;
    let end = list.iter().position(|&e| e == -1)?;
    planes.clear();
    signs.clear();
    for &entry in list[..end].iter().take(MAX_HULL_PLANES) {
        let index = usize::try_from(entry & !HULL_FLIPPED).ok()?;
        let mut plane = model.nodes.get(index)?.plane;
        if entry & HULL_FLIPPED != 0 {
            plane = plane.map(|v| -v);
        }
        let sign = |v: f32, negative: u8| {
            if v < 0.0 {
                negative
            } else if v > 0.0 {
                negative << 1
            } else {
                0
            }
        };
        signs.push(sign(plane[0], 1) | sign(plane[1], 4) | sign(plane[2], 16));
        planes.push(plane);
    }
    let count = planes.len();
    let bounds = list.get(end + 1..end + 7)?;
    let float = |i: usize| f64::from(f32::from_bits(bounds[i] as u32));
    let (min, max) = ([float(0), float(1), float(2)], [float(3), float(4), float(5)]);
    planes.extend([
        [0.0, 0.0, -1.0, (EPS - min[2]) as f32],
        [0.0, 0.0, 1.0, (max[2] + EPS) as f32],
        [-1.0, 0.0, 0.0, (EPS - min[0]) as f32],
        [1.0, 0.0, 0.0, (max[0] - EPS) as f32],
        [0.0, -1.0, 0.0, (EPS - min[1]) as f32],
        [0.0, 1.0, 0.0, (max[1] - EPS) as f32],
    ]);
    for i in 0..count {
        for j in 0..i {
            let either = signs[i] | signs[j];
            for axis in 0..3 {
                if either >> (2 * axis) & 3 == 3
                    && let Some(plane) = bevel(axis, planes[i], planes[j])
                {
                    planes.push(plane);
                }
            }
        }
    }
    Some(())
}

fn normal(plane: Plane) -> Vector {
    Vector::new(plane[0], plane[1], plane[2])
}

fn bevel(axis: usize, a: Plane, b: Plane) -> Option<Plane> {
    let mut unit = Vector::ZERO;
    unit[axis] = 1.0;
    let (na, nb) = (normal(a), normal(b));
    if unit.cross(na).dot(unit.cross(nb)) <= 0.001 {
        return None;
    }
    let (point, direction) = intersect_planes(a, b);
    let n = unit.cross(direction);
    let length = n.size();
    let mut n = n / length;
    if na.dot(n) < 0.0 {
        n = -n;
    }
    Some([n.x, n.y, n.z, point.dot(n)])
}

fn intersect_planes(a: Plane, b: Plane) -> (Vector, Vector) {
    let (na, nb) = (normal(a), normal(b));
    let d = na.cross(nb);
    let dd = d.dot(d);
    if dd < 1e-6 {
        return (Vector::ZERO, Vector::ZERO);
    }
    let (p, q) = (nb.cross(d), d.cross(na));
    let point = [0, 1, 2].map(|i| (a[3] * p[i] + b[3] * q[i]) / dd).into();
    let length = dd.sqrt();
    (point, d / length)
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-collision/extent.rs"]
mod tests;
