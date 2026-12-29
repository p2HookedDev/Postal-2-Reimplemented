use super::*;

#[path = "sweep/contact.rs"]
mod contact;

#[test]
fn movers_and_world_geometry_follow_collide_world_alone() {
    for collide_actors in [false, true] {
        for collide_world in [false, true] {
            let flags = move_trace_flags(collide_actors, collide_world);
            assert_eq!(flags & (trace::MOVERS | trace::LEVEL_GEOMETRY) != 0, collide_world);
            assert_eq!(flags & (trace::PAWNS | trace::VOLUMES | trace::OTHERS) != 0, collide_actors);
            assert_eq!(flags & (trace::ONLY_PROJ_ACTOR | trace::BLOCKING), 0);
        }
    }
}

#[test]
fn a_stop_inside_the_overshoot_is_pulled_back_and_counts_as_a_hit() {
    let delta = Vector::new(10.0, 0.0, 0.0);
    assert_eq!(pulled_back(delta, 1.0), (delta, 1.0));
    let (moved, time) = pulled_back(delta, 11.0 / 12.0);
    assert!((moved.x - 9.0).abs() < 1e-4 && (time - 0.9).abs() < 1e-4);
    assert_eq!(pulled_back(delta, 2.0 / 12.0), (Vector::ZERO, 0.0));
}
