use super::*;
use crate::enums::EPhysics;

pub(super) const RANDOM: &str = "FindRandomDest";
pub(super) const CHOOSE: &str = "ChooseNode";
const CLEAR: &str = "ClearPaths";
const NEAREST: &str = "FindPathTowardNearest";
const TOWARD: &str = "FindPathToward";
const POINT: &str = "FindPathTo";
const UNVISITED: i32 = 10_000_000;

#[test]
fn clearing_paths_resets_the_level_list_only_with_a_pawn() {
    let Search { mut vm, bot, pawn, start, spot, .. } = setup("path-clear");
    let links = [NavigationPoint::nextOrdered, NavigationPoint::prevOrdered, NavigationPoint::previousPath];
    for node in [start, spot] {
        assert!(vm.store.set(node, NavigationPoint::bEndPoint, Bool(true)));
        assert!(vm.store.set(node, NavigationPoint::visitedWeight, Int(17)));
        assert!(vm.store.set(node, NavigationPoint::ExtraCost, Int(8)));
        for field in links {
            assert!(vm.store.set(node, field, Object(Some(start))));
        }
    }
    assert!(vm.store.set(bot, Controller::Pawn, Object(None)));
    assert_eq!(vm.call_native(CLEAR, Some(bot), &mut []).unwrap(), None);
    assert_eq!(vm.store.get(spot, NavigationPoint::visitedWeight), Some(Int(17)));
    assert!(vm.store.set(bot, Controller::Pawn, Object(Some(pawn))));
    assert_eq!(vm.call_native(CLEAR, Some(bot), &mut []).unwrap(), None);
    for node in [start, spot] {
        assert_eq!(vm.store.get(node, NavigationPoint::bEndPoint), Some(Bool(false)));
        assert_eq!(vm.store.get(node, NavigationPoint::visitedWeight), Some(Int(UNVISITED)));
        assert_eq!(vm.store.get(node, NavigationPoint::cost), Some(Int(8)));
        for field in links {
            assert_eq!(vm.store.get(node, field), Some(Object(None)));
        }
    }
}

#[test]
fn route_searches_respect_retained_endpoints_and_exact_class_filters() {
    let Search { mut vm, bot, pawn, start, spot, .. } = setup("path-targets");
    let there = vector(100.0, 0.0, 0.0);
    assert!(vm.store.set(spot, Actor::Location, there.clone()));
    assert!(vm.store.set(pawn, Actor::Physics, Byte(EPhysics::Flying as u8)));
    assert!(vm.store.set(bot, Controller::PendingMover, Object(Some(start))));
    assert!(vm.store.set(bot, Controller::bPreparingMove, Bool(true)));
    assert_eq!(vm.call_native(TOWARD, Some(bot), &mut [Object(None)]).unwrap(), Some(Object(None)));
    assert_eq!(vm.store.get(bot, Controller::bPreparingMove), Some(Bool(true)));
    assert_eq!(vm.call_native(NEAREST, Some(bot), &mut [Object(None)]).unwrap(), Some(Object(None)));
    for (name, expected) in [(NAV, start), (SPOT, spot)] {
        let class = vm.find_class(PACKAGE, name).unwrap();
        let filter = Object(Some(vm.class_object(class)));
        assert_eq!(vm.call_native(NEAREST, Some(bot), &mut [filter]).unwrap(), Some(Object(Some(expected))));
        for id in [start, spot] {
            assert_eq!(vm.store.get(id, NavigationPoint::bEndPoint), Some(Bool(id == expected)));
        }
    }
    assert_eq!(vm.store.get(bot, Controller::PendingMover), Some(Object(None)));
    assert_eq!(vm.store.get(bot, Controller::bPreparingMove), Some(Bool(false)));
    for (name, target) in [(TOWARD, Object(Some(spot))), (POINT, there)] {
        assert!(vm.store.set(start, NavigationPoint::bEndPoint, Bool(true)));
        assert_eq!(vm.call_native(name, Some(bot), &mut [target.clone(), Bool(false)]).unwrap(), Some(Object(Some(start))));
        assert_eq!(vm.call_native(name, Some(bot), &mut [target]).unwrap(), Some(Object(Some(spot))));
        assert_eq!(vm.store.get(bot, Controller::RouteGoal), Some(Object(Some(spot))));
        assert_eq!(vm.store.get(spot, NavigationPoint::previousPath), Some(Object(Some(start))));
        assert_eq!(vm.store.get(pawn, Actor::Location), Some(vector(0.0, 0.0, 0.0)));
    }
}

#[test]
fn random_destination_preserves_an_assignment_without_a_pawn_and_resets_before_search() {
    let Search { mut vm, class, bot, pawn, start, spot, item } = setup("path-random");
    let choose = vm.find_function(class, CHOOSE).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(bot, Controller::Pawn, Object(None)));
        assert!(vm.store.set(bot, ITEM, Object(Some(item))));
        vm.call(&choose, Some(bot), class, []).unwrap();
        assert_eq!(vm.store.get(bot, ITEM), Some(Object(Some(item))));
        assert!(vm.store.set(bot, Controller::Pawn, Object(Some(pawn))));
        assert!(vm.store.set(pawn, Pawn::Controller, Object(None)));
        assert!(vm.store.set(start, NavigationPoint::visitedWeight, Int(7)));
        assert_eq!(vm.call_native(RANDOM, Some(bot), &mut [Bool(false)]).unwrap(), Some(Object(None)));
        assert_eq!(vm.store.get(start, NavigationPoint::visitedWeight), Some(Int(7)));
        vm.call(&choose, Some(bot), class, []).unwrap();
        assert_eq!(vm.store.get(bot, ITEM), Some(Object(None)));
        assert_eq!(vm.store.get(start, NavigationPoint::visitedWeight), Some(Int(UNVISITED)));
        assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(bot))));
        assert!(vm.store.set(start, NavigationPoint::bEndPoint, Bool(true)));
        vm.rng = p2_math::Rng::new(1);
        assert_eq!(vm.call_native(RANDOM, Some(bot), &mut [Bool(false)]).unwrap(), Some(Object(Some(spot))));
        assert_eq!(vm.store.get(start, NavigationPoint::bEndPoint), Some(Bool(false)));
        assert_eq!(vm.store.get(bot, Controller::RouteGoal), Some(Object(Some(spot))));
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
