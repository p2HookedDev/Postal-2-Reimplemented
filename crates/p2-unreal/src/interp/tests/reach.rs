use super::*;
use crate::classes::{Actor, Controller, Pawn};
use crate::enums::EPhysics;
use p2_test_package::DefaultValue;
use PropertyType as Ty;

const PACKAGE: &str = "Fixture";
const PAWN: &str = "Pawn";
const CONTROLLER: &str = "Controller";
const BOT: &str = "AIController";
const NODE: &str = "NavigationPoint";
const PICKUP: &str = "Pickup";
const MARKER: &str = "MyMarker";
const WATER: &str = "PhysicsVolume";
const ARRIVED: &str = "ReachedDestination";
const ACTOR: &str = "actorReachable";
const POINT: &str = "pointReachable";
const ADJUST: &str = "PickWallAdjust";

fn reach_fixture(tag: &str) -> (Vm<Arc<Loader>>, ObjectId, ObjectId, ObjectId) {
    let (mut p, actor, _, v) = engine::trace_package();
    p.property(actor, "Physics", Ty::Byte, 0);
    p.property(actor, WATER, Ty::Object, 0);
    p.property(actor, "bBlockActors", Ty::Bool, 0);
    p.default_value(actor, Actor::CollisionRadius.declared().name, DefaultValue::Float(10.0));
    p.default_value(actor, Actor::CollisionHeight.declared().name, DefaultValue::Float(20.0));
    p.class(NODE, Some(actor));
    let pickup = p.class(PICKUP, Some(actor));
    p.property(pickup, MARKER, Ty::Object, 0);
    let volume = p.class(WATER, Some(actor));
    p.property(volume, "bWaterVolume", Ty::Bool, 0);
    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, CONTROLLER, Ty::Object, 0);
    p.property(pawn, "Anchor", Ty::Object, 0);
    for field in ["bCanFly", "bCanSwim"] {
        p.property(pawn, field, Ty::Bool, 0);
    }
    for field in ["MeleeRange", "DestinationOffset"] {
        p.property(pawn, field, Ty::Float, 0);
    }
    let controller = p.class(CONTROLLER, Some(actor));
    p.property(controller, PAWN, Ty::Object, 0);
    p.property(controller, "Destination", v, 0);
    p.property(controller, "AdjustLoc", v, 0);
    p.property(controller, "bAdjusting", Ty::Bool, 0);
    p.class(BOT, Some(controller));
    let (mut vm, _, target) = fixture(p, tag);
    let [pawn, bot] = [PAWN, BOT].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(bot))));
    assert!(vm.store.set(bot, Controller::Pawn, Object(Some(pawn))));
    (vm, bot, pawn, target)
}

#[test]
fn arrival_uses_goal_kind_and_offset_at_inclusive_limits() {
    let (mut vm, _, pawn, target) = reach_fixture("reach-arrival");
    let [other, node] = [PAWN, NODE].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    assert_eq!(vm.call_native(ARRIVED, Some(pawn), &mut [Object(None)]).unwrap(), Some(Bool(false)));
    assert!(vm.store.set(pawn, Actor::Location, vector(100.0, 0.0, 0.0)));
    assert!(vm.store.set(pawn, Pawn::MeleeRange, Float(200.0)));
    assert!(vm.store.set(pawn, Pawn::DestinationOffset, Float(4.0)));
    for (goal, blocks, reach, height) in [(target, false, 14.0, 40.0), (target, true, 24.0, 40.0), (node, false, 24.0, 37.0), (other, false, 56.5, 20.0)] {
        assert!(vm.store.set(goal, Actor::bBlockActors, Bool(blocks)));
        for (x, z, expected) in [(reach, height, true), (reach + 0.5, 0.0, false), (0.0, -height - 1.0, false)] {
            assert!(vm.store.set(goal, Actor::Location, vector(100.0 + x, 0.0, z)));
            assert_eq!(vm.call_native(ARRIVED, Some(pawn), &mut [Object(Some(goal))]).unwrap(), Some(Bool(expected)), "{goal:?} {x} {z}");
        }
    }
}

#[test]
fn actor_range_uses_height_and_movement_ability_while_point_range_is_horizontal() {
    let (mut vm, bot, pawn, target) = reach_fixture("reach-ranges");
    let actor = |vm: &mut Vm<Arc<Loader>>, goal| vm.call_native(ACTOR, Some(bot), &mut [Object(goal)]).unwrap();
    assert_eq!(actor(&mut vm, None), Some(Bool(false)));
    assert!(vm.store.set(bot, Controller::Pawn, Object(None)));
    assert_eq!(actor(&mut vm, Some(target)), Some(Bool(false)));
    assert_eq!(vm.call_native(POINT, Some(bot), &mut [vector(0.0, 0.0, 0.0)]).unwrap(), Some(Bool(false)));
    assert!(vm.store.set(bot, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(pawn, Actor::Physics, Byte(EPhysics::Flying as u8)));
    assert_eq!(actor(&mut vm, Some(target)), Some(Bool(false)));
    assert!(vm.store.set(pawn, Pawn::bCanFly, Bool(true)));
    for (x, z, by_actor, by_point) in [(1200.0, 0.0, true, true), (1200.0, 10.0, false, true), (1201.0, 0.0, false, false)] {
        let at = vector(x, 0.0, z);
        assert!(vm.store.set(target, Actor::Location, at.clone()));
        assert_eq!(actor(&mut vm, Some(target)), Some(Bool(by_actor)), "{x} {z}");
        assert_eq!(vm.call_native(POINT, Some(bot), &mut [at]).unwrap(), Some(Bool(by_point)), "{x} {z}");
        assert_eq!(vm.store.get(pawn, Actor::Location), Some(vector(0.0, 0.0, 0.0)));
    }
    let volume = vm.find_class(PACKAGE, WATER).unwrap();
    let water = vm.new_object(volume, None);
    assert!(vm.store.set(water, crate::classes::PhysicsVolume::bWaterVolume, Bool(true)));
    assert!(vm.store.set(target, Actor::PhysicsVolume, Object(Some(water))));
    assert!(vm.store.set(target, Actor::Location, vector(1.0, 0.0, 0.0)));
    assert_eq!(actor(&mut vm, Some(target)), Some(Bool(false)));
    assert!(vm.store.set(pawn, Pawn::bCanSwim, Bool(true)));
    assert_eq!(actor(&mut vm, Some(target)), Some(Bool(true)));
    assert!(vm.store.set(target, Actor::bDeleteMe, Bool(true)));
    assert_eq!(actor(&mut vm, Some(target)), Some(Bool(false)));
}

#[test]
fn pickup_anchor_shortcut_uses_the_marker_and_a_strict_horizontal_distance() {
    let (mut vm, bot, pawn, _) = reach_fixture("reach-marker");
    let [node, pickup] = [NODE, PICKUP].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    assert!(vm.store.set(pawn, Pawn::Anchor, Object(Some(node))));
    assert!(vm.store.set(node, Actor::CollisionRadius, Float(60.0)));
    assert!(vm.store.set(pickup, MARKER, Object(Some(node))));
    assert!(vm.store.set(pickup, Actor::Location, vector(2000.0, 0.0, 0.0)));
    for (radius, x, expected) in [(10.0, 47.0, true), (10.0, 48.0, false), (120.0, 119.0, true), (121.0, 1.0, false)] {
        assert!(vm.store.set(pawn, Actor::CollisionRadius, Float(radius)));
        assert!(vm.store.set(node, Actor::Location, vector(x, 0.0, 20.0)));
        let result = vm.call_native(ACTOR, Some(bot), &mut [Object(Some(pickup))]).unwrap();
        assert_eq!(result, Some(Bool(expected)), "radius {radius}, x {x}");
    }
}

#[test]
fn wall_adjustment_follows_the_pawns_current_controller() {
    let (mut vm, caller, pawn, _) = reach_fixture("reach-wall");
    let adjust = |vm: &mut Vm<Arc<Loader>>| vm.call_native(ADJUST, Some(caller), &mut [vector(-1.0, 0.0, 0.0)]).unwrap();
    assert!(vm.store.set(caller, Controller::Pawn, Object(None)));
    assert_eq!(adjust(&mut vm), None);
    assert!(vm.store.set(caller, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(caller, Controller::Destination, vector(100.0, 0.0, 0.0)));
    assert!(vm.store.set(pawn, Pawn::Controller, Object(None)));
    assert_eq!(adjust(&mut vm), Some(Bool(false)));
    let class = vm.find_class(PACKAGE, BOT).unwrap();
    let owner = vm.new_object(class, None);
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(owner))));
    assert!(vm.store.set(owner, Controller::Destination, vector(0.0, 100.0, 0.0)));
    assert!(vm.store.set(pawn, Actor::Physics, Byte(EPhysics::Falling as u8)));
    assert_eq!(adjust(&mut vm), Some(Bool(false)));
    assert!(vm.store.set(pawn, Actor::Physics, Byte(EPhysics::Walking as u8)));
    assert_eq!(adjust(&mut vm), Some(Bool(true)));
    assert_eq!(vm.store.get(owner, Controller::AdjustLoc), Some(vector(31.0, 0.0, 0.0)));
    assert_eq!(vm.store.get(owner, Controller::bAdjusting), Some(Bool(true)));
    assert_eq!(vm.store.get(caller, Controller::bAdjusting), Some(Bool(false)));
}
