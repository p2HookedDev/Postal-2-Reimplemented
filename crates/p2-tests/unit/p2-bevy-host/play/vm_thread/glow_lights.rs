use super::*;

#[test]
fn the_corona_cone_holds_what_is_in_front_within_its_reach() {
    let forward = Vector::from([1.0, 0.0, 0.0]);
    assert!(in_view_cone([100.0, 150.0, 0.0].into(), forward, 2.0));
    assert!(!in_view_cone([100.0, 250.0, 0.0].into(), forward, 2.0));
    assert!(!in_view_cone([-100.0, 0.0, 0.0].into(), forward, 2.0));
}
