use super::*;
use crate::classes::{Actor, Pawn};
use p2_assets::{BspNode, Model};
use p2_package::Loader;
use p2_test_package::{PackageBuilder, PropertyType as Ty};

const GROUND: f32 = -1744.0;
const ENGINE: &str = "Engine";
const ACTOR: &str = "Actor";
const FPS_PAWN: &str = "FPSPawn";
const PAWN: &str = "Pawn";
const CONTROLLER: &str = "Controller";
const LEVEL: &str = "LevelInfo";

#[path = "landing_tests/release.rs"]
mod release;

struct PawnPackage {
    package: PackageBuilder,
    vector: i32,
    actor: i32,
    physics: i32,
    base: i32,
    pawn: i32,
    fps_pawn: i32,
    owner: i32,
    controller: i32,
}

fn floor() -> Model {
    let node = BspNode {
        plane: [0.0, 0.0, 1.0, GROUND], node_flags: 0, vert_pool: 0, surface: 0, back: None, front: None,
        coplanar: None, collision_bound: Some(0), render_bound: None, zones: [0; 2], num_vertices: 4,
        leaves: [0; 2], section: None, first_vertex: 0, light_map: None,
    };
    let mut leaf_hulls = vec![0, -1];
    leaf_hulls.extend([-1000.0_f32, -1000.0, GROUND - 1000.0, 1000.0, 1000.0, GROUND].map(|v| v.to_bits() as i32));
    Model { nodes: vec![node], leaf_hulls, ..Model::default() }
}

fn pawn_package() -> PawnPackage {
    let mut p = PackageBuilder::new(ENGINE);
    let vec = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vec, axis, Ty::Float, 0);
    }
    let actor = p.class(ACTOR, None);
    for field in ["Location", "Velocity", "Acceleration"] {
        p.property(actor, field, Ty::Struct(vec), 0);
    }
    for field in ["CollisionRadius", "CollisionHeight"] {
        p.property(actor, field, Ty::Float, 0);
    }
    let physics = p.property(actor, "Physics", Ty::Byte, 0);
    let base = p.property(actor, "Base", Ty::Object, 0);
    p.property(actor, "bCollideWorld", Ty::Bool, 0);
    p.property(actor, "bMovable", Ty::Bool, 0);
    for flag in [Actor::bStasis, Actor::bCollideActors, Actor::bBlockNonZeroExtentTraces, Actor::bJustTeleported] {
        p.property(actor, flag.declared().name, Ty::Bool, 0);
    }
    let pawn = p.class(PAWN, Some(actor));
    let owner = p.property(pawn, CONTROLLER, Ty::Object, 0);
    p.property(pawn, "Floor", Ty::Struct(vec), 0);
    let fps_pawn = p.class(FPS_PAWN, Some(pawn));
    let controller = p.class(CONTROLLER, Some(actor));
    let level = p.class(LEVEL, Some(actor));
    p.property(level, crate::classes::ZoneInfo::KillZ.declared().name, Ty::Float, 0);
    PawnPackage { package: p, vector: vec, actor, physics, base, pawn, fps_pawn, owner, controller }
}

fn load(p: &PackageBuilder, tag: &str) -> Loader {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    loader
}

fn landing_pawn<'a>(loader: &'a Loader, kind: &str) -> (Vm<&'a Loader>, ObjectId, ObjectId, ObjectId) {
    let mut vm = Vm::new(loader);
    let [pawn, controller, level] = [kind, CONTROLLER, LEVEL].map(|name| {
        let class = vm.find_class(ENGINE, name).unwrap();
        vm.new_object(class, None)
    });
    vm.level = Some(level);
    vm.store.set_vector(pawn, Actor::Location, Vector::new(0.0, 0.0, GROUND + 80.0));
    vm.store.set(pawn, Actor::CollisionRadius, Value::Float(28.0));
    vm.store.set(pawn, Actor::CollisionHeight, Value::Float(72.0));
    vm.store.set(pawn, Actor::bCollideWorld, Value::Bool(true));
    vm.store.set(pawn, Actor::bMovable, Value::Bool(true));
    vm.store.set(pawn, Actor::Physics, Value::Byte(EPhysics::Falling as u8));
    vm.store.set(pawn, Pawn::Controller, Value::Object(Some(controller)));
    (vm, pawn, level, controller)
}

#[test]
fn pawn_sweeps_measure_slope_normals_and_step_onto_a_tread() {
    let loader = load(&pawn_package().package, "pawn-steps");
    for slope in [0.0, 0.5, 1.5] {
        let (mut vm, pawn, _, _) = landing_pawn(&loader, PAWN);
        let class = vm.find_class(ENGINE, ACTOR).unwrap();
        let tread = vm.new_object(class, None);
        for flag in [Actor::bCollideActors, Actor::bBlockNonZeroExtentTraces] {
            assert!(vm.store.set(tread, flag, Value::Bool(true)));
        }
        let rise = 20.0;
        let face = [[32.0, -256.0, rise - slope * 96.0], [224.0, -256.0, rise + slope * 96.0], [128.0, 256.0, rise]];
        vm.world.set_test_mesh(tread, [face], [0]);
        let start = Vector::new(128.0, 0.0, 160.0);
        let floor = vm.find_floor(pawn, start, 28.0, 72.0, 100.0).unwrap();
        let normal = Vector::new(-slope, 0.0, 1.0).safe_normal();
        assert!((floor.normal - normal).size() < 0.001, "{floor:?}");
        assert_eq!(floor.normal.z >= MIN_FLOOR_Z, slope < 1.5);
        if slope == 0.0 {
            vm.store.set_vector(pawn, Actor::Location, Vector::new(0.0, 0.0, 78.0));
            vm.store.set(pawn, Actor::Physics, Value::Byte(EPhysics::Walking as u8));
            let forward = Vector::new(1.0, 0.0, 0.0);
            let wall = MoveHit { time: 0.0, actor: Some(tread), normal: forward * -1.0 };
            vm.step_up(pawn, Vector::new(0.0, 0.0, -1.0), forward, forward * 128.0, wall, 0).unwrap();
            let at = vm.store.location(pawn);
            assert!((at.x - 128.0).abs() < 0.001 && (92.0..97.0).contains(&at.z), "{at:?}");
        }
    }
}

#[test]
fn zero_size_projectile_reports_the_level_and_stops_clear_of_the_floor() {
    use p2_script::flags::{CPF_PARM, FUNC_EVENT};
    use p2_test_package::{Script, token::Token};

    const PROJECTILE: &str = "Projectile";
    const HIT: &str = "HitWall";
    const CONTACT: &str = "Contact";
    const NORMAL: &str = "Normal";

    let PawnPackage { package: mut p, vector, actor, .. } = pawn_package();
    let projectile = p.class(PROJECTILE, Some(actor));
    p.property(projectile, crate::classes::Projectile::MaxSpeed.declared().name, Ty::Float, 0);
    let contact = p.property(projectile, CONTACT, Ty::Object, 0);
    let normal = p.property(projectile, NORMAL, Ty::Struct(vector), 0);
    p.probe(projectile, crate::states::probe_bit(HIT).unwrap());
    let hit = p.function(projectile, HIT, FUNC_EVENT);
    let direction = p.property(hit, "HitNormal", Ty::Struct(vector), CPF_PARM);
    let wall = p.property(hit, "Wall", Ty::Object, CPF_PARM);
    p.script(hit, Script::new()
        .token(Token::Let).token(Token::InstanceVariable).object(contact).token(Token::LocalVariable).object(wall)
        .token(Token::Let).token(Token::InstanceVariable).object(normal).token(Token::LocalVariable).object(direction)
        .return_void());
    let loader = load(&p, "projectile-floor");
    let mut vm = Vm::new(&loader);
    let [level, projectile] = [LEVEL, PROJECTILE].map(|name| vm.find_class(ENGINE, name).unwrap());
    let level = vm.new_object(level, None);
    vm.level = Some(level);
    assert!(vm.store.set(level, crate::classes::ZoneInfo::KillZ, Value::Float(GROUND - 128.0)));
    vm.cache_world_shapes(p2_collision::StaticWorld::new(Some(floor()), Vec::new(), Some(level.0)));
    let up = Vector::new(0.0, 0.0, 1.0);
    for collides in [true, false] {
        let shot = vm.new_object(projectile, None);
        assert!(vm.store.set(shot, Actor::bMovable, Value::Bool(true)));
        assert!(vm.store.set(shot, Actor::bCollideWorld, Value::Bool(collides)));
        assert!(vm.store.set(shot, Actor::Physics, Value::Byte(EPhysics::Projectile as u8)));
        assert!(vm.store.set(shot, crate::classes::Projectile::MaxSpeed, Value::Float(2048.0)));
        vm.store.set_vector(shot, Actor::Location, up * (GROUND + 64.0));
        vm.store.set_vector(shot, Actor::Velocity, up * -2048.0);
        vm.tick_actor(shot, 1.0 / 16.0).unwrap();
        let height = vm.store.location(shot).z - GROUND;
        let expected = if collides { 2.5 } else { -64.0 };
        assert!((height - expected).abs() < 0.001, "projectile stopped at {height} above the floor");
        assert_eq!(vm.store.get(shot, CONTACT), Some(Value::Object(collides.then_some(level))));
        assert_eq!(vm.store.vector(shot, NORMAL), if collides { up } else { Vector::ZERO });
    }
}

#[test]
fn landing_on_bsp_settles_before_the_next_tick() {
    let loader = load(&pawn_package().package, "bsp-landing");
    for (kind, hz) in [PAWN, FPS_PAWN].into_iter().flat_map(|kind| [20, 60, 120, 240, 267].map(|hz| (kind, hz))) {
        let (mut vm, pawn, level, controller) = landing_pawn(&loader, kind);
        let sleeper = if kind == FPS_PAWN { controller } else { pawn };
        vm.cache_world_shapes(p2_collision::StaticWorld::new(Some(floor()), Vec::new(), Some(level.0)));
        let dt = 1.0 / hz as f32;
        for _ in 0..hz {
            vm.tick_actor(pawn, dt).unwrap();
            if vm.store.physics_of(pawn) == Some(EPhysics::Walking) {
                break;
            }
        }
        let z = vm.store.location(pawn).z - GROUND;
        assert_eq!(vm.store.physics_of(pawn), Some(EPhysics::Walking), "{hz} Hz at {z}");
        assert_eq!(vm.store.get(pawn, Actor::Base), Some(Value::Object(Some(level))));
        assert_eq!(vm.store.vector(pawn, Pawn::Floor), Vector::new(0.0, 0.0, 1.0));
        let contact = vm.store.location(pawn);
        vm.advance_level_time(1.0);
        assert!(vm.store.set(sleeper, Actor::bStasis, Value::Bool(true)));
        for _ in 0..hz {
            vm.tick_actor(pawn, dt).unwrap();
            assert_eq!(vm.store.location(pawn), contact);
            assert_eq!(vm.store.get(pawn, Actor::Base), Some(Value::Object(Some(level))));
            assert_eq!(vm.store.physics_of(pawn), Some(EPhysics::Walking));
        }
        assert!(vm.store.set(sleeper, Actor::bStasis, Value::Bool(false)));
        vm.tick_actor(pawn, dt).unwrap();
        assert!((76.0..77.0).contains(&z), "{hz} Hz first Z {z}");
        assert!((vm.store.location(pawn).z - GROUND - 77.85).abs() < 0.001, "{hz} Hz settled");
    }
}
