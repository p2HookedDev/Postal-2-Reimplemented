use super::*;
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::world::World;

#[test]
fn bindings_survive_repeated_targets_and_stay_scoped_to_the_view() {
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let mut groups = ViewBindGroups::default();
    let mut builds = 0;
    for (view, key, expected) in [(a, 1, 1), (a, 2, 2), (a, 2, 2), (a, 1, 1), (b, 1, 3), (a, 3, 4), (a, 2, 5)] {
        let built = groups.get_or_make(view, key, || { builds += 1; builds });
        assert_eq!(*built, expected);
    }
    for _ in 0..64 {
        groups.get_or_make(world.spawn_empty().id(), 1, || 0);
    }
    assert!(groups.0.len() <= 32);
}

#[test]
fn half_size_covers_odd_sides() {
    assert_eq!(half_size(UVec2::new(1921, 1080)), UVec2::new(961, 540));
    assert_eq!(half_size(UVec2::ONE), UVec2::ONE);
}

#[derive(Component, Debug, Clone, Copy, PartialEq)]
struct Pass(u8);

fn follow(world: &mut World, view: Entity, wanted: Option<Pass>) -> bool {
    world.clear_trackers();
    let shown = world.get::<Pass>(view).copied();
    follow_view_pass(world.commands().entity(view), shown.as_ref(), wanted);
    world.flush();
    world.entity(view).get_ref::<Pass>().is_some_and(|pass| pass.is_changed())
}

#[test]
fn a_view_pass_is_written_only_when_it_changes_and_taken_off_when_unwanted() {
    let mut world = World::new();
    let view = world.spawn_empty().id();
    assert!(follow(&mut world, view, Some(Pass(1))));
    assert!(!follow(&mut world, view, Some(Pass(1))), "the same pass is not written again");
    assert!(follow(&mut world, view, Some(Pass(2))));
    assert_eq!(world.get::<Pass>(view), Some(&Pass(2)));
    follow(&mut world, view, None);
    assert_eq!(world.get::<Pass>(view), None);
    follow(&mut world, view, None);
    assert_eq!(world.get::<Pass>(view), None);
}
