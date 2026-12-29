use super::*;

#[test]
fn the_hold_ends_after_enough_quiet_frames_in_a_row() {
    let mut hold = RevealHold::new(HOLD_LIMIT);
    assert!(!(1..CALM_FRAMES).any(|_| hold.over_after(0.01, 0)));
    assert!(!hold.over_after(0.01, 3), "a pipeline queued again starts the count over");
    assert!(!(1..CALM_FRAMES).any(|_| hold.over_after(0.01, 0)));
    assert!(!hold.over_after(0.01, 0));
    assert_eq!(hold.normal, Some(0));
    assert!(!hold.over_after(0.01, 1));
    assert!(!(1..NORMAL_FRAMES).any(|_| hold.over_after(0.01, 0)));
    assert!(hold.over_after(0.01, 0));
}

#[test]
fn a_pipeline_that_never_finishes_ends_the_hold_at_the_limit() {
    let mut hold = RevealHold::new(HOLD_LIMIT);
    assert!(!hold.over_after(HOLD_LIMIT * 2.0, 1), "the map's first frame is not waiting");
    assert!(!hold.over_after(HOLD_LIMIT * 0.5, 1));
    assert!(!hold.over_after(HOLD_LIMIT * 0.25, 1));
    assert!(!hold.over_after(HOLD_LIMIT * 0.25, 1));
    assert_eq!(hold.normal, Some(0));
    assert!(!(1..NORMAL_FRAMES).any(|_| hold.over_after(0.01, 1)));
    assert!(hold.over_after(0.01, 1));
}

#[test]
fn a_draining_queue_gets_bounded_extra_time() {
    let mut hold = RevealHold::new(HOLD_LIMIT);
    hold.over_after(0.0, 100);
    hold.over_after(HOLD_LIMIT, 80);
    assert!(hold.normal.is_none());
    for remaining in (1..=8).rev() {
        hold.over_after(0.25, remaining);
    }
    assert_eq!(hold.normal, Some(0));
}

#[test]
fn without_a_shown_world_nothing_is_held() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<Play>();
    world.init_resource::<Time<Real>>();
    world.init_resource::<CompilingPipelines>();
    world.init_resource::<SpawnsPending>();
    world.run_system_cached(release_reveal).expect("running the release");
    assert!(world.resource::<Play>().world().is_none());
}

#[test]
fn nothing_is_unready_in_a_bare_world() {
    let mut world = bevy::ecs::world::World::new();
    assert_eq!(unready(world.get_resource::<CompilingPipelines>(), world.get_resource::<SpawnsPending>()), 0);
    world.init_resource::<CompilingPipelines>();
    world.init_resource::<SpawnsPending>();
    assert_eq!(unready(world.get_resource::<CompilingPipelines>(), world.get_resource::<SpawnsPending>()), 0);
}
