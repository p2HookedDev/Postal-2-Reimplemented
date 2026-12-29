use p2_assets::Model;
use p2_math::{Plane, Vector};

use crate::{MAX_TREE_DEPTH, PlaneSide, child};

const NODE_NOT_CSG: u8 = 0x01;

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
#[path = "../../p2-tests/unit/p2-collision/fast_line.rs"]
mod tests;
