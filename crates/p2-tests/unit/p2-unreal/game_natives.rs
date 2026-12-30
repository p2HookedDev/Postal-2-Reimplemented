use super::*;

#[test]
fn point_to_line_dist_of_a_point_beside_the_segment() {
    let (distance, u) = point_to_line_dist([0.0; 3].into(), [10.0, 0.0, 0.0].into(), [5.0, 3.0, 4.0].into()).unwrap();
    assert!((distance - 5.0).abs() < 1e-5);
    assert!((u - 0.5).abs() < 1e-6);
    let (_, u) = point_to_line_dist([0.0; 3].into(), [10.0, 0.0, 0.0].into(), [20.0, 1.0, 0.0].into()).unwrap();
    assert!((u - 2.0).abs() < 1e-6);
    assert_eq!(point_to_line_dist([1.0; 3].into(), [1.0; 3].into(), [0.0; 3].into()), None);
}

#[test]
fn vectors_in_fuzz_is_strict() {
    assert!(vectors_in_fuzz([1.0, 2.0, 3.0].into(), [1.05, 1.95, 3.0].into(), 0.1));
    assert!(!vectors_in_fuzz([1.0, 2.0, 3.0].into(), [1.0, 2.0, 3.5].into(), 0.5));
    assert!(!vectors_in_fuzz([0.0; 3].into(), [0.0; 3].into(), 0.0));
}

#[test]
fn thick_line_hits_only_at_its_ends() {
    let (start, end) = ([0.0; 3], [1000.0, 0.0, 0.0]);
    assert!(thick_line_cylinder_collide(start.into(), end.into(), 10.0, 20.0, [30.0, 0.0, 10.0].into(), 25.0, 40.0));
    assert!(thick_line_cylinder_collide(start.into(), end.into(), 10.0, 20.0, [1000.0, 35.0, 0.0].into(), 25.0, 40.0));
    assert!(!thick_line_cylinder_collide(start.into(), end.into(), 10.0, 20.0, [1000.0, 0.0, 60.0].into(), 25.0, 40.0));
    assert!(!thick_line_cylinder_collide(start.into(), end.into(), 10.0, 20.0, [500.0, 0.0, 0.0].into(), 25.0, 40.0));
}

#[test]
fn a_spawn_moves_to_the_next_slot_and_counts_the_slots_used() {
    assert_eq!(next_particle_slot(0, 0, 3), (1, 1));
    assert_eq!(next_particle_slot(2, 1, 3), (0, 3));
    assert_eq!(next_particle_slot(1, 5, 3), (2, 5));
    assert_eq!(next_particle_slot(-1, 0, 0), (0, 0));
}

type TestVm = Vm<std::sync::Arc<p2_package::Loader>>;
const STRIP: &str = "StripEmitter";
const SPRITE: &str = "SuperSpriteEmitter";
const RESIZE: &str = "SetMaxParticles";
const SPAWN: &str = "SpawnParticle";
const TRAIL: &str = "SpawnParticleLength";
const FORCE: &str = "ForceSpawn";
const PROJECT: &str = "SetProjectionNormal";

fn emitter_vm(folder: &str) -> (TestVm, ObjectId, ObjectId, ObjectId) {
    use p2_test_package::{PackageBuilder, PropertyType as Ty};
    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, Ty::Float, 0);
    }
    let actor = package.class("Actor", None);
    let owner = package.class("Emitter", Some(actor));
    package.array_property(owner, "Emitters", Ty::Object, 0);
    let particles = package.class("ParticleEmitter", None);
    for class in [owner, particles] {
        for name in ["AutoDestroy", "AutoReset"] {
            package.property(class, name, Ty::Bool, 0);
        }
    }
    for name in ["StartLocationOffset", "ExtentMultiplier", "RealExtentMultiplier"] {
        package.property(particles, name, Ty::Struct(vector), 0);
    }
    package.property(particles, "Owner", Ty::Object, 0);
    for name in ["Initialized", "Inactive", "RespawnDeadParticles", "WarmedUp", "AllParticlesDead"] {
        package.property(particles, name, Ty::Bool, 0);
    }
    for name in ["MaxParticles", "ActiveParticles", "ParticleIndex", "MaxActiveParticles", "OtherIndex", "KillPending"] {
        package.property(particles, name, Ty::Int, 0);
    }
    for name in ["ParticlesPerSecond", "InitialParticlesPerSecond"] {
        package.property(particles, name, Ty::Float, 0);
    }
    let strip = package.class(STRIP, Some(particles));
    package.property(strip, "RealActiveParticles", Ty::Int, 0);
    let sprite = package.class("SpriteEmitter", Some(particles));
    for class in [strip, sprite] {
        for name in ["ProjectionNormal", "RealProjectionNormal"] {
            package.property(class, name, Ty::Struct(vector), 0);
        }
    }
    let trail = package.class(SPRITE, Some(sprite));
    for name in ["LineStart", "LineEnd"] {
        package.property(trail, name, Ty::Struct(vector), 0);
    }
    let dir = package.write_to_temp(folder).unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [actor, strip, sprite] = ["Emitter", STRIP, SPRITE].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    (vm, actor, strip, sprite)
}

fn commands(vm: &TestVm) -> Vec<ParticleCommand> {
    vm.host.commands.iter().filter_map(|command| match command {
        HostCommand::Particle(particle) => Some(*particle),
        _ => None,
    }).collect()
}

fn slots(vm: &TestVm, emitter: ObjectId) -> [i32; 3] {
    [classes::ParticleEmitter::ActiveParticles, classes::ParticleEmitter::ParticleIndex, classes::ParticleEmitter::MaxActiveParticles].map(|field| vm.store.read_or(emitter, field, -1))
}

fn tick_owner(vm: &mut TestVm, actor: ObjectId, child: ObjectId) {
    vm.store.set(actor, classes::Emitter::Emitters, Value::Array([Value::Object(Some(child))].into()));
    vm.emitter_tick(actor, 0.0).unwrap();
    assert_eq!(vm.store.read_or(child, classes::ParticleEmitter::Owner, None), Some(actor));
}

#[test]
fn particle_kill_skips_nulls_and_stops_inactive_children_without_erasing_slots() {
    use classes::{Emitter as E, ParticleEmitter as P};
    let (mut vm, actor, strip, sprite) = emitter_vm("particles-kill");
    vm.store.set(actor, E::AutoReset, Value::Bool(true));
    vm.store.set(actor, E::Emitters, Value::Array([Some(strip), None, Some(sprite)].map(Value::Object).into()));
    vm.store.set(sprite, P::Inactive, Value::Bool(true));
    for child in [strip, sprite] {
        for field in [P::AutoDestroy, P::AutoReset, P::RespawnDeadParticles] {
            vm.store.set(child, field, Value::Bool(true));
        }
        for field in [P::ParticlesPerSecond, P::InitialParticlesPerSecond] {
            vm.store.set(child, field, Value::Float(12.0));
        }
        vm.store.set(child, P::ActiveParticles, Value::Int(2));
    }
    for _ in 0..2 {
        assert_eq!(vm.call_native("Kill", Some(actor), &mut []).unwrap(), None);
        assert!(vm.store.read_or(actor, E::AutoDestroy, false));
        assert!(!vm.store.read_or(actor, E::AutoReset, true));
        for child in [strip, sprite] {
            for field in [P::AutoDestroy, P::AutoReset, P::RespawnDeadParticles] {
                assert!(!vm.store.read_or(child, field, true));
            }
            for field in [P::ParticlesPerSecond, P::InitialParticlesPerSecond] {
                assert_eq!(vm.store.read_or(child, field, -1.0), 0.0);
            }
            assert_eq!(vm.store.read_or(child, P::KillPending, 0), 1);
            assert_eq!(slots(&vm, child)[0], 2);
        }
    }
    assert_eq!(commands(&vm), [ParticleCommand::Kill(actor); 2]);
}

#[test]
fn particle_spawn_uses_allocated_slots_and_wraps_across_calls() {
    use classes::ParticleEmitter as P;
    let (mut vm, actor, _, sprite) = emitter_vm("particles-direct");
    let offset = Vector::new(1.0, 2.0, 3.0);
    vm.store.set_vector(sprite, P::StartLocationOffset, offset);
    vm.store.set(sprite, P::MaxParticles, Value::Int(8));
    let spawn = |vm: &mut TestVm, amount| assert_eq!(vm.call_native(SPAWN, Some(sprite), &mut [Value::Int(amount)]).unwrap(), None);
    spawn(&mut vm, 3);
    assert!(commands(&vm).is_empty());
    vm.call_native(RESIZE, Some(sprite), &mut [Value::Int(3)]).unwrap();
    tick_owner(&mut vm, actor, sprite);
    vm.store.set(sprite, P::MaxParticles, Value::Int(8));
    vm.store.set(sprite, P::Inactive, Value::Bool(true));
    vm.store.set(sprite, P::ActiveParticles, Value::Int(2));
    for amount in [-1, 0, 1] {
        spawn(&mut vm, amount);
    }
    assert_eq!(slots(&vm, sprite), [2, 1, 3]);
    spawn(&mut vm, 9);
    assert_eq!(slots(&vm, sprite), [3, 1, 3]);
    assert_eq!(commands(&vm)[1..], [ParticleCommand::Spawn { lifetime: None, emitter: sprite, offset, kind: ParticleSpawn::Direct }; 4]);
}

#[test]
fn particle_spawn_after_a_reset_only_moves_the_cursor_until_the_owner_returns() {
    use classes::ParticleEmitter as P;
    let (mut vm, actor, strip, sprite) = emitter_vm("particles-direct-ownerless");
    let offset = Vector::new(1.0, 2.0, 3.0);
    for child in [strip, sprite] {
        vm.host.commands.clear();
        vm.store.set_vector(child, P::StartLocationOffset, offset);
        tick_owner(&mut vm, actor, child);
        vm.call_native(RESIZE, Some(child), &mut [Value::Int(3)]).unwrap();
        assert_eq!(vm.store.read_or(child, P::Owner, Some(actor)), None);
        for (amount, moved) in [(-1, [0, 0, 3]), (0, [0, 0, 3]), (1, [1, 1, 3]), (9, [3, 1, 3])] {
            vm.call_native(SPAWN, Some(child), &mut [Value::Int(amount)]).unwrap();
            assert_eq!(slots(&vm, child), moved, "{amount}");
        }
        tick_owner(&mut vm, actor, child);
        vm.call_native(SPAWN, Some(child), &mut [Value::Int(1)]).unwrap();
        assert_eq!(slots(&vm, child), [3, 2, 3]);
        let mut expected = vec![ParticleCommand::Reset { emitter: child, slots: 3, properties: () }];
        expected.extend([ParticleCommand::Spawn { lifetime: None, emitter: child, offset, kind: ParticleSpawn::Advance { limit: 3 } }; 4]);
        expected.push(ParticleCommand::Spawn { lifetime: None, emitter: child, offset, kind: ParticleSpawn::Direct });
        assert_eq!(commands(&vm), expected);
    }
}

#[test]
fn first_tick_caches_projection_and_extent_until_the_native_updates_them() {
    use classes::{ParticleEmitter as P, SpriteEmitter as S, StripEmitter as T};
    let (mut vm, actor, strip, sprite) = emitter_vm("particles-first-projection");
    let children = [strip, sprite];
    let raw = (S::ProjectionNormal, T::ProjectionNormal);
    let cached = (S::RealProjectionNormal, T::RealProjectionNormal);
    let normal = Vector::new(0.0, -4.0, 0.0);
    let extent = Vector::new(2.0, 3.0, 4.0);
    vm.store.set(actor, classes::Emitter::Emitters, Value::Array(children.map(|id| Value::Object(Some(id))).into()));
    for child in children {
        vm.store.set_vector(child, raw, normal);
        vm.store.set_vector(child, P::ExtentMultiplier, extent);
    }
    vm.emitter_tick(actor, 0.0).unwrap();
    for child in children {
        assert!(vm.store.read_or(child, P::Initialized, false));
        assert_eq!(vm.store.vector(child, cached), normal.safe_normal());
        assert_eq!(vm.store.vector(child, P::RealExtentMultiplier), extent);
        vm.store.set_vector(child, raw, extent);
        vm.store.set_vector(child, P::ExtentMultiplier, normal);
    }
    vm.emitter_tick(actor, 0.0).unwrap();
    for child in children {
        assert_eq!(vm.store.vector(child, cached), normal.safe_normal());
        assert_eq!(vm.store.vector(child, P::RealExtentMultiplier), extent);
        vm.call_native(PROJECT, Some(child), &mut [Value::Vector(Vector::ZERO)]).unwrap();
    }
    vm.emitter_tick(actor, 0.0).unwrap();
    for child in children {
        assert_eq!(vm.store.vector(child, raw), Vector::ZERO);
        assert_eq!(vm.store.vector(child, cached), Vector::ZERO);
    }
    assert!(commands(&vm).is_empty());
}

#[test]
fn particle_resize_resets_transients_and_keeps_raw_and_normalized_projections() {
    use classes::{ParticleEmitter as P, SpriteEmitter as S, StripEmitter as T};
    let (mut vm, actor, strip, sprite) = emitter_vm("particles-resize");
    let extent = Vector::new(1.0, 2.0, 3.0);
    let raw = Vector::new(0.0, -4.0, 0.0);
    for child in [strip, sprite] {
        let project = |vm: &mut TestVm, v| vm.call_native(PROJECT, Some(child), &mut [Value::Vector(v)]).unwrap();
        let normal = (S::RealProjectionNormal, T::RealProjectionNormal);
        project(&mut vm, raw);
        assert_eq!(vm.store.vector(child, (S::ProjectionNormal, T::ProjectionNormal)), raw);
        assert_eq!(vm.store.vector(child, normal), Vector::new(0.0, -1.0, 0.0));
        vm.store.set_vector(child, normal, Vector::ZERO);
        vm.store.set_vector(child, P::ExtentMultiplier, extent);
        vm.store.set(child, P::Owner, Value::Object(Some(actor)));
        for field in [P::WarmedUp, P::AllParticlesDead] {
            vm.store.set(child, field, Value::Bool(true));
        }
        for field in [P::ParticleIndex, P::ActiveParticles, P::OtherIndex] {
            vm.store.set(child, field, Value::Int(2));
        }
        vm.store.set(child, P::KillPending, Value::Int(1));
        vm.call_native(RESIZE, Some(child), &mut [Value::Int(5)]).unwrap();
        assert_eq!(slots(&vm, child), [0, 0, 5]);
        assert_eq!(vm.store.read_or(child, P::Owner, Some(actor)), None);
        assert!(vm.store.read_or(child, P::Initialized, false));
        assert_eq!(vm.store.read_or(child, P::OtherIndex, -1), 0);
        assert_eq!(vm.store.read_or(child, P::KillPending, 0), 1);
        for field in [P::WarmedUp, P::AllParticlesDead] {
            assert!(!vm.store.read_or(child, field, true));
        }
        assert_eq!(vm.store.vector(child, P::RealExtentMultiplier), extent);
        assert_eq!(vm.store.vector(child, normal), raw.safe_normal());
        project(&mut vm, Vector::ZERO);
        assert_eq!(vm.store.vector(child, normal), Vector::ZERO);
    }
    assert_eq!(commands(&vm), [strip, sprite].map(|emitter| ParticleCommand::Reset { emitter, slots: 5, properties: () }));
}

#[test]
fn particle_force_spawn_waits_for_owner_and_uses_configured_limit() {
    use classes::ParticleEmitter as P;
    let (mut vm, actor, strip, _) = emitter_vm("strip-force-spawn");
    vm.store.set(strip, P::MaxParticles, Value::Int(4));
    vm.store.set(strip, classes::StripEmitter::RealActiveParticles, Value::Int(3));
    vm.call_native("ForceInit", Some(strip), &mut []).unwrap();
    assert_eq!(vm.store.read_or(strip, classes::StripEmitter::RealActiveParticles, -1), 0);
    let force = |vm: &mut TestVm| vm.call_native(FORCE, Some(strip), &mut [Value::Int(19), Value::Float(0.7)]).unwrap();
    force(&mut vm);
    assert_eq!(slots(&vm, strip), [0, 0, 4]);
    assert_eq!(commands(&vm), [ParticleCommand::Reset { emitter: strip, slots: 4, properties: () }]);
    vm.store.set(strip, P::Owner, Value::Object(Some(actor)));
    vm.store.set(strip, P::MaxParticles, Value::Int(2));
    for _ in 0..3 {
        force(&mut vm);
    }
    assert_eq!(slots(&vm, strip), [2, 1, 4]);
    assert_eq!(commands(&vm)[1..], [ParticleCommand::Spawn { lifetime: None, emitter: strip, offset: Vector::ZERO, kind: ParticleSpawn::Forced { limit: 2 } }; 3]);
    vm.call_native(RESIZE, Some(strip), &mut [Value::Int(0)]).unwrap();
    force(&mut vm);
    assert_eq!(slots(&vm, strip), [0, 0, 0]);
    assert_eq!(commands(&vm).len(), 5);
}

#[test]
fn particle_trail_snapshots_each_line_and_wakes_even_at_exact_spacing() {
    use classes::{ParticleEmitter as P, SuperSpriteEmitter as S};
    let (mut vm, actor, _, sprite) = emitter_vm("super-sprite-length");
    let x = |v| Vector::new(v, 0.0, 0.0);
    let trail = |vm: &mut TestVm, end| vm.call_native(TRAIL, Some(sprite), &mut [Value::Vector(x(3.0)), Value::Vector(x(end)), Value::Float(2.0)]).unwrap();
    trail(&mut vm, 23.0);
    assert!(commands(&vm).is_empty());
    vm.call_native(RESIZE, Some(sprite), &mut [Value::Int(3)]).unwrap();
    tick_owner(&mut vm, actor, sprite);
    vm.store.set(sprite, P::MaxParticles, Value::Int(1));
    vm.store.set(sprite, P::AllParticlesDead, Value::Bool(true));
    vm.store.set_vector(sprite, S::LineStart, x(3.0));
    vm.store.set_vector(sprite, S::LineEnd, x(7.0));
    trail(&mut vm, 5.0);
    assert!(!vm.store.read_or(sprite, P::AllParticlesDead, true));
    assert_eq!(vm.store.vector(sprite, S::LineEnd), x(7.0));
    trail(&mut vm, 23.0);
    assert_eq!(slots(&vm, sprite), [3, 2, 3]);
    assert_eq!(vm.store.vector(sprite, S::LineStart), x(13.0));
    assert_eq!(vm.store.vector(sprite, S::LineEnd), x(23.0));
    assert_eq!(vm.store.vector(sprite, P::StartLocationOffset), x(8.0));
    vm.call_native("SetLiveParticleTimes", Some(sprite), &mut [Value::Float(0.25)]).unwrap();
    let mut expected = vec![ParticleCommand::Reset { emitter: sprite, slots: 3, properties: () }, ParticleCommand::KeepAlive(sprite)];
    for step in [0.0, 2.0, 4.0, 6.0, 8.0] {
        expected.push(ParticleCommand::Spawn { lifetime: None, emitter: sprite, offset: x(step), kind: ParticleSpawn::Line([x(3.0 + step), x(7.0)]) });
    }
    expected.push(ParticleCommand::KeepAlive(sprite));
    expected.push(ParticleCommand::CapTime { emitter: sprite, time: 0.25 });
    assert_eq!(commands(&vm), expected);
}

#[test]
fn particle_trail_after_a_reset_moves_the_line_without_spawning_until_the_owner_returns() {
    use classes::{ParticleEmitter as P, SuperSpriteEmitter as S};
    let (mut vm, actor, _, sprite) = emitter_vm("super-sprite-length-ownerless");
    let x = |v| Vector::new(v, 0.0, 0.0);
    let trail = |vm: &mut TestVm, end| vm.call_native(TRAIL, Some(sprite), &mut [Value::Vector(x(3.0)), Value::Vector(x(end)), Value::Float(2.0)]).unwrap();
    let line = |vm: &TestVm| [S::LineStart, S::LineEnd].map(|field| vm.store.vector(sprite, field));
    tick_owner(&mut vm, actor, sprite);
    vm.call_native(RESIZE, Some(sprite), &mut [Value::Int(3)]).unwrap();
    assert_eq!(vm.store.read_or(sprite, P::Owner, Some(actor)), None);
    vm.store.set_vector(sprite, S::LineStart, x(3.0));
    vm.store.set_vector(sprite, S::LineEnd, x(7.0));
    for (end, moved, after) in [(5.0, [0, 0, 3], [3.0, 7.0]), (23.0, [3, 2, 3], [13.0, 23.0])] {
        vm.store.set(sprite, P::AllParticlesDead, Value::Bool(true));
        trail(&mut vm, end);
        assert!(!vm.store.read_or(sprite, P::AllParticlesDead, true), "{end}");
        assert_eq!(slots(&vm, sprite), moved, "{end}");
        assert_eq!(line(&vm), after.map(x), "{end}");
    }
    assert_eq!(vm.store.vector(sprite, P::StartLocationOffset), x(8.0));
    tick_owner(&mut vm, actor, sprite);
    trail(&mut vm, 6.0);
    assert_eq!(slots(&vm, sprite), [3, 0, 3]);
    assert_eq!(line(&vm), [15.0, 6.0].map(x));
    let mut expected = vec![ParticleCommand::Reset { emitter: sprite, slots: 3, properties: () }, ParticleCommand::KeepAlive(sprite)];
    expected.extend([0.0, 2.0, 4.0, 6.0, 8.0].map(|step| ParticleCommand::Spawn { lifetime: None, emitter: sprite, offset: x(step), kind: ParticleSpawn::Advance { limit: 3 } }));
    expected.push(ParticleCommand::KeepAlive(sprite));
    expected.push(ParticleCommand::Spawn { lifetime: None, emitter: sprite, offset: x(0.0), kind: ParticleSpawn::Line([x(13.0), x(23.0)]) });
    expected.push(ParticleCommand::KeepAlive(sprite));
    assert_eq!(commands(&vm), expected);
}

#[test]
fn game_map_cycles_maps_of_a_game_type() {
    let files = ["MPDGT-Asylum.fuk", "mps-Intifada.fuk", "MPDGT-Boneyard.fuk", "Church.fuk", "MPDGT.fuk", "MPS-RedLight.fuk"]
        .map(String::from);
    assert_eq!(game_map(&files, "DGT", "", 0), "MPDGT-Asylum.fuk");
    assert_eq!(game_map(&files, "DGT", "MPDGT-Asylum.fuk", 1), "MPDGT-Boneyard.fuk");
    assert_eq!(game_map(&files, "DGT", "MPDGT-Boneyard.fuk", 1), "MPDGT-Asylum.fuk");
    assert_eq!(game_map(&files, "DGT", "MPDGT-Asylum.fuk", -1), "MPDGT-Boneyard.fuk");
    assert_eq!(game_map(&files, "s", "mps-Intifada.fuk", 1), "MPS-RedLight.fuk");
    assert_eq!(game_map(&files, "XX", "", 0), "");
}

#[test]
fn game_map_filters_before_the_dash_and_cycles_distinct_names_in_path_order() {
    let root = crate::test_dir::TestDir::new("game-map-cycle");
    let first = "MPD-Alpha.fuk";
    let last = "MPD-Zulu.fuk";
    for (dir, file) in [("A", first), ("A", "MPX-D.fuk"), ("A", "solo-D.fuk"), ("B", "mpd-alpha.fuk"), ("B", last)] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
        std::fs::write(root.join(dir).join(file), b"").unwrap();
    }
    let loader = p2_package::Loader::new(&root, &["A/*.fuk".into(), "B/*.fuk".into()]).unwrap();
    let mut vm = Vm::new(&loader);
    let mut cycle = |code: &str, previous: &str, dir, expected: &str| {
        let mut args = [Value::Str(code.into()), Value::Str(previous.into()), Value::Int(dir)];
        let result = vm.call_native("GetGameMap", None, &mut args).unwrap();
        assert_eq!(result, Some(Value::Str(expected.into())), "{code} {previous} {dir}");
    };
    cycle("d", "", 0, first);
    cycle("d", first, 1, last);
    cycle("d", last, 1, first);
    cycle("d", first, -1, last);
    cycle("d", "MPD-ZULU.fuk", 0, first);
    cycle("d", last, i32::MAX, last);
    cycle("d-", first, 1, last);
    cycle("unknown", "", 1, "");
}

#[test]
fn game_map_files_walk_the_map_paths_in_ini_order() {
    let root = crate::test_dir::TestDir::new("game-map-paths");
    for (folder, name) in [("A", "zeta.fuk"), ("A", "Alpha.fuk"), ("A", "notes.txt"), ("B", "beta.FUK")] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        std::fs::write(root.join(folder).join(name), b"").unwrap();
    }
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let path = |folder: &str, pattern: &str| format!("Paths={}/{pattern}", root.join(folder).display());
    let system = format!("[Core.System]\n{}\n{}\n{}\n", path("B", "*.fuk"), path("A", "*.u"), path("A", "*.fuk"));
    vm.add_config("System", p2_package::Ini::parse(&system));
    assert_eq!(vm.map_files(""), ["beta.FUK", "Alpha.fuk", "zeta.fuk"]);
}
