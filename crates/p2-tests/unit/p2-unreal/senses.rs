use super::*;

#[test]
fn a_trigger_is_watched_only_strictly_inside_its_reach_and_cone() {
    let (trigger, seen, ahead) = (Vector::ZERO, Vector::new(1000.0, 0.0, 0.0), Vector::new(1.0, 0.0, 0.0));
    assert!(watched(trigger, 3000.0, Vector::new(-2999.0, 0.0, 0.0), ahead, seen, 0.96));
    assert!(!watched(trigger, 3000.0, Vector::new(-3000.0, 0.0, 0.0), ahead, seen, 0.96));
    assert!(!watched(trigger, 3000.0, Vector::ZERO, Vector::new(-1.0, 0.0, 0.0), seen, 0.96));
    assert!(!watched(trigger, 3000.0, Vector::ZERO, ahead, seen, 1.0));
    assert!(watched(trigger, 3000.0, Vector::ZERO, Vector::new(0.98, 0.199, 0.0), seen, 0.96));
    assert!(!watched(trigger, 3000.0, Vector::ZERO, Vector::new(0.95, 0.312, 0.0), seen, 0.96));
}

#[test]
fn a_player_view_reaches_by_radius_and_squares_the_facing() {
    let ahead = Some(Vector::new(1.0, 0.0, 0.0));
    assert!(within_player_view(Vector::new(1000.0, 0.0, 0.0), 10.0, ahead));
    assert!(!within_player_view(Vector::new(1200.0, 0.0, 0.0), 10.0, ahead));
    assert!(within_player_view(Vector::new(-1000.0, 0.0, 0.0), 10.0, ahead));
    assert!(!within_player_view(Vector::new(0.0, 1000.0, 0.0), 10.0, ahead));
    assert!(within_player_view(Vector::new(0.0, 1000.0, 0.0), 10.0, None));
}
