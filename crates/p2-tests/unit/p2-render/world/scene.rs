use super::*;

#[test]
fn an_actor_is_drawn_by_each_camera_whose_zones_its_box_touches() {
    assert_eq!(sky_and_world(&[54], Some(54)), (true, false));
    assert_eq!(sky_and_world(&[1, 54], Some(54)), (true, true));
    assert_eq!(sky_and_world(&[1], Some(54)), (false, true));
    assert_eq!(sky_and_world(&[], Some(54)), (false, true));
    assert_eq!(sky_and_world(&[1], None), (false, true));
}

#[test]
fn a_box_of_points_holds_every_point() {
    assert_eq!(points_box([[1.0, -2.0, 3.0], [-1.0, 4.0, 0.5]]), Some(([-1.0, -2.0, 0.5], [1.0, 4.0, 3.0])));
    assert_eq!(points_box(std::iter::empty()), None);
    assert_eq!(merged_box(([0.0; 3], [1.0; 3]), ([-1.0, 2.0, 0.5], [0.5, 3.0, 0.5])), ([-1.0, 0.0, 0.0], [1.0, 3.0, 1.0]));
}
