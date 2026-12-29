use super::*;
use crate::classes::{Actor, Controller, GameInfo, LevelInfo, Pawn};
use p2_math::Rotator;
use PropertyType as Ty;

const PACKAGE: &str = "Fixture";
const PAWN: &str = "Pawn";
const PLAYER: &str = "PlayerController";
const LEVEL: &str = "LevelInfo";
const GAME: &str = "GameInfo";
const WEAPON: &str = "Weapon";
const AIM: &str = "GetAssistedAimTarget";
const STAIR: &str = "FindStairRotation";

struct View {
    vm: Vm<Arc<Loader>>,
    level: ObjectId,
    player: ObjectId,
    pawn: ObjectId,
    blocker: ObjectId,
}

fn view_fixture(tag: &str) -> View {
    let (mut p, actor, _, _) = engine::trace_package();
    let rotation = structure(&mut p, "Rotator", &["Pitch", "Yaw", "Roll"], Ty::Int);
    p.property(actor, "Rotation", rotation, 0);
    p.property(actor, "LastRenderTime", Ty::Float, 0);
    p.property(actor, "Instigator", Ty::Object, 0);
    p.property(actor, "bWorldGeometry", Ty::Bool, 0);
    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, "Controller", Ty::Object, 0);
    p.int_property(pawn, "Health", 0);
    let player = p.class(PLAYER, Some(actor));
    p.property(player, PAWN, Ty::Object, 0);
    p.property(player, "GroundPitchTime", Ty::Float, 0);
    let level = p.class(LEVEL, Some(actor));
    p.property(level, "TimeSeconds", Ty::Float, 0);
    p.property(level, "NetMode", Ty::Byte, 0);
    p.property(level, "Game", Ty::Object, 0);
    let game = p.class(GAME, Some(actor));
    p.property(game, "AutoAim", Ty::Float, 0);
    p.class(WEAPON, Some(actor));
    let (mut vm, _, blocker) = fixture(p, tag);
    let [level, player, pawn] = [LEVEL, PLAYER, PAWN].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    vm.level = Some(level);
    View { vm, level, player, pawn, blocker }
}

#[test]
fn stair_pitch_wraps_in_place_only_on_active_frames_and_returns_the_smoothed_value() {
    let View { mut vm, level, player, pawn, .. } = view_fixture("view-stair");
    let call = |vm: &mut Vm<Arc<Loader>>, delta| vm.call_native(STAIR, Some(player), &mut [Float(delta)]).unwrap();
    let rotation = |pitch| Value::Rotator(Rotator::new(pitch, 100, -90));
    assert!(vm.store.set(player, Actor::Rotation, rotation(65535)));
    assert_eq!(call(&mut vm, 0.1), Some(Int(65535)));
    assert!(vm.store.set(player, Controller::Pawn, Object(Some(pawn))));
    assert_eq!(call(&mut vm, 0.33), Some(Int(65535)));
    assert_eq!(vm.store.get(player, Actor::Rotation), Some(rotation(65535)));
    assert!(vm.store.set(level, LevelInfo::TimeSeconds, Float(0.25)));
    assert_eq!(call(&mut vm, 0.1), Some(Int(-1)));
    assert_eq!(vm.store.get(player, Controller::GroundPitchTime), Some(Float(0.25)));
    for (pitch, stored) in [(32768, 32768), (32769, -32767), (65535, -1), (i32::MIN, i32::MIN)] {
        assert!(vm.store.set(player, Actor::Rotation, rotation(pitch)));
        assert_eq!(call(&mut vm, 0.1), Some(Int(stored)));
        assert_eq!(vm.store.get(player, Actor::Rotation), Some(rotation(stored)));
    }
    assert!(vm.store.set(player, Actor::Rotation, rotation(2000)));
    assert!(vm.store.set(level, LevelInfo::TimeSeconds, Float(0.5)));
    assert_eq!(call(&mut vm, 0.125), Some(Int(2000)));
    assert!(vm.store.set(level, LevelInfo::TimeSeconds, Float(0.51)));
    assert_eq!(call(&mut vm, 0.125), Some(Int(1000)));
    assert_eq!(vm.store.get(player, Actor::Rotation), Some(rotation(2000)));
}

#[test]
fn assisted_aim_uses_the_world_clock_and_first_visible_eligible_pawn() {
    let View { mut vm, level, player, pawn, blocker } = view_fixture("view-aim");
    let [game, weapon, first, second] = [GAME, WEAPON, PAWN, PAWN].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    let aim = |vm: &mut Vm<Arc<Loader>>| vm.call_native(AIM, Some(weapon), &mut [vector(0.0, 0.0, 0.0), Float(1.0)]).unwrap();
    assert!(vm.store.set(level, LevelInfo::Game, Object(Some(game))));
    assert!(vm.store.set(game, GameInfo::AutoAim, Float(0.85)));
    assert!(vm.store.set(pawn, Actor::Rotation, Value::Rotator(Rotator::new(0, 16384, 0))));
    for (id, x) in [(first, 200.0), (second, 50.0)] {
        assert!(vm.store.set(id, Actor::Location, vector(x, 0.0, 0.0)));
        assert!(vm.store.set(id, Actor::CollisionRadius, Float(10.0)));
        assert!(vm.store.set(id, Actor::CollisionHeight, Float(12.0)));
        assert!(vm.store.set(id, Pawn::Health, Int(1)));
        assert!(vm.store.set(id, Actor::LastRenderTime, Float(4096.0)));
    }
    vm.world.time_seconds = 4096.09999;
    assert!(vm.store.set(level, LevelInfo::TimeSeconds, Float(vm.world.time_seconds as f32)));
    assert_eq!(aim(&mut vm), Some(Object(None)));
    assert!(vm.store.set(weapon, Actor::Instigator, Object(Some(pawn))));
    assert_eq!(aim(&mut vm), Some(Object(None)));
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(player))));
    assert_eq!(aim(&mut vm), Some(Object(Some(first))));
    vm.world.time_seconds = 4096.10001;
    assert_eq!(aim(&mut vm), Some(Object(None)));
    for id in [first, second] {
        assert!(vm.store.set(id, Actor::LastRenderTime, Float(0.0)));
    }
    vm.world.time_seconds = 0.1;
    assert_eq!(aim(&mut vm), Some(Object(None)));
    vm.world.time_seconds = 0.0;
    assert!(vm.store.set(level, LevelInfo::TimeSeconds, Float(0.0)));
    assert!(vm.store.set(level, LevelInfo::NetMode, Byte(3)));
    assert_eq!(aim(&mut vm), Some(Object(None)));
    assert!(vm.store.set(level, LevelInfo::NetMode, Byte(0)));
    assert!(vm.store.set(game, GameInfo::AutoAim, Float(1.0)));
    assert_eq!(aim(&mut vm), Some(Object(None)));
    assert!(vm.store.set(game, GameInfo::AutoAim, Float(0.85)));
    for (y, z, expected) in [(19.0, 0.0, first), (21.0, 0.0, second), (0.0, 19.0, first), (0.0, 21.0, second)] {
        assert!(vm.store.set(first, Actor::Location, vector(200.0, y, z)));
        assert_eq!(aim(&mut vm), Some(Object(Some(expected))));
    }
    assert!(vm.store.set(first, Actor::Location, vector(200.0, 0.0, 0.0)));
    for flag in [Actor::bWorldGeometry, Actor::bCollideActors, Actor::bBlockZeroExtentTraces] {
        assert!(vm.store.set(blocker, flag, Bool(true)));
    }
    assert!(vm.store.set(blocker, Actor::Location, vector(100.0, 0.0, 0.0)));
    assert!(vm.store.set(blocker, Actor::CollisionRadius, Float(10.0)));
    assert!(vm.store.set(blocker, Actor::CollisionHeight, Float(10.0)));
    vm.relocate(blocker);
    assert_eq!(aim(&mut vm), Some(Object(Some(second))));
    assert!(vm.store.set(second, Pawn::Health, Int(0)));
    assert_eq!(aim(&mut vm), Some(Object(None)));
    assert!(vm.store.set(second, Pawn::Health, Int(1)));
    assert!(vm.store.set(second, Actor::bDeleteMe, Bool(true)));
    assert_eq!(aim(&mut vm), Some(Object(None)));
}
