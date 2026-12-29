use super::*;

#[test]
fn a_custom_weapons_flash_needs_a_changed_count_and_the_players_instant_hit_ammo() {
    use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};
    let mut package = PackageBuilder::new("Fixture");
    let controller = package.class("PlayerController", None);
    package.property(controller, "Pawn", PropertyType::Object, 0);
    let pawn = package.class("Pawn", None);
    package.property(pawn, "Weapon", PropertyType::Object, 0);
    let ammo = package.class("Ammunition", None);
    package.property(ammo, "bInstantHit", PropertyType::Bool, 0);
    let weapon = package.class("Weapon", None);
    package.property(weapon, "AmmoType", PropertyType::Object, 0);
    package.property(weapon, "bMeleeWeapon", PropertyType::Bool, 0);
    let count = package.property(weapon, "FlashCount", PropertyType::Byte, 0);
    let flash = package.function(weapon, "IncrementFlashCount", 0);
    let body = Script::new().token(Token::Let).token(Token::InstanceVariable).object(count).token(Token::ByteConst).byte(1);
    package.script(flash, body.token(Token::Return).token(Token::Nothing));
    package.class("CustomCarbine", Some(weapon));
    let dir = package.write_to_temp("weapon-flash").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [controller, pawn, ammo, weapon, other] = ["PlayerController", "Pawn", "Ammunition", "CustomCarbine", "CustomCarbine"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    vm.set_player(controller).unwrap();
    vm.store.set(controller, classes::Controller::Pawn, Value::Object(Some(pawn)));
    vm.store.set(pawn, classes::Pawn::Weapon, Value::Object(Some(weapon)));
    for gun in [weapon, other] {
        vm.store.set(gun, classes::Weapon::AmmoType, Value::Object(Some(ammo)));
    }
    vm.event(weapon, "IncrementFlashCount", []).unwrap();
    assert_eq!(vm.actor_fx.player_flash, None);
    vm.store.set(ammo, classes::Ammunition::bInstantHit, Value::Bool(true));
    vm.event(other, "IncrementFlashCount", []).unwrap();
    assert_eq!(vm.actor_fx.player_flash, None);
    vm.store.set(weapon, classes::Weapon::FlashCount, Value::Byte(0));
    vm.event(weapon, "IncrementFlashCount", []).unwrap();
    assert_eq!(vm.actor_fx.player_flash.take(), Some(weapon));
    vm.event(weapon, "IncrementFlashCount", []).unwrap();
    assert_eq!(vm.actor_fx.player_flash, None);
    vm.store.set(weapon, classes::Weapon::FlashCount, Value::Byte(0));
    vm.store.set(weapon, classes::Weapon::bMeleeWeapon, Value::Bool(true));
    vm.event(weapon, "IncrementFlashCount", []).unwrap();
    assert_eq!(vm.actor_fx.player_flash, None);
}

#[test]
fn a_cache_entry_moves_into_our_copies_and_never_changes_the_install() {
    let root = crate::test_dir::TestDir::new("cache-move");
    let (system, cache, copies) = (root.join("System"), root.join("Cache"), root.join("Copies"));
    for dir in [&system, &cache, &copies] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let list = "[Cache]\nABC=Town.fuk\n";
    std::fs::write(cache.join(CACHE_INI), list).unwrap();
    std::fs::write(cache.join("ABC.uxx"), b"map").unwrap();
    let loader = p2_package::Loader::new(&system, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.set_config_files(crate::ConfigFiles { copies_dir: Some(copies.clone()), ..crate::ConfigFiles::default() });
    vm.add_config("System", Ini::parse("[Core.System]\nCachePath=../Cache\nPaths=../Maps/*.fuk\n"));
    assert_eq!(vm.move_cache_entry("ABC", ""), Some(()));
    assert_eq!(std::fs::read(copies.join("Maps/Town.fuk")).unwrap(), b"map");
    assert_eq!((std::fs::read_to_string(cache.join(CACHE_INI)).unwrap(), std::fs::read(cache.join("ABC.uxx")).unwrap()), (list.to_owned(), b"map".to_vec()));
    assert!(!root.join("Maps").exists());
    assert_eq!(vm.cache_ini("../Cache").and_then(|ini| ini.get(CACHE_SECTION, "ABC").map(str::to_owned)).as_deref(), Some(""));
    assert_eq!(vm.move_cache_entry("ABC", ""), None);
}

#[test]
fn a_particle_spawn_is_clamped_to_the_emitter_size() {
    assert_eq!(spawn_count(5, 3), 3);
    assert_eq!(spawn_count(2, 3), 2);
    assert_eq!(spawn_count(-4, 3), 0);
    assert_eq!(spawn_count(4, -1), 0);
    assert_eq!(spawn_count(5000, 4096), 4096);
}

#[test]
fn a_lod_entry_is_deleted_by_distance_or_by_mesh() {
    let (a, b) = (Some(ObjectId::from_index(1)), Some(ObjectId::from_index(2)));
    assert!(!lod_deleted(0.0, None, (0.0, a)));
    assert!(lod_deleted(500.0, None, (500.0, a)));
    assert!(!lod_deleted(500.0, None, (800.0, a)));
    assert!(lod_deleted(800.0, b, (500.0, b)));
    assert!(lod_deleted(500.0, b, (500.0, a)));
    assert!(!lod_deleted(0.0, b, (0.0, a)));
}

fn one_class_vm(folder: &str, class: &str, build: impl FnOnce(&mut p2_test_package::PackageBuilder, i32)) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId) {
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    let declared = package.class(class, None);
    build(&mut package, declared);
    let dir = package.write_to_temp(folder).unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", class).unwrap();
    let object = vm.new_object(class, None);
    vm.store.next_stamp();
    (vm, object)
}

#[test]
fn lod_natives_edit_the_actors_own_list_and_mark_it_drawn() {
    use p2_test_package::PropertyType;
    let (mut vm, actor) = one_class_vm("lod-natives-list", "Actor", |package, actor| {
        let lod = package.struct_type("LodSM");
        package.property(lod, "Distance", PropertyType::Float, 0);
        package.property(lod, "StaticMesh", PropertyType::Object, 0);
        package.array_property(actor, "StaticMeshLOD", PropertyType::Struct(lod), 0);
    });
    let (far, near) = (Some(vm.stub("Meshes.Far", "StaticMesh")), Some(vm.stub("Meshes.Near", "StaticMesh")));
    let lod = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, native: group::Lod, distance: f32, mesh: Option<ObjectId>| {
        vm.lod_native(native, actor, &[Value::Float(distance), Value::Object(mesh)])
    };
    lod(&mut vm, group::Lod::SetLodStaticMesh, 500.0, far);
    lod(&mut vm, group::Lod::SetLodStaticMesh, 800.0, far);
    lod(&mut vm, group::Lod::SetLodStaticMesh, 500.0, near);
    assert_eq!(vm.static_mesh_lods(actor), [(500.0, near), (800.0, far)]);
    assert_eq!(vm.store.object(actor).drawn(), vm.store.stamp());
    vm.store.next_stamp();
    assert_eq!(lod(&mut vm, group::Lod::DeleteLodStaticMesh, 300.0, None), Some(Value::Int(0)));
    assert!(vm.store.object(actor).drawn() < vm.store.stamp());
    assert_eq!(lod(&mut vm, group::Lod::DeleteLodStaticMesh, 0.0, far), Some(Value::Int(1)));
    lod(&mut vm, group::Lod::ClearLodStaticMesh, 0.0, None);
    assert!(vm.static_mesh_lods(actor).is_empty());
}

#[test]
fn a_fluid_hit_is_where_the_script_says_the_ground_was() {
    let at = |x: f32| Value::Vector(Vector::new(x, 2.0, 3.0));
    let args = [at(10.0), at(20.0), at(30.0), at(40.0), Value::Vector(Vector::new(0.0, 0.0, 1.0)), Value::Float(0.25)];
    let hit = fluid_hit(ObjectId(9), FluidType::Urine, 0.5, &args);
    let expected = FluidHit { feeder: ObjectId(9), kind: FluidType::Urine, at: Vector::new(40.0, 2.0, 3.0), normal: Vector::new(0.0, 0.0, 1.0), seconds: 0.25, quantity: 0.5 };
    assert_eq!(hit, expected);
}

#[test]
fn attach_takes_accepting_static_meshes_with_the_tag() {
    let (tag, other) = (NameId(7), NameId(8));
    assert!(attach_takes(NameId::NONE, true, other, true));
    assert!(attach_takes(tag, true, tag, true));
    assert!(!attach_takes(tag, true, other, true));
    assert!(!attach_takes(NameId::NONE, false, other, true));
    assert!(!attach_takes(NameId::NONE, true, other, false));
}

#[test]
fn a_splat_on_a_door_face_is_on_the_door() {
    let (center, extent) = (Vector::new(100.0, 0.0, 50.0), Vector::new(4.0, 32.0, 50.0));
    assert!(on_receiver(Vector::new(104.0, 10.0, 60.0), center, extent));
    assert!(on_receiver(Vector::new(110.0, 10.0, 60.0), center, extent));
    assert!(!on_receiver(Vector::new(120.0, 10.0, 60.0), center, extent));
    assert!(!on_receiver(Vector::new(100.0, 50.0, 60.0), center, extent));
}

#[test]
fn an_abandoned_projection_ends_at_once_for_a_negative_lifetime_and_never_for_zero() {
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let (projector, actor) = (ObjectId::from_index(1), ObjectId::from_index(2));
    for (lifetime, kept) in [(-1.0, false), (0.0, true), (5.0, true)] {
        vm.actor_fx.projected.push((projector, actor));
        vm.abandon_projected_actors(projector, lifetime);
        vm.prune_abandoned_projections();
        assert_eq!(vm.actor_fx.abandoned.iter().any(|&(held, _)| held == actor), kept, "{lifetime}");
        vm.actor_fx.abandoned.clear();
    }
}

#[test]
fn centre_is_the_near_plane_straight_ahead() {
    let d = screen_to_near_plane([320.0, 240.0], [640.0, 480.0], 90.0, [0; 3].into());
    assert!((d[0] - NEAR_CLIPPING_PLANE).abs() < 1e-5 && d[1].abs() < 1e-5 && d[2].abs() < 1e-5);
}

#[test]
fn right_edge_at_ninety_degrees_is_forty_five_degrees_right_on_the_near_plane() {
    let d = screen_to_near_plane([640.0, 240.0], [640.0, 480.0], 90.0, [0; 3].into());
    assert!((d[0] - NEAR_CLIPPING_PLANE).abs() < 1e-5 && (d[0] - d[1]).abs() < 1e-5 && d[2].abs() < 1e-5);
}

fn karma_params_vm(folder: &str) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId, ObjectId, ObjectId) {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let actor = package.class("Actor", None);
    package.property(actor, "KParams", PropertyType::Object, 0);
    package.property(actor, "DrawScale", PropertyType::Float, 0);
    let collision = package.class("KarmaParamsCollision", None);
    let params = package.class("KarmaParams", Some(collision));
    for name in ["KMass", "KLinearDamping", "KAngularDamping"] {
        package.property(params, name, PropertyType::Float, 0);
    }
    let full = package.class("KarmaParamsRBFull", Some(params));
    package.property(full, "KCOMOffset", PropertyType::Struct(vector), 0);
    let dir = package.write_to_temp(folder).unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [actor, params, full] = ["Actor", "KarmaParams", "KarmaParamsRBFull"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    vm.store.set(actor, classes::Actor::DrawScale, Value::Float(2.0));
    (vm, actor, params, full)
}

#[test]
fn k_set_com_offset_moves_an_rbfull_centre_of_mass_and_skips_plain_params() {
    let (mut vm, actor, plain, full) = karma_params_vm("karma-rbfull-com");
    let offset = Vector::new(1.0, -2.0, 0.5);
    vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(full)));
    vm.karma_state_native(group::KarmaState::KSetCOMOffset, actor, &mut [Value::Vector(offset)]);
    let mut out = [Value::Vector(Vector::ZERO)];
    vm.karma_state_native(group::KarmaState::KGetCOMOffset, actor, &mut out);
    assert!(matches!(out[0], Value::Vector(v) if v == offset));
    assert_eq!(vm.karma_inertia(actor).1, offset * 2.0 * p2_physics::UNITS_PER_METER);

    vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(plain)));
    vm.karma_state_native(group::KarmaState::KSetCOMOffset, actor, &mut [Value::Vector(Vector::new(9.0, 9.0, 9.0))]);
    let mut untouched = [Value::Vector(Vector::ZERO)];
    vm.karma_state_native(group::KarmaState::KGetCOMOffset, actor, &mut untouched);
    assert!(matches!(untouched[0], Value::Vector(v) if v == Vector::ZERO));
    assert_eq!(vm.store.vector(full, classes::KarmaParamsRBFull::KCOMOffset), offset);
}

#[test]
fn k_mass_and_damping_use_karma_params_only() {
    let (mut vm, actor, params, _) = karma_params_vm("karma-params-mass");
    let mass = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>| vm.karma_native(group::Karma::KGetMass, actor, &mut [], crate::interp::NativeOutputs::default()).unwrap();
    vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(params)));
    vm.karma_native(group::Karma::KSetMass, actor, &mut [Value::Float(-1.0)], crate::interp::NativeOutputs::default()).unwrap();
    assert_eq!(mass(&mut vm), Some(Value::Float(-1.0)));
    vm.karma_native(group::Karma::KSetDampingProps, actor, &mut [Value::Float(0.1), Value::Float(0.2)], crate::interp::NativeOutputs::default()).unwrap();
    let mut out = [Value::Float(0.0), Value::Float(0.0)];
    vm.karma_native(group::Karma::KGetDampingProps, actor, &mut out, crate::interp::NativeOutputs::default()).unwrap();
    assert!(matches!(out, [Value::Float(a), Value::Float(b)] if a == 0.1 && b == 0.2));

    let class = vm.find_class("Fixture", "KarmaParamsCollision").unwrap();
    let collision = vm.new_object(class, None);
    vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(collision)));
    vm.karma_native(group::Karma::KSetMass, actor, &mut [Value::Float(9.0)], crate::interp::NativeOutputs::default()).unwrap();
    assert_eq!(mass(&mut vm), None);
    let mut kept = [Value::Float(7.0), Value::Float(7.0)];
    vm.karma_native(group::Karma::KGetDampingProps, actor, &mut kept, crate::interp::NativeOutputs::default()).unwrap();
    assert!(matches!(kept, [Value::Float(a), Value::Float(b)] if a == 7.0 && b == 7.0));
    assert_eq!(vm.store.read_or(params, classes::KarmaParams::KMass, 0.0), -1.0);
}

#[test]
fn top_of_screen_looks_up() {
    let d = screen_to_near_plane([320.0, 0.0], [640.0, 480.0], 90.0, [0; 3].into());
    assert!(d[2] > 0.0);
}
