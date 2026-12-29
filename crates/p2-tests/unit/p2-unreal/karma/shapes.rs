use super::*;

#[test]
fn box_corners_span_the_box() {
    let corners = box_corners([-1.0, -2.0, -3.0].into(), [1.0, 2.0, 3.0].into());
    assert!(corners.contains(&[-1.0, -2.0, -3.0].into()) && corners.contains(&[1.0, 2.0, 3.0].into()) && corners.contains(&[1.0, -2.0, 3.0].into()));
}

#[test]
fn props_without_shapes_are_the_mesh_box() {
    let placement = Placement { location: p2_math::Vector::ZERO, rotation: p2_math::Rotator::ZERO, scale: [2.0, 2.0, 2.0].into(), pre_pivot: [1.0, 0.0, 0.0].into() };
    let props = KMeshProps { inertia_tensor: [0.0; 6], com_nudge: [0.0; 3], geom: p2_assets::AggGeom::default() };
    let shapes = mesh_shapes(&props, ([-1.0; 3].into(), [1.0; 3].into()), &placement);
    let [Shape::Hull(points)] = shapes.as_slice() else { panic!("one hull") };
    assert!(points.contains(&[-4.0, -2.0, -2.0]) && points.contains(&[0.0, 2.0, 2.0]));
}
