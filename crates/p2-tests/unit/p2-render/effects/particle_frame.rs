use super::*;

#[test]
fn the_nearest_discs_are_kept_nearest_first() {
    let disc = |x: f32| Vec4::new(x, 0.0, 0.0, 10.0);
    assert_eq!(nearest_discs(vec![disc(50.0), disc(-5.0), disc(20.0)], Vec3::ZERO, 2), [disc(-5.0), disc(20.0)]);
    assert_eq!(nearest_discs(Vec::new(), Vec3::ZERO, 2), []);
}

#[test]
fn leaving_a_level_drops_its_actors_and_repeats() {
    let mut drawn = DrawnParticles::default();
    drawn.actors.push(DrawnActor::default());
    drawn.repeats.push(DrawnRepeat { source: Entity::PLACEHOLDER, shown: DrawnActor::default() });
    let level = drawn.level;
    drawn.leave_level();
    assert!(drawn.actors.is_empty() && drawn.repeats.is_empty());
    assert_ne!(drawn.level, level);
}
