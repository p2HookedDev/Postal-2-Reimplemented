use p2_assets::{BspNode, Model, Terrain, Zone};
use p2_collision::StaticWorld;

use super::*;
use crate::Value::Int;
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
    for call in ["PlaySound", "PlayOwnedSound"] {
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
        let heard = listeners.map(|listener| vm.store.get(listener, "HeardAt"));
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
