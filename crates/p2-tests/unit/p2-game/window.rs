use super::*;
use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;

const WORLD: u64 = 7;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Classic,
    Modern,
}

fn snapshot(mode: Mode, gamma: &str) -> Settings {
    Settings::read(|query| match query {
        settings::MODERN_GRAPHICS if mode == Mode::Modern => "True".to_owned(),
        settings::GAMMA => gamma.to_owned(),
        _ => String::new(),
    })
}

fn playing(mode: Mode) -> World {
    let mut world = World::new();
    world.insert_resource(snapshot(mode, "1"));
    world.init_resource::<PendingMode>();
    world.init_resource::<MenuBackground>();
    world
}

fn receive(world: &mut World, new: Option<Settings>, menu: Option<u64>) {
    receive_at(world, 0, Carried::Ready, new, menu);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Carried {
    Ready,
    Unready,
}

fn receive_at(world: &mut World, millis: u64, carried: Carried, new: Option<Settings>, menu: Option<u64>) {
    let (now, unready) = (Duration::from_millis(millis), carried == Carried::Unready);
    world
        .run_system_once(move |mut settings: ResMut<Settings>, mut pending: ResMut<PendingMode>, mut background: ResMut<MenuBackground>| {
            receive_settings(new.clone(), menu, now, unready, &mut settings, &mut pending, &mut background);
        })
        .unwrap();
}

fn assert_preparing(world: &mut World, old: &Settings) {
    next_frame(world);
    assert!(world.resource::<Settings>() == old);
    assert!(world.resource::<PendingMode>().0.is_some());
    assert_eq!(background(world), MenuBackground::Preparing);
}

fn next_frame(world: &mut World) {
    world.run_system_once(apply_pending_mode).unwrap();
}

fn background(world: &World) -> MenuBackground {
    *world.resource::<MenuBackground>()
}

#[test]
fn a_mode_change_behind_a_menu_waits_one_frame_for_the_copy() {
    for (old, new) in [(Mode::Classic, Mode::Modern), (Mode::Modern, Mode::Classic)] {
        let mut world = playing(old);
        receive(&mut world, Some(snapshot(new, "2")), Some(WORLD));
        assert!(*world.resource::<Settings>() == snapshot(old, "1"));
        assert_eq!(background(&world), MenuBackground::Capture { world: WORLD });
        next_frame(&mut world);
        assert!(*world.resource::<Settings>() == snapshot(new, "2"));
        assert_eq!(background(&world), MenuBackground::Hold { world: WORLD });
        receive(&mut world, None, Some(WORLD));
        assert_eq!(background(&world), MenuBackground::Hold { world: WORLD });
    }
}

#[test]
fn other_settings_and_changes_without_a_menu_apply_at_once() {
    for (new, menu) in [(snapshot(Mode::Classic, "2"), Some(WORLD)), (snapshot(Mode::Modern, "1"), None)] {
        let mut world = playing(Mode::Classic);
        receive(&mut world, Some(new.clone()), menu);
        assert!(*world.resource::<Settings>() == new);
        assert!(world.resource::<PendingMode>().0.is_none());
        assert_eq!(background(&world), MenuBackground::Live);
    }
}

#[test]
fn a_waiting_mode_applies_even_when_its_world_is_gone() {
    let mut world = playing(Mode::Classic);
    receive(&mut world, Some(snapshot(Mode::Modern, "1")), Some(WORLD));
    next_frame(&mut world);
    receive(&mut world, None, None);
    assert!(world.resource::<Settings>().modern_graphics());
    assert_eq!(background(&world), MenuBackground::Live);
}

#[test]
fn rapid_switches_end_in_the_last_mode() {
    let mut world = playing(Mode::Classic);
    receive(&mut world, Some(snapshot(Mode::Modern, "1")), Some(WORLD));
    next_frame(&mut world);
    receive(&mut world, Some(snapshot(Mode::Classic, "1")), Some(WORLD));
    assert!(world.resource::<Settings>().modern_graphics());
    assert_eq!(background(&world), MenuBackground::Capture { world: WORLD });
    next_frame(&mut world);
    assert!(!world.resource::<Settings>().modern_graphics());
    assert_eq!(background(&world), MenuBackground::Hold { world: WORLD });
}

#[test]
fn a_mode_change_waits_for_the_carried_items_and_then_takes_its_copy() {
    for (old, new) in [(Mode::Classic, Mode::Modern), (Mode::Modern, Mode::Classic)] {
        let mut world = playing(old);
        let menu = Some(WORLD);
        receive_at(&mut world, 1000, Carried::Unready, Some(snapshot(new, "2")), menu);
        assert_preparing(&mut world, &snapshot(old, "1"));
        receive_at(&mut world, 1100, Carried::Unready, None, menu);
        assert_preparing(&mut world, &snapshot(old, "1"));
        receive_at(&mut world, 1200, Carried::Ready, None, menu);
        assert!(*world.resource::<Settings>() == snapshot(old, "1"));
        assert_eq!(background(&world), MenuBackground::Capture { world: WORLD });
        next_frame(&mut world);
        assert!(*world.resource::<Settings>() == snapshot(new, "2"));
        assert_eq!(background(&world), MenuBackground::Hold { world: WORLD });
    }
}

#[test]
fn unready_items_delay_a_mode_change_by_the_limit_at_most() {
    let mut world = playing(Mode::Classic);
    receive_at(&mut world, 1000, Carried::Unready, Some(snapshot(Mode::Modern, "1")), Some(WORLD));
    receive_at(&mut world, 1349, Carried::Unready, None, Some(WORLD));
    assert_preparing(&mut world, &snapshot(Mode::Classic, "1"));
    receive_at(&mut world, 1350, Carried::Unready, None, Some(WORLD));
    assert_eq!(background(&world), MenuBackground::Capture { world: WORLD });
    next_frame(&mut world);
    assert!(world.resource::<Settings>().modern_graphics());
}

#[test]
fn a_newer_change_keeps_the_first_deadline() {
    let mut world = playing(Mode::Classic);
    for (millis, gamma) in [(1000, "1"), (1200, "2"), (1349, "3")] {
        receive_at(&mut world, millis, Carried::Unready, Some(snapshot(Mode::Modern, gamma)), Some(WORLD));
        assert_preparing(&mut world, &snapshot(Mode::Classic, "1"));
    }
    receive_at(&mut world, 1350, Carried::Unready, Some(snapshot(Mode::Modern, "4")), Some(WORLD));
    assert_eq!(background(&world), MenuBackground::Capture { world: WORLD });
    next_frame(&mut world);
    assert!(*world.resource::<Settings>() == snapshot(Mode::Modern, "4"));
}

#[test]
fn going_back_to_the_drawn_mode_cancels_the_wait() {
    let mut world = playing(Mode::Classic);
    receive_at(&mut world, 1000, Carried::Unready, Some(snapshot(Mode::Modern, "1")), Some(WORLD));
    receive_at(&mut world, 1100, Carried::Unready, Some(snapshot(Mode::Classic, "2")), Some(WORLD));
    for millis in [1200, 1400] {
        assert!(*world.resource::<Settings>() == snapshot(Mode::Classic, "2"));
        assert!(world.resource::<PendingMode>().0.is_none());
        assert_eq!(background(&world), MenuBackground::Live);
        next_frame(&mut world);
        receive_at(&mut world, millis, Carried::Unready, None, Some(WORLD));
    }
}

#[test]
fn a_waiting_change_applies_without_a_copy_once_its_menu_is_gone() {
    for (menu, newer, gamma) in [(None, None, "2"), (Some(WORLD + 1), None, "2"), (None, Some(snapshot(Mode::Modern, "3")), "3")] {
        let mut world = playing(Mode::Classic);
        receive_at(&mut world, 1000, Carried::Unready, Some(snapshot(Mode::Modern, "2")), Some(WORLD));
        receive_at(&mut world, 1100, Carried::Unready, newer, menu);
        assert!(*world.resource::<Settings>() == snapshot(Mode::Modern, gamma), "{menu:?}");
        assert!(world.resource::<PendingMode>().0.is_none(), "{menu:?}");
        assert_eq!(background(&world), MenuBackground::Live, "{menu:?}");
    }
}

#[test]
fn a_change_in_another_world_starts_its_own_wait() {
    let mut world = playing(Mode::Classic);
    receive_at(&mut world, 1000, Carried::Unready, Some(snapshot(Mode::Modern, "1")), Some(WORLD));
    let next = Some(WORLD + 1);
    receive_at(&mut world, 1300, Carried::Unready, Some(snapshot(Mode::Modern, "2")), next);
    receive_at(&mut world, 1649, Carried::Unready, None, next);
    assert_preparing(&mut world, &snapshot(Mode::Classic, "1"));
    receive_at(&mut world, 1650, Carried::Unready, None, next);
    assert_eq!(background(&world), MenuBackground::Capture { world: WORLD + 1 });
}

#[test]
fn unready_items_do_not_delay_other_changes() {
    for (new, menu) in [(snapshot(Mode::Classic, "2"), Some(WORLD)), (snapshot(Mode::Modern, "1"), None)] {
        let mut world = playing(Mode::Classic);
        receive_at(&mut world, 1000, Carried::Unready, Some(new.clone()), menu);
        assert!(*world.resource::<Settings>() == new);
        assert!(world.resource::<PendingMode>().0.is_none());
        assert_eq!(background(&world), MenuBackground::Live);
    }
}

#[test]
fn a_switch_behind_a_held_picture_does_not_wait() {
    let mut world = playing(Mode::Classic);
    receive(&mut world, Some(snapshot(Mode::Modern, "1")), Some(WORLD));
    next_frame(&mut world);
    receive_at(&mut world, 100, Carried::Unready, Some(snapshot(Mode::Classic, "1")), Some(WORLD));
    assert_eq!(background(&world), MenuBackground::Capture { world: WORLD });
    next_frame(&mut world);
    assert!(!world.resource::<Settings>().modern_graphics());
}
