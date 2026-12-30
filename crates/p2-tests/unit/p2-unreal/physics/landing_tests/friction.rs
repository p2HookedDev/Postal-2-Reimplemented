use super::*;
use crate::classes::PhysicsVolume;

const VOLUME: &str = "PhysicsVolume";

fn walking_fixture(tag: &str) -> Loader {
    let mut setup = pawn_package();
    let p = &mut setup.package;
    for speed in [Pawn::GroundSpeed, Pawn::DesiredSpeed, Pawn::AccelRate, Pawn::WalkFriction] {
        p.property(setup.pawn, speed.declared().name, Ty::Float, 0);
    }
    p.property(setup.actor, Actor::PhysicsVolume.declared().name, Ty::Object, 0);
    let volume = p.class(VOLUME, Some(setup.actor));
    p.property(volume, PhysicsVolume::GroundFriction.declared().name, Ty::Float, 0);
    p.property(volume, PhysicsVolume::Gravity.declared().name, Ty::Struct(setup.vector), 0);
    load(p, tag)
}

fn walker<'a>(loader: &'a Loader, kind: &str, grip: f32) -> (Vm<&'a Loader>, ObjectId, ObjectId) {
    let (mut vm, pawn, level, _) = landing_pawn(loader, kind);
    for (field, value) in [(Pawn::GroundSpeed, 450.0), (Pawn::DesiredSpeed, 1.0), (Pawn::AccelRate, 2048.0), (Pawn::WalkFriction, grip)] {
        assert!(vm.store.set(pawn, field, Value::Float(value)));
    }
    assert!(vm.store.set(pawn, Actor::Physics, Value::Byte(EPhysics::Walking as u8)));
    (vm, pawn, level)
}

fn volume(vm: &mut Vm<&Loader>, grip: f32, gravity: f32) -> ObjectId {
    let class = vm.find_class(ENGINE, VOLUME).unwrap();
    let id = vm.new_object(class, None);
    assert!(vm.store.set(id, PhysicsVolume::GroundFriction, Value::Float(grip)));
    vm.store.set_vector(id, PhysicsVolume::Gravity, Vector::new(0.0, 0.0, gravity));
    id
}

#[test]
fn braking_uses_the_script_grip_unless_a_volume_overrides_it() {
    let loader = walking_fixture("walking-friction");
    for kind in [PAWN, FPS_PAWN] {
        for (grip, room, speed, expected) in [
            (1.0, None, 400.0, 351.06),
            (1.0, Some(8.0), 400.0, 351.06),
            (8.0, None, 400.0, 116.45),
            (1.0, Some(8.0_f32.next_up()), 400.0, 116.45),
            (1.0, Some(13.0), 400.0, 33.80),
            (1.0, Some(0.0), 400.0, 400.0),
            (1.0, Some(0.0), 9.0, 0.0),
            (1.0, Some(20.0), 400.0, 0.0),
        ] {
            let (mut vm, pawn, level) = walker(&loader, kind, grip);
            if let Some(value) = room {
                let area = volume(&mut vm, value, -1500.0);
                for id in [level, pawn] {
                    assert!(vm.store.set(id, Actor::PhysicsVolume, Value::Object(Some(area))));
                }
            }
            vm.cache_world_shapes(p2_collision::StaticWorld::new(Some(floor(GROUND)), Vec::new(), Some(level.0)));
            vm.store.set_vector(pawn, Actor::Velocity, Vector::new(speed, 0.0, 0.0));
            vm.phys_walking(pawn, 0.1, 0).unwrap();
            let velocity = vm.store.vector(pawn, Actor::Velocity);
            let case = format!("{kind}, grip {grip}, volume {room:?}, speed {speed}");
            assert_eq!(vm.store.physics_of(pawn), Some(EPhysics::Walking), "{case}");
            assert!((velocity.x - expected).abs() < 0.05, "{case} gave {velocity:?}");
            assert!((vm.store.location(pawn).x - expected * 0.1).abs() < 0.01, "{case}");
        }
    }
}

#[test]
fn crossing_a_volume_on_a_slope_uses_the_new_gravity_and_keeps_the_initial_grip() {
    let loader = walking_fixture("walking-slope-volume");
    for (initial, destination, grip, slide) in [
        (-1000.0, -1000.0, 1.0, -0.5),
        (-1000.0, -2000.0, 1.0, -1.0),
        (-2000.0, -1000.0, 1.0, -0.5),
        (-1000.0, -1000.0, 0.0, -1.0),
        (-1000.0, -2000.0, 8.0, 0.0),
    ] {
        let (mut vm, pawn, level) = walker(&loader, FPS_PAWN, grip);
        let before = volume(&mut vm, 8.0, initial);
        let after = volume(&mut vm, 13.0, destination);
        assert!(vm.store.set(pawn, Actor::PhysicsVolume, Value::Object(Some(before))));
        assert!(vm.store.set(level, Actor::PhysicsVolume, Value::Object(Some(after))));
        let class = vm.find_class(ENGINE, ACTOR).unwrap();
        let incline = vm.new_object(class, None);
        for flag in [Actor::bCollideActors, Actor::bBlockNonZeroExtentTraces] {
            assert!(vm.store.set(incline, flag, Value::Bool(true)));
        }
        let face = [[-256.0, -256.0, -128.0], [256.0, -256.0, 128.0], [0.0, 256.0, 0.0]];
        vm.world.set_test_mesh(incline, [face], [0]);
        vm.store.set_vector(pawn, Actor::Location, Vector::new(0.0, 0.0, 89.0));
        vm.store.set_vector(pawn, Actor::Velocity, Vector::new(0.0, 100.0, 0.0));
        vm.phys_walking(pawn, 0.05, 0).unwrap();
        let at = vm.store.location(pawn);
        assert_eq!(vm.store.physics_of(pawn), Some(EPhysics::Walking));
        assert_eq!(vm.live_physics_volume(pawn), Some(after));
        assert_eq!(vm.store.get(pawn, Actor::Base), Some(Value::Object(Some(incline))));
        assert!((at.x - slide).abs() < 0.001, "gravity {initial} to {destination}, grip {grip}, expected {slide}, got {at:?}");
    }
}

#[test]
fn a_turn_uses_the_walking_grip_and_an_unpossessed_pawn_stays_put() {
    let loader = walking_fixture("walking-turn");
    let (mut vm, pawn, level) = walker(&loader, FPS_PAWN, 1.0);
    vm.cache_world_shapes(p2_collision::StaticWorld::new(Some(floor(GROUND)), Vec::new(), Some(level.0)));
    vm.store.set_vector(pawn, Actor::Velocity, Vector::new(400.0, 0.0, 0.0));
    vm.store.set_vector(pawn, Actor::Acceleration, Vector::new(0.0, 2048.0, 0.0));
    vm.phys_walking(pawn, 0.02, 0).unwrap();
    let turned = vm.store.vector(pawn, Actor::Velocity);
    assert!((turned - Vector::new(392.0, 48.96, 0.0)).size() < 0.01, "{turned:?}");
    assert!(vm.store.set(pawn, Pawn::Controller, Value::Object(None)));
    let at = vm.store.location(pawn);
    vm.phys_walking(pawn, 0.02, 0).unwrap();
    assert_eq!(vm.store.location(pawn), at);
    assert_eq!(vm.store.vector(pawn, Actor::Velocity), turned);
}

#[test]
fn walking_accelerates_once_per_tick_before_collision_substeps() {
    let loader = walking_fixture("walking-acceleration");
    for (ticks, distance) in [(1, 20.25), (2, 15.245), (12, 11.074_167)] {
        let (mut vm, pawn, level) = walker(&loader, FPS_PAWN, 8.0);
        vm.cache_world_shapes(p2_collision::StaticWorld::new(Some(floor(GROUND)), Vec::new(), Some(level.0)));
        assert!(vm.store.set(pawn, Pawn::GroundSpeed, Value::Float(101.25)));
        assert!(vm.store.set(pawn, Pawn::AccelRate, Value::Float(512.0)));
        vm.store.set_vector(pawn, Actor::Acceleration, Vector::new(512.0, 0.0, 0.0));
        for _ in 0..ticks {
            vm.phys_walking(pawn, 0.2 / ticks as f32, 0).unwrap();
        }
        let velocity = vm.store.vector(pawn, Actor::Velocity);
        let at = vm.store.location(pawn);
        assert_eq!(vm.store.physics_of(pawn), Some(EPhysics::Walking));
        assert!((velocity - Vector::new(101.25, 0.0, 0.0)).size() < 0.001, "{ticks} ticks gave {velocity:?}");
        assert!((at.x - distance).abs() < 0.001, "{ticks} ticks gave {at:?}");
    }
}
