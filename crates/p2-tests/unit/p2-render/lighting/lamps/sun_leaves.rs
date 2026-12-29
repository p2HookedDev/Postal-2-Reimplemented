use super::*;
use p2_assets::{BspNode, Leaf};

fn point_sunlit(nodes: &[SunNode], point: Vec3) -> bool {
    let mut index = 0;
    loop {
        let node = nodes[index];
        let front = Vec3::from_slice(&node.plane[..3]).dot(point) >= node.plane[3];
        let next = node.next[usize::from(!front)];
        if next & LEAF != 0 {
            return next & SUNLIT != 0;
        }
        index = next as usize;
    }
}

#[test]
fn only_leaves_listing_a_sun_are_sunlit_in_scene_space() {
    let sun = MeshLight { effect: LightEffect::Sunlight, ..MeshLight::default() };
    let lamp = MeshLight::default();
    let lights = FxHashMap::from_iter([(7, sun), (9, lamp)]);
    let leaf = |permeating| Leaf { zone: 0, permeating, volumetric: -1, visible_zones: 0 };
    let node = BspNode {
        plane: [0.0, 1.0, 0.0, 100.0],
        node_flags: 0,
        vert_pool: 0,
        surface: 0,
        back: None,
        front: None,
        coplanar: None,
        collision_bound: None,
        render_bound: None,
        zones: [0; 2],
        num_vertices: 0,
        leaves: [1, 0],
        section: None,
        first_vertex: 0,
        light_map: None,
    };
    let model = Model { nodes: vec![node], leaves: vec![leaf(0), leaf(2)], lights: vec![7, 0, 9, 0], ..Model::default() };
    let origin = Vec3::new(0.0, 0.0, 50.0);
    let nodes = sun_nodes(&model, &lights, origin);
    assert!(point_sunlit(&nodes, Vec3::new(0.0, 0.0, 151.0)));
    assert!(!point_sunlit(&nodes, Vec3::new(0.0, 0.0, 149.0)));
    assert!(point_sunlit(&[OPEN], Vec3::ZERO));
}
