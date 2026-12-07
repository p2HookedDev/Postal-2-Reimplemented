use p2_assets::Model;
use p2_math::{Plane, Vector};

use crate::{MAX_TREE_DEPTH, PlaneSide, child};

const NODE_NOT_CSG: u8 = 0x01;

/// Whether a line stays in empty space by the engine's quick BSP test, which reads only a node's not-CSG flag.
pub fn fast_line_check(model: &Model, start: Vector, end: Vector) -> bool {
    if model.nodes.is_empty() {
        return model.root_outside;
    }
    clear(model, Some(0), start, end, model.root_outside, model.nodes.len().min(MAX_TREE_DEPTH))
}

fn clear(model: &Model, mut node: Option<usize>, start: Vector, mut end: Vector, mut outside: bool, mut depth: usize) -> bool {
    while let Some(n) = node.and_then(|index| model.nodes.get(index)).filter(|_| depth > 0) {
        depth -= 1;
        let plane = Plane::from(n.plane);
        let (start_distance, end_distance) = (plane.distance(start), plane.distance(end));
        let (start_front, end_front) = (start_distance.is_sign_positive(), end_distance.is_sign_positive());
        let not_csg = n.node_flags & NODE_NOT_CSG != 0;
        let side_outside = move |front: bool| if not_csg { outside } else { front };
        if start_front != end_front {
            let middle = start.lerp(end, start_distance / (start_distance - end_distance));
            if !clear(model, child(n, PlaneSide::of(end_front)), end, middle, side_outside(end_front), depth) {
                return false;
            }
            end = middle;
        }
        outside = side_outside(start_front);
        node = child(n, PlaneSide::of(start_front));
    }
    outside
}

#[cfg(test)]
mod tests {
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
}
