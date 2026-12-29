use super::*;

#[test]
fn zones_are_as_many_portal_steps_apart_as_the_shortest_way_takes() {
    let hops = hops_between(5, [[1, 2], [2, 3], [3, 1], [3, 1]].into_iter());
    assert_eq!(&hops[5..10], [255, 0, 1, 1, 255]);
    assert_eq!(&hops[10..15], [255, 1, 0, 1, 255]);
    assert_eq!(hops[4 * 5 + 4], 0);
    assert_eq!(hops[4 * 5 + 1], 255);
}

#[test]
fn a_sound_reaches_less_far_the_more_portals_lie_between() {
    assert_eq!(radius_multiplier(0), 1.0);
    assert!((radius_multiplier(1) - 0.85).abs() < 1e-6);
    assert!((radius_multiplier(2) - 0.85f32.powi(4)).abs() < 1e-6);
    assert_eq!(radius_multiplier(u8::MAX), 0.0);
}

#[test]
fn a_light_in_a_level_without_a_tree_names_no_zone() {
    assert!(light_zones(&Model::default(), Vector::default(), 1625.0).is_empty());
}
