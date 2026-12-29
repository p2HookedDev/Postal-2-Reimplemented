use super::{Frame, UNIT, Vector, box_sphere, transform_sphere};

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-4)
}

#[test]
fn the_identity_keeps_a_sphere() {
    assert!(near(transform_sphere(&UNIT, [1.0, 2.0, 3.0, 4.0]), [1.0, 2.0, 3.0, 4.0]));
}

#[test]
fn a_sphere_moves_with_the_frame_and_grows_by_its_longest_axis() {
    let frame = Frame { axes: [[2.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 1.0]], origin: [10.0, 20.0, 30.0] };
    assert!(near(transform_sphere(&frame, [1.0, 1.0, 1.0, 5.0]), [12.0, 23.0, 31.0, 15.0]));
}

#[test]
fn a_turn_does_not_change_the_radius() {
    let frame = Frame { axes: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], origin: [0.0; 3] };
    assert!(near(transform_sphere(&frame, [1.0, 0.0, 0.0, 7.0]), [0.0, 1.0, 0.0, 7.0]));
}

#[test]
fn a_box_sphere_reaches_past_the_corners_by_a_thousandth() {
    let sphere = box_sphere(Vector::new(0.0, 160.0, 295.0), Vector::new(200.0, 240.0, 305.0));
    assert!(near(sphere, [100.0, 200.0, 300.0, 11625f32.sqrt() * 1.001]));
}
