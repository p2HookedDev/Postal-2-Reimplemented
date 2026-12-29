use super::*;

fn floor() -> Model {
    let node = BspNode {
        plane: [0.0, 0.0, 1.0, 0.0],
        node_flags: 0,
        vert_pool: 0,
        surface: 0,
        back: None,
        front: None,
        coplanar: None,
        collision_bound: Some(0),
        render_bound: None,
        zones: [0, 0],
        num_vertices: 4,
        leaves: [0, 0],
        section: None,
        first_vertex: 0,
        light_map: None,
    };
    let bounds = [-1000.0_f32, -1000.0, -1000.0, 1000.0, 1000.0, 0.0].map(|v| v.to_bits() as i32);
    let mut leaf_hulls = vec![0, -1];
    leaf_hulls.extend(bounds);
    Model {
        vectors: Vec::new(),
        points: Vec::new(),
        nodes: vec![node],
        surfaces: Vec::new(),
        verts: Vec::new(),
        num_shared_sides: 0,
        zones: Vec::new(),
        polys: 0,
        bounds: Vec::new(),
        leaf_hulls,
        leaves: Vec::new(),
        lights: Vec::new(),
        root_outside: false,
        linked: false,
        sections: Vec::new(),
        light_maps: Vec::new(),
        light_map_textures: Vec::new(),
    }
}

fn close(a: Vector, b: Vector) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
}

const fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

#[test]
fn looping_tree_walks_end() {
    let mut model = floor();
    (model.nodes[0].front, model.nodes[0].back) = (Some(0), Some(0));
    let (above, below) = (v(0.0, 0.0, 100.0), v(0.0, 0.0, -100.0));
    crate::point_zone(&model, above);
    crate::point_leaf(&model, above);
    crate::box_zones(&model, below, above);
    line_check(&model, above, below);
    let hulls = BspHulls::new(&model);
    box_check(&model, &hulls, above, below, v(10.0, 10.0, 10.0));
    point_check(&model, &hulls, above, Vector::ZERO);
    point_check(&model, &hulls, above, v(10.0, 10.0, 10.0));
}

#[test]
fn a_box_is_in_the_zones_of_the_leaves_it_touches() {
    let mut model = floor();
    model.nodes[0].leaves = [0, 1];
    model.leaves = [1, 2].map(|zone| p2_assets::Leaf { zone, permeating: 0, volumetric: 0, visible_zones: 0 }).to_vec();
    assert_eq!(crate::box_zones(&model, v(0.0, 0.0, 10.0), v(5.0, 5.0, 20.0)), [2]);
    assert_eq!(crate::box_zones(&model, v(0.0, 0.0, -20.0), v(5.0, 5.0, -10.0)), [1]);
    assert_eq!(crate::box_zones(&model, v(0.0, 0.0, -10.0), v(5.0, 5.0, 10.0)), [1, 2]);
    model.nodes[0].leaves = [-1, 1];
    assert_eq!(crate::box_zones(&model, v(0.0, 0.0, -10.0), v(5.0, 5.0, 10.0)), [2]);
}

#[test]
fn box_zones_are_the_sorted_unique_zones_of_box_leaves() {
    let mut model = floor();
    let split = BspNode { plane: [1.0, 0.0, 0.0, 0.0], ..model.nodes[0] };
    (model.nodes[0].front, model.nodes[0].back) = (Some(1), Some(2));
    model.nodes.extend([BspNode { leaves: [0, 4], ..split }, BspNode { leaves: [1, 3], ..split }]);
    model.leaves = [200, 70, 3, 70, 300].map(|zone| p2_assets::Leaf { zone, permeating: 0, volumetric: 0, visible_zones: 0 }).to_vec();
    let cases: [(Vector, Vector, &[u8]); 3] = [(v(-5.0, -5.0, -5.0), v(5.0, 5.0, 5.0), &[70, 200]), (v(-5.0, -5.0, 5.0), v(5.0, 5.0, 10.0), &[200]), (v(1.0, -5.0, -10.0), v(5.0, 5.0, -5.0), &[70])];
    for (min, max, zones) in cases {
        let mut old: Vec<u8> = crate::box_leaves(&model, min, max).into_iter().filter_map(|leaf| u8::try_from(model.leaves[leaf].zone).ok()).collect();
        old.sort_unstable();
        old.dedup();
        assert_eq!(crate::box_zones(&model, min, max), old);
        assert_eq!(crate::box_zones(&model, min, max), zones);
    }
}

#[test]
fn a_point_on_a_plane_is_in_the_front_region_but_hits_the_floor() {
    let model = floor();
    let hulls = BspHulls::new(&model);
    assert!(point_check(&model, &hulls, Vector::ZERO, Vector::ZERO).is_some());
    assert!(!point_solid(&model, v(0.0, 0.0, 0.0)));
    assert!(!point_solid(&model, v(0.0, 0.0, 1.0)));
    assert!(point_solid(&model, v(0.0, 0.0, -1.0)));
}

#[test]
fn box_lands_on_floor() {
    let model = floor();
    let hulls = BspHulls::new(&model);
    let hit = box_check(&model, &hulls, v(0.0, 0.0, 100.0), v(0.0, 0.0, -100.0), v(10.0, 10.0, 10.0)).unwrap();
    assert!((hit.time - 0.43).abs() < 1e-5, "{hit:?}");
    assert!(close(hit.location, v(0.0, 0.0, 14.0)), "{hit:?}");
    assert_eq!(hit.normal, v(0.0, 0.0, 1.0));
    let hit = box_check(&model, &hulls, v(0.0, 0.0, 20.0), v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0)).unwrap();
    assert!(close(hit.location, v(0.0, 0.0, 12.0)), "{hit:?}");
    assert!(box_check(&model, &hulls, v(0.0, 0.0, 100.0), v(0.0, 0.0, 20.0), v(10.0, 10.0, 10.0)).is_none());
    assert!(box_check(&model, &hulls, v(0.0, 0.0, 20.0), v(0.0, 0.0, 100.0), v(10.0, 10.0, 10.0)).is_none());
}

#[test]
fn box_hits_hull_bounds() {
    let model = floor();
    let hulls = BspHulls::new(&model);
    let hit = box_check(&model, &hulls, v(2000.0, 0.0, -50.0), v(0.0, 0.0, -50.0), v(10.0, 10.0, 10.0)).unwrap();
    assert!(close(hit.location, v(1013.9, 0.0, -50.0)), "{hit:?}");
    assert_eq!(hit.normal, v(1.0, 0.0, 0.0));
    assert!(box_check(&model, &hulls, v(2000.0, 0.0, 100.0), v(-2000.0, 0.0, 100.0), v(10.0, 10.0, 10.0)).is_none());
}

#[test]
fn point_overlap() {
    let model = floor();
    let hulls = BspHulls::new(&model);
    let hit = point_check(&model, &hulls, v(0.0, 0.0, 5.0), v(10.0, 10.0, 10.0)).unwrap();
    assert!(close(hit.location, v(0.0, 0.0, 10.202)), "{hit:?}");
    assert_eq!(hit.normal, v(0.0, 0.0, 1.0));
    assert!(point_check(&model, &hulls, v(0.0, 0.0, 20.0), v(10.0, 10.0, 10.0)).is_none());
    assert!(point_check(&model, &hulls, v(0.0, 0.0, 1.0), Vector::ZERO).is_none());
    assert!(point_check(&model, &hulls, v(0.0, 0.0, -1.0), Vector::ZERO).is_some());
}

#[test]
fn bevel_between_slopes() {
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let a = [-s, 0.0, s, s];
    let b = [s, 0.0, s, s];
    let plane = bevel(0, a, b).unwrap();
    assert!(close(normal(plane), v(0.0, 0.0, 1.0)), "{plane:?}");
    assert!((plane[3] - 1.0).abs() < 1e-5, "{plane:?}");
}
