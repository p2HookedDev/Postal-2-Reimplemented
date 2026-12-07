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

/// `bClipBSP`: whether a BSP polygon the frustum meets is cut to the frustum or takes the projection whole.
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

/// The span along `axis`, from `location`, of the polygons the frustum meets: unclipped, each is drawn whole.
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

/// The box is the emitter's bounding-box extent around its location, not the bounding box itself.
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

/// The projector's texture `Matrix` as rows taking a world point to (u, v, depth); with an FOV, u and v are then
/// divided by depth. U runs along the projector's Y axis, V down its Z axis.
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
mod tests {
    use super::*;

    #[test]
    fn an_emitter_takes_the_first_four_projectors_whose_box_meets_its_own_and_whose_tag_fits() {
        let unit = |x: f32| [Vector::new(x, -1.0, -1.0), Vector::new(x + 2.0, 1.0, 1.0)];
        let (none, mine, other) = (crate::NameId::NONE, crate::NameId(7), crate::NameId(9));
        let pick = |projectors: Vec<(u32, crate::NameId, [Vector; 2])>| particle_projectors(Vector::ZERO, Vector::new(4.0, 4.0, 4.0), mine, projectors);
        assert_eq!(pick(vec![(0, none, unit(3.0)), (1, mine, unit(-6.0)), (2, other, unit(0.0)), (3, none, unit(4.5))]), [0, 1]);
        assert_eq!(pick((0..6).map(|i| (i, none, unit(0.0))).collect()), [0, 1, 2, 3]);
        let far = frustum(&shape(0)).bounds();
        assert_eq!(pick(vec![(0, none, far)]), Vec::<u32>::new());
        assert!((far[0] - Vector::new(100.0, -32.0, -32.0)).size() < 1e-3 && (far[1] - Vector::new(600.0, 32.0, 32.0)).size() < 1e-3, "{far:?}");
    }

    #[test]
    fn the_texture_matrix_puts_the_projector_centre_mid_texture_and_its_frustum_edge_at_one() {
        let at = |rows: [[f32; 4]; 3], p: Vector| rows.map(|r| r[0] * p.x + r[1] * p.y + r[2] * p.z + r[3]);
        let flat = texture_rows(&shape(0));
        assert_eq!(at(flat, Vector::new(100.0, 0.0, 0.0))[..2], [0.5, 0.5]);
        let [u, v, depth] = at(flat, Vector::new(150.0, 32.0, -32.0));
        assert!((u - 1.0).abs() < 1e-5 && (v - 1.0).abs() < 1e-5 && (depth - 50.0).abs() < 1e-5, "{u} {v} {depth}");
        let cone = texture_rows(&shape(90));
        let apex = Vector::new(100.0 - 32.0, 0.0, 0.0);
        for (p, want) in [(apex + Vector::new(10.0, 0.0, 0.0), [0.5, 0.5]), (apex + Vector::new(10.0, 10.0, -10.0), [1.0, 1.0])] {
            let [u, v, depth] = at(cone, p);
            assert!((u / depth - want[0]).abs() < 1e-4 && (v / depth - want[1]).abs() < 1e-4, "{p:?}: {u} {v} {depth}");
        }
    }

    fn shape(fov: i32) -> ProjectorShape {
        ProjectorShape {
            location: Vector::new(100.0, 0.0, 0.0),
            rotation: Rotator::new(0, 0, 0),
            texels: [64.0, 64.0],
            draw_scale: 1.0,
            fov,
            max_trace_distance: 500,
            rotating: false,
        }
    }

    fn inside(frustum: &Frustum, point: Vector) -> bool {
        frustum_meets_box(&frustum.planes, point, Vector::ZERO)
    }

    #[test]
    fn orthographic_frustum_spans_the_texture_and_the_trace() {
        let f = frustum(&shape(0));
        assert!((f.vertices[0] - Vector::new(100.0, -32.0, 32.0)).size() < 1e-3, "{:?}", f.vertices[0]);
        assert!((f.vertices[4] - Vector::new(600.0, -32.0, 32.0)).size() < 1e-3);
        assert!(inside(&f, Vector::new(300.0, 0.0, 0.0)));
        assert!(inside(&f, Vector::new(300.0, 30.0, -30.0)));
        assert!(!inside(&f, Vector::new(99.0, 0.0, 0.0)), "behind the projector");
        assert!(!inside(&f, Vector::new(601.0, 0.0, 0.0)), "past MaxTraceDistance");
        assert!(!inside(&f, Vector::new(300.0, 0.0, 70.0)));
    }

    #[test]
    fn perspective_frustum_widens() {
        let f = frustum(&shape(90));
        assert!(inside(&f, Vector::new(400.0, 0.0, 100.0)));
        assert!(!inside(&f, Vector::new(150.0, 0.0, 100.0)));
        assert!(inside(&f, Vector::new(101.0, 0.0, 0.0)));
        assert!(!inside(&f, Vector::new(99.0, 0.0, 0.0)));
    }

    #[test]
    fn box_reach_counts_against_each_plane() {
        let f = frustum(&shape(0));
        let behind = Vector::new(90.0, 0.0, 0.0);
        assert!(!frustum_meets_box(&f.planes, behind, Vector::new(5.0, 5.0, 5.0)));
        assert!(frustum_meets_box(&f.planes, behind, Vector::new(15.0, 5.0, 5.0)));
    }

    #[test]
    fn zero_planes_meet_everything() {
        let zero = Plane { normal: Vector::ZERO, w: 0.0 };
        assert!(frustum_meets_box(&[zero; 6], Vector::new(1e5, 0.0, 0.0), Vector::new(1.0, 1.0, 1.0)));
    }

    #[test]
    fn whole_polygons_reach_past_the_frustum_they_meet() {
        let f = frustum(&shape(0));
        let quad = |x0: f32, x1: f32, z: f32| [Vector::new(x0, -10.0, z), Vector::new(x1, -10.0, z), Vector::new(x1, 10.0, z), Vector::new(x0, 10.0, z)];
        let (long, behind, aside) = (quad(300.0, 900.0, 0.0), quad(50.0, 300.0, 0.0), quad(300.0, 900.0, 90.0));
        let reach = |polygons: &[&[Vector]]| whole_polygon_reach(&f, Vector::new(100.0, 0.0, 0.0), Vector::new(1.0, 0.0, 0.0), polygons.iter().copied());
        assert_eq!(reach(&[&long]), Some((200.0, 800.0)));
        assert_eq!(reach(&[&long, &behind]), Some((-50.0, 800.0)));
        assert_eq!(reach(&[&aside]), None);
    }
}
