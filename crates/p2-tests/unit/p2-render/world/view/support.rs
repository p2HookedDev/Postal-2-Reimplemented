use zone_culling::{follower_zones, layers_by_zone};

pub(crate) fn two_zone_model() -> p2_assets::Model {
    let node = p2_assets::BspNode {
        plane: [0.0, 0.0, 1.0, 0.0],
        node_flags: 0,
        vert_pool: 0,
        surface: 0,
        back: None,
        front: None,
        coplanar: None,
        collision_bound: None,
        render_bound: None,
        zones: [1, 2],
        num_vertices: 0,
        leaves: [0, 1],
        section: None,
        first_vertex: 0,
        light_map: None,
    };
    p2_assets::Model {
        vectors: Vec::new(),
        points: Vec::new(),
        nodes: vec![node],
        surfaces: Vec::new(),
        verts: Vec::new(),
        num_shared_sides: 0,
        zones: Vec::new(),
        polys: 0,
        bounds: Vec::new(),
        leaf_hulls: Vec::new(),
        leaves: [1, 2].map(|zone| p2_assets::Leaf { zone, permeating: 0, volumetric: 0, visible_zones: 0 }).to_vec(),
        lights: Vec::new(),
        root_outside: true,
        linked: false,
        sections: Vec::new(),
        light_maps: Vec::new(),
        light_map_textures: Vec::new(),
    }
}
