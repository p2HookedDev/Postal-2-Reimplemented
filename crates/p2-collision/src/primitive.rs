use p2_math::Vector;

use crate::{Hit, HitSurface};

pub(super) fn pull_back_fraction(length: f32, units: f32) -> f32 {
    if length > 1e-6 { units / length } else { 0.0 }
}

pub fn pull_back(start: Vector, end: Vector, hit: Hit, units: f32) -> Hit {
    let back = pull_back_fraction((end - start).size(), units);
    let time = (hit.time - back).clamp(0.0, 1.0);
    Hit { time, location: start.lerp(end, time), ..hit }
}

pub fn pull_back_units(primitive: Primitive, length: f32) -> f32 {
    (0.1 * length).clamp(0.1, if primitive == Primitive::Brush { 4.0 } else { 1.0 })
}

pub fn line_pull_back_units(primitive: Primitive, length: f32) -> f32 {
    if primitive == Primitive::Brush { 0.5 } else { pull_back_units(primitive, length) }
}

pub const CYLINDER_PULL_BACK: f32 = 0.001;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primitive {
    Brush,
    StaticMesh,
}

pub fn segment_cylinder(start: Vector, end: Vector, center: Vector, radius: f32, height: f32) -> Option<Hit> {
    cylinder_contact(start, end, center, radius, height).map(|(hit, _)| hit)
}

pub fn cylinder_contact(start: Vector, end: Vector, center: Vector, radius: f32, height: f32) -> Option<(Hit, Option<HitSurface>)> {
    let (d, s) = (end - start, start - center);
    let a = d[0] * d[0] + d[1] * d[1];
    let b = 2.0 * (s[0] * d[0] + s[1] * d[1]);
    let c = s[0] * s[0] + s[1] * s[1] - radius * radius;
    if c < 1.0 && s[2].abs() < height {
        if d[0] * s[0] + d[1] * s[1] >= -0.1 {
            return None;
        }
        let hit = Hit { time: 0.0, location: start, normal: Vector::new(s[0], s[1], 0.0).safe_normal() };
        return Some((hit, Some(HitSurface::FirstSkin)));
    }
    let (circle_in, circle_out) = if a < 1e-6 {
        if c > 0.0 {
            return None;
        }
        (f32::NEG_INFINITY, f32::INFINITY)
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            return None;
        }
        let root = disc.sqrt();
        ((-b - root) / (2.0 * a), (-b + root) / (2.0 * a))
    };
    let (slab_in, slab_out) = if d[2].abs() < 1e-6 {
        if s[2].abs() > height {
            return None;
        }
        (f32::NEG_INFINITY, f32::INFINITY)
    } else {
        let (t0, t1) = ((-height - s[2]) / d[2], (height - s[2]) / d[2]);
        (t0.min(t1), t0.max(t1))
    };
    let enter = circle_in.max(slab_in);
    let exit = circle_out.min(slab_out);
    if enter > exit || exit < 0.0 || enter > 1.0 {
        return None;
    }
    let time = enter.max(0.0);
    let location = start + d * time;
    let normal = if slab_in >= circle_in {
        Vector::new(0.0, 0.0, if d[2] > 0.0 { -1.0 } else { 1.0 })
    } else {
        let (x, y) = (location[0] - center[0], location[1] - center[1]);
        let length = x.hypot(y).max(1e-6);
        Vector::new(x / length, y / length, 0.0)
    };
    Some((Hit { time, location, normal }, None))
}

pub fn world_to_local(point: Vector, location: Vector, axes: &[Vector; 3], scale: Vector, pre_pivot: Vector) -> Option<Vector> {
    if <[f32; 3]>::from(scale).contains(&0.0) {
        return None;
    }
    let d = point - location;
    Some([0, 1, 2].map(|k| d.dot(axes[k]) / scale[k] + pre_pivot[k]).into())
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-collision/primitive.rs"]
mod tests;
