use p2_assets::{BspNode, Model, Terrain, Zone};
use p2_collision::StaticWorld;

use super::*;
use crate::NameId;
use crate::Value::{Int, Name};
use crate::world::trace;

const THRESHOLD: f32 = 256.0;
const WALL_THICKNESS: f32 = 16.0;
const LISTENER: Vector = Vector { x: -32.0, y: -32.0, z: 0.0 };
const BEHIND_WALL: Vector = Vector { x: 48.0, y: -32.0, z: 0.0 };

fn hearing_scene(tag: &str, at: Vector, threshold: f32) -> (TestVm, ObjectId, ObjectId, ObjectId) {
    let (mut vm, source) = noise_source(tag);
    let listener = spawn(&mut vm, CONTROLLER);
    let pawn = spawn(&mut vm, PAWN);
    assert!(vm.store.set(listener, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(pawn, Pawn::HearingThreshold, Float(threshold)));
    vm.store.set_vector(pawn, Actor::Location, at);
    (vm, source, listener, pawn)
}

fn hears(vm: &mut TestVm, listener: ObjectId, source: ObjectId, noise: Vector, loudness: f32) -> bool {
    vm.store.set_vector(source, Actor::Location, noise);
    vm.can_hear(listener, noise, loudness, source)
}

fn node(plane: [f32; 4], node_flags: u8, back: Option<usize>) -> BspNode {
    BspNode {
        plane, node_flags, vert_pool: 0, surface: 0, back, front: None, coplanar: None, collision_bound: None,
        render_bound: None, zones: [0; 2], num_vertices: 4, leaves: [0; 2], section: None, first_vertex: 0, light_map: None,
    }
}

fn build_wall_ending_at_y_zero(vm: &mut TestVm, thickness: f32) {
    let nodes = vec![node([-1.0, 0.0, 0.0, 0.0], 0, Some(1)), node([1.0, 0.0, 0.0, thickness], 0, Some(2)), node([0.0, 1.0, 0.0, 0.0], 0, None)];
    let level = vm.level().map(|level| level.0);
    vm.cache_world_shapes(StaticWorld::new(Some(Model { nodes, ..Model::default() }), Vec::new(), level));
}

fn chain_navigation_points(vm: &mut TestVm, spots: &[Vector]) -> Vec<ObjectId> {
    let points: Vec<_> = spots.iter().map(|&spot| {
        let point = spawn(vm, NAVIGATION_POINT);
        vm.store.set_vector(point, Actor::Location, spot);
        assert!(vm.store.set(point, NavigationPoint::bPropagatesSound, Bool(true)));
        point
    }).collect();
    for pair in points.windows(2) {
        assert!(vm.store.set(pair[0], NavigationPoint::nextNavigationPoint, Object(Some(pair[1]))));
    }
    assert!(vm.store.set(vm.level().unwrap(), LevelInfo::NavigationPointList, Object(points.first().copied())));
    points
}

#[test]
fn noise_is_heard_up_to_and_at_the_reach_set_by_alertness_and_loudness() {
    let (mut vm, source, listener, pawn) = hearing_scene("hearing-reach", Vector::ZERO, 100.0);
    assert!(vm.store.set(pawn, Pawn::bSameZoneHearing, Bool(true)));
    for (alertness, loudness, reach) in [(0.0, 1.0, 100.0), (3.0, 1.0, 200.0), (0.0, 4.0, 200.0), (3.0, 0.25, 100.0), (-0.75, 1.0, 50.0), (-2.0, 1.0, 0.0)] {
        assert!(vm.store.set(pawn, Pawn::Alertness, Float(alertness)));
        let heard = [reach, reach + 1.0].map(|x| hears(&mut vm, listener, source, Vector::new(x, 0.0, 0.0), loudness));
        assert_eq!(heard, [true, false], "alertness {alertness}, loudness {loudness}, reach {reach}");
    }
}

#[test]
fn hearing_limit_follows_the_single_precision_range_calculation() {
    let (mut vm, source, listener, pawn) = hearing_scene("hearing-limit", Vector::ZERO, 100.0);
    assert!(vm.store.set(pawn, Pawn::bLOSHearing, Bool(true)));
    assert!(vm.store.set(pawn, Pawn::Alertness, Float(0.1)));
    assert!(hears(&mut vm, listener, source, Vector::new(77.0, 0.0, 0.0), 0.539));
    assert!(!hears(&mut vm, listener, source, Vector::new(121.0, 0.0, 0.0), 1.331));
}

#[test]
fn the_base_controller_receives_its_pawn_location_only_inside_sound_reach() {
    for call in [PLAY_SOUND, "PlayOwnedSound"] {
        let (mut vm, source) = noise_source(call);
        let listeners = [(true, 99.0), (true, 100.0), (false, 50.0)].map(|(player, x)| {
            let listener = spawn(&mut vm, CONTROLLER);
            let pawn = spawn(&mut vm, PAWN);
            assert!(vm.store.set(listener, Controller::Pawn, Object(Some(pawn))));
            assert!(vm.store.set(listener, Controller::bIsPlayer, Bool(player)));
            vm.store.set_vector(pawn, Actor::Location, Vector::new(x, 0.0, 0.0));
            listener
        });
        let mut args = [Object(Some(source)), Byte(1), Float(1.0), Bool(false), Float(1.0)];
        assert_eq!(vm.call_native(call, Some(source), &mut args).unwrap(), None);
        let heard = listeners.map(|listener| vm.store.get(listener, HEARD_AT));
        let at = |x| Some(crate::Value::Vector(Vector::new(x, 0.0, 0.0)));
        assert_eq!(heard, [at(99.0), at(0.0), at(0.0)], "{call}");
    }
}

#[test]
fn zone_hearing_uses_the_stored_regions_and_the_listeners_connectivity_row() {
    const OWN: u8 = 1;
    const ADJACENT: u8 = 65;
    let (mut vm, source, listener, pawn) = hearing_scene("hearing-zones", Vector::ZERO, THRESHOLD);
    let mut zones = vec![Zone { actor: 0, connectivity: [0; 4], last_render_time: 0.0 }; usize::from(ADJACENT) + 1];
    zones[usize::from(OWN)].connectivity[usize::from(ADJACENT / 64)] = 1 << (ADJACENT % 64);
    let level = vm.level().map(|level| level.0);
    vm.cache_world_shapes(StaticWorld::new(Some(Model { zones, ..Model::default() }), Vec::new(), level));
    let [own, adjacent] = [OWN, ADJACENT].map(|number| (spawn(&mut vm, PAWN), number));
    for (from, to, same_zone, adjacent_zone, heard) in [
        (own, own, false, false, false),
        (own, own, true, false, true),
        (own, own, false, true, true),
        (own, adjacent, false, false, false),
        (own, adjacent, true, false, false),
        (own, adjacent, false, true, true),
        (adjacent, own, false, true, false),
    ] {
        for (actor, (zone, number)) in [(pawn, from), (source, to)] {
            assert!(vm.store.set_members(actor, Actor::Region, [Object(Some(zone)), Int(0), Byte(number)]));
        }
        assert!(vm.store.set(pawn, Pawn::bSameZoneHearing, Bool(same_zone)));
        assert!(vm.store.set(pawn, Pawn::bAdjacentZoneHearing, Bool(adjacent_zone)));
        let result = hears(&mut vm, listener, source, Vector::new(10.0, 0.0, 0.0), 1.0);
        assert_eq!(result, heard, "zone {} to {}, same {same_zone}, adjacent {adjacent_zone}", from.1, to.1);
    }
}

#[test]
fn line_of_sight_hearing_needs_its_flag_and_stops_at_a_wall() {
    let (mut vm, source, listener, pawn) = hearing_scene("hearing-line", LISTENER, THRESHOLD);
    build_wall_ending_at_y_zero(&mut vm, WALL_THICKNESS);
    let beside = Vector::new(-32.0, 32.0, 0.0);
    for (flag, expected) in [(false, [false, false]), (true, [true, false])] {
        assert!(vm.store.set(pawn, Pawn::bLOSHearing, Bool(flag)));
        let heard = [beside, BEHIND_WALL].map(|noise| hears(&mut vm, listener, source, noise, 1.0));
        assert_eq!(heard, expected, "beside the listener, behind the wall; line of sight hearing {flag}");
    }
}

#[test]
fn muffled_hearing_weighs_the_distance_and_the_wall_thickness() {
    let (mut vm, source, listener, pawn) = hearing_scene("hearing-muffled", LISTENER, THRESHOLD);
    assert!(vm.store.set(pawn, Pawn::bLOSHearing, Bool(true)));
    for (thickness, threshold, muffled) in [(8.0, 256.0, true), (8.0, 128.0, false), (16.0, 256.0, false), (16.0, 512.0, true)] {
        build_wall_ending_at_y_zero(&mut vm, thickness);
        assert!(vm.store.set(pawn, Pawn::HearingThreshold, Float(threshold)));
        for (flag, heard) in [(false, false), (true, muffled)] {
            assert!(vm.store.set(pawn, Pawn::bMuffledHearing, Bool(flag)));
            assert_eq!(hears(&mut vm, listener, source, BEHIND_WALL, 1.0), heard, "wall {thickness}, threshold {threshold}, muffled hearing {flag}");
        }
    }
}

#[test]
fn a_muffled_return_trace_that_misses_keeps_the_first_hit() {
    const BLOCKS_FAST_LINES_ONLY: u8 = 0x20;
    const FLAT: u16 = 32767;
    let [eyes, noise] = [32.0, -32.0].map(|z| Vector::new(272.0, 8.0, z));
    let (mut vm, source, listener, pawn) = hearing_scene("hearing-one-sided", eyes, THRESHOLD);
    let floor = Model { nodes: vec![node([0.0, 0.0, 1.0, 0.0], BLOCKS_FAST_LINES_ONLY, None)], root_outside: true, ..Model::default() };
    let mut terrain = Terrain {
        width: 3, height: 3, heightmap: 0, location: Vector::new(256.0, 0.0, 0.0), scale: Vector::new(64.0, 64.0, 1.0),
        vertices: Vec::new(), vertex_colors: Vec::new(), quad_visibility: Vec::new(), edge_turn: Vec::new(),
        layers: Vec::new(), sector_size: 1, inverted: false, deco_layers: Vec::new(),
    };
    terrain.vertices = terrain.vertices_from_heights(&[FLAT; 9]);
    let level = vm.level().map(|level| level.0);
    vm.cache_world_shapes(StaticWorld::new(Some(floor), vec![Some(source.0)], level).with_terrains([(terrain, source.0)], |_| true));
    assert!(!vm.fast_line_clear(eyes, noise));
    let hits = [(eyes, noise), (noise, eyes)].map(|(from, to)| vm.first_hit(from, to, Vector::ZERO, Some(listener), trace::LEVEL).is_some());
    assert_eq!(hits, [true, false], "from the eyes, from the noise");
    assert!(vm.store.set(pawn, Pawn::bLOSHearing, Bool(true)));
    for muffled in [false, true] {
        assert!(vm.store.set(pawn, Pawn::bMuffledHearing, Bool(muffled)));
        assert_eq!(hears(&mut vm, listener, source, noise, 1.0), muffled);
    }
    vm.store.set_vector(pawn, Actor::Location, noise);
    assert!(!hears(&mut vm, listener, source, eyes, 1.0));
}

#[test]
fn hearing_around_a_corner_needs_a_near_sound_point_with_two_clear_lines() {
    let (mut vm, source, listener, pawn) = hearing_scene("hearing-corner", LISTENER, THRESHOLD);
    build_wall_ending_at_y_zero(&mut vm, WALL_THICKNESS);
    for flag in [Pawn::bLOSHearing, Pawn::bAroundCornerHearing] {
        assert!(vm.store.set(pawn, flag, Bool(true)));
    }
    let past_the_end = Vector::new(8.0, 32.0, 0.0);
    let point = chain_navigation_points(&mut vm, &[past_the_end])[0];
    assert!(!vm.fast_line_clear(LISTENER, BEHIND_WALL));
    for (spot, clear, heard) in [
        (past_the_end, [true, true], true),
        (Vector::new(-32.0, -64.0, 0.0), [true, false], false),
        (Vector::new(48.0, -64.0, 0.0), [false, true], false),
        (Vector::new(8.0, 96.0, 0.0), [true, true], false),
    ] {
        vm.store.set_vector(point, Actor::Location, spot);
        assert_eq!([LISTENER, BEHIND_WALL].map(|from| vm.fast_line_clear(from, spot)), clear, "{spot:?}");
        assert_eq!(hears(&mut vm, listener, source, BEHIND_WALL, 1.0), heard, "{spot:?}");
    }
    vm.store.set_vector(point, Actor::Location, past_the_end);
    vm.store.set_vector(source, Actor::Location, Vector::new(240.0, -32.0, 0.0));
    assert!(!vm.can_hear(listener, BEHIND_WALL, 1.0, source));
    vm.store.set_vector(source, Actor::Location, past_the_end);
    assert!(vm.can_hear(listener, BEHIND_WALL, 1.0, source));
    for (owner, flag) in [(pawn, Pawn::bLOSHearing), (pawn, Pawn::bAroundCornerHearing), (point, NavigationPoint::bPropagatesSound)] {
        for on in [false, true] {
            assert!(vm.store.set(owner, flag, Bool(on)));
            assert_eq!(hears(&mut vm, listener, source, BEHIND_WALL, 1.0), on, "{}", flag.declared().name);
        }
    }
}

#[test]
fn sound_corners_keep_the_32_cheapest_points_with_later_ties_first() {
    let mut vm = observer_fixture("sound-corners");
    let on_x = |x: u8| Vector::new(f32::from(x), 0.0, 0.0);
    let [ties_with_1, ties_with_31, silent] = [Vector::new(0.0, 1.1, 0.0), Vector::new(0.0, 31.0, 0.0), Vector::new(0.0, 0.0, 2.0)];
    let spots: Vec<_> = (1..=36).rev().map(on_x).chain([ties_with_1, ties_with_31, silent]).collect();
    let points = chain_navigation_points(&mut vm, &spots);
    assert!(vm.store.set(points[points.len() - 1], NavigationPoint::bPropagatesSound, Bool(false)));
    let expected: Vec<_> = std::iter::once(ties_with_1).chain((1..=30).map(on_x)).chain([ties_with_31]).collect();
    assert_eq!(expected.len(), 32);
    assert_eq!(vm.sound_corners(Vector::ZERO, Vector::ZERO, 2000.0), expected);
}

const MAKER: f32 = 0.0;
const STRANGER: f32 = 10.0;
const MUTED: f32 = 20.0;
const KIN: f32 = 30.0;
const DEAF: f32 = 40.0;
const DISTANT: f32 = 5000.0;
const CROWD: [f32; 5] = [STRANGER, MUTED, KIN, DEAF, DISTANT];
const DISABLE: &str = "Disable";
const ENABLE: &str = "Enable";

fn chain(vm: &TestVm) -> Vec<ObjectId> {
    let first = vm.store.read_or(vm.level().unwrap(), LevelInfo::ControllerList, None);
    let next = |&id: &ObjectId| vm.store.read_or(id, Controller::nextController, None);
    std::iter::successors(first, next).take(CROWD.len() + 2).collect()
}

fn position(vm: &TestVm, controller: ObjectId) -> f32 {
    let pawn = vm.store.read_or(controller, Controller::Pawn, None).unwrap();
    vm.store.vector(pawn, Actor::Location).x
}

fn controller_at(vm: &TestVm, x: f32) -> ObjectId {
    chain(vm).into_iter().find(|&id| position(vm, id) == x).unwrap()
}

fn noises(vm: &TestVm) -> Vec<(f32, f32)> {
    chain(vm).into_iter().map(|id| (position(vm, id), vm.store.read_or(id, HEARD, 0.0))).collect()
}

fn expected_noises(muted: f32, kin: f32, stranger: f32) -> [(f32, f32); 6] {
    [(MUTED, muted), (DISTANT, 0.0), (DEAF, 0.0), (KIN, kin), (STRANGER, stranger), (MAKER, 0.0)]
}

fn tag_and_player(vm: &TestVm, controller: ObjectId) -> (&str, bool) {
    let tag = vm.store.read_or(controller, Actor::Tag, NameId::NONE);
    (vm.store.name(tag), vm.store.read_or(controller, Controller::bIsPlayer, false))
}

fn switch_probe(vm: &mut TestVm, native: &str, x: f32, event: &str) {
    let (id, event) = (controller_at(vm, x), vm.intern(event));
    assert_eq!(vm.call_native(native, Some(id), &mut [Name(event)]).unwrap(), None);
}

fn listening_crowd(tag: &str) -> (TestVm, ObjectId) {
    let (mut vm, source) = noise_source(tag);
    let [shared, other] = ["Shared", OTHER].map(|name| Name(vm.intern(name)));
    let maker = controller_at(&vm, MAKER);
    assert!(vm.store.set(maker, Controller::bIsPlayer, Bool(true)));
    assert!(vm.store.set(source, Actor::Tag, shared.clone()));
    for x in CROWD {
        let listener = spawn(&mut vm, CONTROLLER);
        let pawn = spawn(&mut vm, PAWN);
        assert!(vm.store.set(listener, Controller::Pawn, Object(Some(pawn))));
        assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(listener))));
        assert!(vm.store.set(listener, Actor::Tag, if x == STRANGER { other.clone() } else { shared.clone() }));
        assert!(vm.store.set(pawn, Actor::Tag, shared.clone()));
        assert!(vm.store.set(pawn, Pawn::HearingThreshold, Float(THRESHOLD)));
        assert!(vm.store.set(pawn, Pawn::bLOSHearing, Bool(x != DEAF)));
        vm.store.set_vector(pawn, Actor::Location, Vector::new(x, 0.0, 0.0));
    }
    let muted = controller_at(&vm, MUTED);
    assert_eq!(vm.call_native(ADD, Some(muted), &mut []).unwrap(), None);
    switch_probe(&mut vm, DISABLE, MUTED, HEAR_NOISE);
    (vm, source)
}

fn load_crowd(vm: &mut TestVm) -> (TestVm, ObjectId) {
    let mut loaded = crate::save::callbacks::saved_copy(vm, |loading| {
        let class = loading.find_class(PACKAGE, PAWN).unwrap();
        for _ in 0..16 {
            loading.new_object(class, None);
        }
    });
    assert!(loaded.finish_load().is_empty());
    assert_eq!(noises(&loaded), noises(vm));
    for (saved, id) in chain(vm).into_iter().zip(chain(&loaded)) {
        assert_ne!(saved, id);
        assert_eq!(tag_and_player(&loaded, id), tag_and_player(vm, saved));
        let pawn = loaded.store.read_or(id, Controller::Pawn, None).unwrap();
        assert_eq!(loaded.store.get(pawn, Pawn::Controller), Some(Object(Some(id))));
    }
    let source = loaded.store.read_or(controller_at(&loaded, MAKER), Controller::Pawn, None).unwrap();
    assert_eq!(loaded.store.get(source, Actor::Instigator), Some(Object(Some(source))));
    (loaded, source)
}

#[test]
fn a_loaded_save_keeps_the_noise_memory_the_listener_order_and_the_disabled_listener() {
    let (mut vm, source) = listening_crowd("hearing-after-load");
    emit(&mut vm, source, 2.0);
    assert_eq!(noises(&vm), expected_noises(0.0, 1.0, 1.0));
    let (mut loaded, loaded_source) = load_crowd(&mut vm);
    for (name, vm, source) in [("unsaved", &mut vm, source), ("loaded", &mut loaded, loaded_source)] {
        for (wait, volume, near) in [(0.0, 1.8, 1.0), (0.0, 3.0, 1.5), (0.15, 1.0, 1.5), (0.1, 1.0, 0.5)] {
            vm.advance_level_time(wait);
            emit(vm, source, volume);
            assert_eq!(noises(vm), expected_noises(0.0, near, near), "{name}: volume {volume} after {wait}");
        }
        switch_probe(vm, ENABLE, MUTED, HEAR_NOISE);
        vm.advance_level_time(0.25);
        emit(vm, source, 2.0);
        assert_eq!(noises(vm), expected_noises(1.0, 1.0, 1.0), "{name}: enabled again");
    }
}

#[test]
fn noise_and_sound_events_stay_separately_disabled_after_a_load() {
    let (mut vm, source) = listening_crowd("hearing-events-after-load");
    for x in [MUTED, STRANGER, DEAF, DISTANT] {
        let listener = controller_at(&vm, x);
        assert!(vm.store.set(listener, Controller::bIsPlayer, Bool(true)));
    }
    switch_probe(&mut vm, DISABLE, STRANGER, AI_HEAR_SOUND);
    let (mut loaded, loaded_source) = load_crowd(&mut vm);
    let play = |vm: &mut TestVm, source| -> Vec<f32> {
        let mut args = [Object(Some(source)), Byte(1), Float(1.0), Bool(false), Float(1.0)];
        assert_eq!(vm.call_native(PLAY_SOUND, Some(source), &mut args).unwrap(), None);
        chain(vm).into_iter().map(|id| vm.store.vector(id, HEARD_AT).x).collect()
    };
    for (name, vm, source) in [("unsaved", &mut vm, source), ("loaded", &mut loaded, loaded_source)] {
        assert_eq!(play(vm, source), [MUTED, 0.0, DEAF, 0.0, 0.0, 0.0], "{name}");
        assert_eq!(noises(vm), expected_noises(0.0, 0.0, 0.0), "{name}");
        emit(vm, source, 2.0);
        assert_eq!(noises(vm), expected_noises(0.0, 1.0, 1.0), "{name}");
        let kin = controller_at(vm, KIN);
        assert!(vm.store.set(kin, Controller::bIsPlayer, Bool(true)));
        switch_probe(vm, ENABLE, STRANGER, AI_HEAR_SOUND);
        assert_eq!(play(vm, source), [MUTED, 0.0, DEAF, KIN, STRANGER, 0.0], "{name}: both gates open");
    }
}

#[test]
fn disabling_pitch_at_the_device_keeps_the_script_sound_parameters_and_noise_delivery() {
    let (mut vm, source) = listening_crowd("hearing-device-pitch");
    vm.add_config("System", p2_package::Ini::parse("[ALAudio.ALAudioSubsystem]\nDisablePitch=True\n"));
    assert!(vm.audio().disable_pitch);
    let listener = controller_at(&vm, KIN);
    assert!(vm.store.set(listener, Controller::bIsPlayer, Bool(true)));
    let mut args = [Object(Some(source)), Byte(1), Float(1.0), Bool(false), Float(1.0), Float(1.25)];
    assert_eq!(vm.call_native(PLAY_SOUND, Some(source), &mut args).unwrap(), None);
    assert_eq!(vm.store.vector(listener, HEARD_PARAMETERS), Vector::new(0.5, 1.0, 1.25));
    assert_eq!(noises(&vm), expected_noises(0.0, 0.0, 0.0));
    emit(&mut vm, source, 2.0);
    assert_eq!(noises(&vm), expected_noises(0.0, 1.0, 1.0));
}

#[test]
fn a_non_player_maker_reaches_only_its_own_tag_until_its_enemy_is_a_player() {
    let (mut vm, source) = listening_crowd("hearing-tags");
    let [maker, rival] = [MAKER, DEAF].map(|x| controller_at(&vm, x));
    let rival_pawn = vm.store.read_or(rival, Controller::Pawn, None);
    assert!(vm.store.set(maker, Controller::bIsPlayer, Bool(false)));
    for (enemy, player, volume, kin, stranger) in [
        (None, false, 2.0, 1.0, 0.0),
        (rival_pawn, false, 3.0, 1.5, 0.0),
        (rival_pawn, true, 1.0, 0.5, 0.5),
        (None, true, 2.0, 1.0, 0.5),
    ] {
        assert!(vm.store.set(maker, Controller::Enemy, Object(enemy)));
        assert!(vm.store.set(rival, Controller::bIsPlayer, Bool(player)));
        vm.advance_level_time(0.25);
        emit(&mut vm, source, volume);
        assert_eq!(noises(&vm), expected_noises(0.0, kin, stranger), "enemy {enemy:?}, player {player}");
    }
}
