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
