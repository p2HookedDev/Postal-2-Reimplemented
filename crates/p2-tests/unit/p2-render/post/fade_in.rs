use super::*;
use p2_host::settings::MODERN_FADE_IN;

#[test]
fn the_band_ends_the_eyes_offset_past_the_cut() {
    assert_eq!(fade_band(1000.0, 10, 0.0), Some(750.0..1000.0));
    assert_eq!(fade_band(1000.0, 10, 48.0), Some(750.0..1048.0));
    let band = fade_band(1000.0, 4, 0.0).unwrap();
    assert!((band.start - 900.0).abs() < 0.01 && band.end == 1000.0);
}

#[test]
fn a_short_distance_keeps_a_band_wider_than_the_eyes_offset() {
    assert_eq!(fade_band(1000.0, 1, 48.0), Some(808.0..1048.0));
    assert_eq!(fade_band(100.0, 1, 48.0), Some(0.0..148.0));
}

#[test]
fn no_band_without_a_distance_or_a_level() {
    assert_eq!(fade_band(0.0, 5, 48.0), None);
    assert_eq!(fade_band(-500.0, 5, 48.0), None);
    assert_eq!(fade_band(1000.0, 0, 48.0), None);
}

#[test]
fn the_range_never_hides_what_the_game_still_shows() {
    let range = VisibilityRange { start_margin: 0.0..0.0, end_margin: fade_band(1000.0, 5, 48.0).unwrap(), use_aabb: false };
    assert!(!range.is_culled(1047.0) && range.is_culled(1048.0) && !range.is_abrupt());
}

#[test]
fn a_far_eye_fades_nothing() {
    assert_eq!(stepped_eye_offset(40.0), Some(48.0));
    assert_eq!(stepped_eye_offset(96.0), Some(96.0));
    assert_eq!(stepped_eye_offset(97.0), None);
}

#[test]
fn the_draws_are_walked_again_only_when_a_distance_or_a_draw_changes() {
    let actor = p2_handoff::ObjectId::from_index(1);
    let mut facts = FrameFacts { in_play: true, eye_to_view_target: Some(0.0), ..Default::default() };
    facts.cull_distances.insert(actor, 1000.0);
    let mut world = World::new();
    world.insert_resource(facts);
    world.insert_resource(Settings::read(|query| match query {
        p2_host::settings::MODERN_GRAPHICS => "True".to_owned(),
        MODERN_FADE_IN => "10".to_owned(),
        _ => String::new(),
    }));
    let root = world.spawn(ActorModel(actor)).id();
    let draw = world.spawn((Mesh3d::default(), ChildOf(root))).id();
    let fade = world.register_system(fade_by_cull_distance);
    let end = |world: &World, draw: Entity| world.get::<VisibilityRange>(draw).map(|range| range.end_margin.end);
    world.run_system(fade).unwrap();
    assert_eq!(end(&world, draw), Some(1000.0));
    let elsewhere = VisibilityRange { start_margin: 0.0..0.0, end_margin: 0.0..1.0, use_aabb: false };
    world.entity_mut(draw).insert(elsewhere.clone());
    world.run_system(fade).unwrap();
    assert_eq!(end(&world, draw), Some(1.0));
    let late = world.spawn((Mesh3d::default(), ChildOf(root))).id();
    world.run_system(fade).unwrap();
    assert_eq!((end(&world, draw), end(&world, late)), (Some(1000.0), Some(1000.0)));
    let mut facts = world.resource_mut::<FrameFacts>();
    facts.cull_distances.insert(actor, 2000.0);
    facts.cull_version += 1;
    world.entity_mut(draw).insert(elsewhere);
    world.run_system(fade).unwrap();
    assert_eq!((end(&world, draw), end(&world, late)), (Some(2000.0), Some(2000.0)));
}
