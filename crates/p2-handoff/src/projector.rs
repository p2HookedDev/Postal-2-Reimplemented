use p2_math::{Rotator, Vector};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub normal: Vector,
    pub w: f32,
}

impl Plane {
    fn through(point: Vector, normal: Vector) -> Self {
        Self { normal, w: point.dot(normal) }
    }

    fn of_points(a: Vector, b: Vector, c: Vector) -> Self {
        Self::through(a, (b - a).cross(c - a).safe_normal())
    }

    pub fn dot(self, point: Vector) -> f32 {
        self.normal.dot(point) - self.w
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frustum {
    pub planes: [Plane; 6],
    pub vertices: [Vector; 8],
}

#[derive(Debug, Clone, Copy)]
pub struct ProjectorShape {
    pub location: Vector,
    pub rotation: Rotator,
    pub texels: [f32; 2],
    pub draw_scale: f32,
    pub fov: i32,
    pub max_trace_distance: i32,
    pub rotating: bool,
}

pub fn frustum(shape: &ProjectorShape) -> Frustum {
    let [x, y, z] = shape.rotation.axes();
    let side = y * -1.0;
    let (w, h) = (shape.texels[0] * shape.draw_scale, shape.texels[1] * shape.draw_scale);
    let radius = (0.25 * w * w + 0.25 * h * h).sqrt();
    let diagonals = [z + side, z - side, z * -1.0 - side, z * -1.0 + side];
    let near = diagonals.map(|d| {
        let d = if shape.rotating { d } else { d.safe_normal() };
        shape.location + d * radius
    });
    let trace = shape.max_trace_distance as f32;
    let (sides, far) = if shape.fov == 0 {
        let sides = [0, 1, 2, 3].map(|i| Plane::through(near[i], diagonals[i].safe_normal() * -1.0));
        (sides, near.map(|v| v + x * trace))
    } else {
        let half = (shape.fov as f32 * 0.5).to_radians();
        let apex = shape.location - x * (0.5 * w / half.tan());
        let sides = [(1, 0), (2, 1), (3, 2), (0, 3)].map(|(b, c)| Plane::of_points(apex, near[b], near[c]));
        (sides, near.map(|v| v + (v - apex).safe_normal() * (trace / half.cos())))
    };
    let planes = [
        Plane::through(shape.location, x),
        sides[0],
        sides[1],
        sides[2],
        sides[3],
        Plane::through(far[3], x * -1.0),
    ];
    Frustum { planes, vertices: [near[0], near[1], near[2], near[3], far[0], far[1], far[2], far[3]] }
}

pub fn frustum_meets_box(planes: &[Plane; 6], center: Vector, extent: Vector) -> bool {
    planes.iter().all(|plane| {
        let n = plane.normal;
        let reach = (n.x * extent.x).abs() + (n.y * extent.y).abs() + (n.z * extent.z).abs();
        plane.dot(center) >= -reach
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BspClip {
    Frustum,
    WholePolygon,
}

impl BspClip {
    pub fn of(clip_bsp: bool) -> Self {
        if clip_bsp { Self::Frustum } else { Self::WholePolygon }
    }
}

pub fn whole_polygon_reach<'a>(frustum: &Frustum, location: Vector, axis: Vector, polygons: impl IntoIterator<Item = &'a [Vector]>) -> Option<(f32, f32)> {
    polygons
        .into_iter()
        .filter(|polygon| frustum.planes.iter().all(|plane| polygon.iter().any(|&v| plane.dot(v) >= 0.0)))
        .flatten()
        .map(|&v| (v - location).dot(axis))
        .fold(None, |span: Option<(f32, f32)>, d| Some(span.map_or((d, d), |(near, far)| (near.min(d), far.max(d)))))
}

impl Frustum {
    pub fn bounds(&self) -> [Vector; 2] {
        self.vertices.iter().fold([self.vertices[0]; 2], |[low, high], v| {
            [Vector::new(low.x.min(v.x), low.y.min(v.y), low.z.min(v.z)), Vector::new(high.x.max(v.x), high.y.max(v.y), high.z.max(v.z))]
        })
    }
}

pub const PARTICLE_PROJECTORS: usize = 4;

pub fn particle_projectors<T>(location: Vector, extent: Vector, tag: crate::NameId, projectors: impl IntoIterator<Item = (T, crate::NameId, [Vector; 2])>) -> Vec<T> {
    let meets = |[low, high]: [Vector; 2]| {
        [(location.x, extent.x, low.x, high.x), (location.y, extent.y, low.y, high.y), (location.z, extent.z, low.z, high.z)]
            .into_iter()
            .all(|(at, reach, min, max)| min <= at + reach && max >= at - reach)
    };
    projectors
        .into_iter()
        .filter(|&(_, project_tag, bounds)| (project_tag == crate::NameId::NONE || project_tag == tag) && meets(bounds))
        .map(|(projector, ..)| projector)
        .take(PARTICLE_PROJECTORS)
        .collect()
}

pub fn texture_rows(shape: &ProjectorShape) -> [[f32; 4]; 3] {
    let [x, y, z] = shape.rotation.axes();
    let (w, h) = (shape.texels[0] * shape.draw_scale, shape.texels[1] * shape.draw_scale);
    let row = |axis: Vector, from: Vector, offset: f32| [axis.x, axis.y, axis.z, offset - axis.dot(from)];
    if shape.fov == 0 {
        return [row(y * (1.0 / w), shape.location, 0.5), row(z * (-1.0 / h), shape.location, 0.5), row(x, shape.location, 0.0)];
    }
    let tan = (shape.fov as f32 * 0.5).to_radians().tan();
    let apex = shape.location - x * (0.5 * w / tan);
    let scale = 0.5 / tan;
    [row(y * scale + x * 0.5, apex, 0.0), row(z * -scale + x * 0.5, apex, 0.0), row(x, apex, 0.0)]
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-handoff/projector.rs"]
mod tests;
