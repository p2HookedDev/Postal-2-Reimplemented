use super::*;

#[test]
fn a_sound_starts_at_its_radius_then_glides_to_a_new_one_over_a_second() {
    let mut muffling = Muffling::new();
    assert_eq!(muffling.glide(35.0, 0.0), 35.0);
    assert_eq!(muffling.glide(35.0, 0.1), 35.0);
    assert!((muffling.glide(100.0, 0.5) - 67.5).abs() < 1e-3);
    assert!((muffling.glide(100.0, 0.5) - 100.0).abs() < 1e-3);
    assert!((muffling.glide(35.0, 0.25) - 83.75).abs() < 1e-3);
    assert_eq!(muffling.glide(0.0, 2.0), LEAST_RADIUS);
}

#[test]
fn a_changing_obstruction_keeps_the_last_settled_radius_until_the_target_holds() {
    let mut muffling = Muffling::new();
    assert_eq!(muffling.glide(100.0, 0.0), 100.0);
    assert_eq!(muffling.glide(35.0, 0.5), 67.5);
    assert_eq!(muffling.glide(100.0, 0.25), 100.0);
    assert_eq!(muffling.glide(35.0, 0.25), 83.75);
    assert_eq!(muffling.glide(20.0, 0.5), 60.0);
    assert_eq!(muffling.glide(20.0, 0.5), 20.0);
    assert_eq!(muffling.glide(100.0, 0.25), 40.0);
}

#[test]
fn the_radius_floor_applies_only_to_the_played_value() {
    let mut muffling = Muffling::new();
    assert_eq!(muffling.glide(100.0, 0.0), 100.0);
    assert_eq!(muffling.glide(0.0, 1.0), LEAST_RADIUS);
    assert_eq!(muffling.glide(100.0, 0.25), 25.0);
}

#[test]
fn a_hidden_sound_carries_its_zone_multiplier_times_the_hidden_share() {
    let mut muffling = Muffling::new();
    assert_eq!(muffling.heard_radius(None, 200.0, 0.0), 200.0);
    let mut hidden = Muffling::new();
    assert!((hidden.heard_radius(Some(0.5), 200.0, 0.0) - 35.0).abs() < 1e-3);
}

#[test]
fn the_vm_answers_for_a_live_actor_and_any_other_sound_takes_the_bsp_line() {
    let (live, gone) = (ObjectId::from_index(1), ObjectId::from_index(2));
    let mut world = PlayWorld::with_actors([]);
    world.frame.audio.muffling = vec![(live, Some(0.5))];
    world.frame.audio.zone_multipliers = vec![0.25];
    let level = |model| StaticWorld::new(Some(model), Vec::new(), None);
    let (open, solid) = (level(p2_assets::Model { root_outside: true, ..p2_assets::Model::default() }), level(p2_assets::Model::default()));
    let (listener, sound) = (Vector::ZERO, Vector::new(100.0, 0.0, 0.0));
    assert_eq!(world.muffle(&open, listener, Some(live), SoundPlace::FollowsActor, sound), Some(0.5));
    assert_eq!(world.muffle(&open, listener, Some(gone), SoundPlace::FollowsActor, sound), None);
    assert_eq!(world.muffle(&solid, listener, Some(gone), SoundPlace::FollowsActor, sound), Some(0.25));
    assert_eq!(world.muffle(&solid, listener, None, SoundPlace::FollowsActor, sound), Some(0.25));
}
