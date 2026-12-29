use p2_assets::BspNode;

use super::*;

fn floor(node_flags: u8, num_vertices: u8) -> Model {
    let node = BspNode {
        plane: [0.0, 0.0, 1.0, 0.0],
        node_flags,
        vert_pool: 0,
        surface: 0,
        back: None,
        front: None,
        coplanar: None,
        collision_bound: None,
        render_bound: None,
        zones: [0, 0],
        num_vertices,
        leaves: [0, 0],
        section: None,
        first_vertex: 0,
        light_map: None,
    };
    Model { nodes: vec![node], ..Model::default() }
}

#[test]
fn only_the_not_csg_flag_keeps_a_node_from_splitting_solid_from_empty() {
    let (above, higher, below) = (Vector::new(0.0, 0.0, 10.0), Vector::new(50.0, 0.0, 100.0), Vector::new(0.0, 0.0, -10.0));
    let bare = floor(0, 0);
    assert!(fast_line_check(&bare, above, higher));
    assert!(crate::line_check(&bare, above, higher).is_some());
    assert!(!fast_line_check(&bare, above, below));
    assert!(!fast_line_check(&bare, below, above));
    assert!(fast_line_check(&floor(0x20, 4), above, higher));
    assert!(!fast_line_check(&floor(NODE_NOT_CSG, 4), above, higher));
    assert!(!fast_line_check(&Model::default(), above, higher));
}
