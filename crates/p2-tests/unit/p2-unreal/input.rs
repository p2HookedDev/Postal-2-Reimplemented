use super::*;

#[test]
fn the_view_chain_is_the_owners_and_the_bone_bases_with_theirs() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Actor", None);
    for name in ["Owner", "Base"] {
        package.property(class, name, PropertyType::Object, 0);
    }
    package.property(class, "AttachmentBone", PropertyType::Name, 0);
    let dir = package.write_to_temp("view-chain").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [hat, wearer, head, body, player] = [(); 5].map(|()| vm.new_object(class, None));
    let bone = vm.intern("Bip01 Head");
    for (actor, name, other) in [(hat, classes::Actor::Owner, wearer), (hat, classes::Actor::Base, head), (head, classes::Actor::Base, body), (body, classes::Actor::Owner, player)] {
        vm.store.set(actor, name, Value::Object(Some(other)));
    }
    vm.store.set(hat, classes::Actor::AttachmentBone, Value::Name(bone));
    assert_eq!(vm.view_chain(hat).collect::<Vec<_>>(), [wearer, head]);
    vm.store.set(head, classes::Actor::AttachmentBone, Value::Name(bone));
    assert_eq!(vm.view_chain(hat).collect::<Vec<_>>(), [wearer, head, body, player]);
    assert_eq!(vm.view_chain(player).count(), 0);
}

#[test]
fn a_child_scene_has_no_viewer_so_it_draws_the_players_pawn_and_not_its_owner_only_things() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Actor", None);
    package.property(class, "Owner", PropertyType::Object, 0);
    for name in ["bHidden", "bOwnerNoSee", "bOnlyOwnerSee"] {
        package.property(class, name, PropertyType::Bool, 0);
    }
    let dir = package.write_to_temp("child-scene-owner").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [controller, pawn, weapon, hidden] = [(); 4].map(|()| vm.new_object(class, None));
    for (actor, owner) in [(pawn, controller), (weapon, pawn)] {
        vm.store.set(actor, classes::Actor::Owner, Value::Object(Some(owner)));
    }
    vm.store.set(pawn, classes::Actor::bOwnerNoSee, Value::Bool(true));
    vm.store.set(weapon, classes::Actor::bOnlyOwnerSee, Value::Bool(true));
    vm.store.set(hidden, classes::Actor::bHidden, Value::Bool(true));
    let view = PlayerView { actor: Some(controller), location: Vector::default(), rotation: Rotator::default(), behind: false, interpolating: false, cutscene: false, bob_time: 0.0 };
    let filtered = |scene| [pawn, weapon, hidden].map(|actor| vm.filtered_from_view(actor, Some(&view), scene, &[]));
    assert_eq!(filtered(ViewScene::Main), [true, false, true]);
    assert_eq!(filtered(ViewScene::Child), [false, true, true]);
}

#[test]
fn a_corona_actor_passes_the_filter_before_its_hidden_and_owner_flags_are_read() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Actor", None);
    for name in ["bCorona", "bHidden", "bOnlyOwnerSee"] {
        package.property(class, name, PropertyType::Bool, 0);
    }
    let dir = package.write_to_temp("corona-filter").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [lamp, sign] = [(); 2].map(|()| vm.new_object(class, None));
    for actor in [lamp, sign] {
        vm.store.set(actor, classes::Actor::bHidden, Value::Bool(true));
        vm.store.set(actor, classes::Actor::bOnlyOwnerSee, Value::Bool(true));
    }
    vm.store.set(lamp, classes::Actor::bCorona, Value::Bool(true));
    for scene in [ViewScene::Main, ViewScene::Child] {
        assert_eq!([lamp, sign].map(|actor| vm.filtered_from_view(actor, None, scene, &[])), [false, true]);
    }
}

#[test]
fn without_a_primitive_the_render_box_is_the_collision_cylinders() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let class = package.class("Actor", None);
    package.property(class, "Location", PropertyType::Struct(vector), 0);
    for name in ["CollisionRadius", "CollisionHeight"] {
        package.property(class, name, PropertyType::Float, 0);
    }
    let dir = package.write_to_temp("render-box-cylinder").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let spawner = vm.new_object(class, None);
    vm.store.set(spawner, classes::Actor::Location, Value::Vector([10.0, 20.0, 30.0].into()));
    vm.store.set(spawner, classes::Actor::CollisionRadius, Value::Float(150.0));
    vm.store.set(spawner, classes::Actor::CollisionHeight, Value::Float(22.0));
    assert_eq!(vm.render_box(spawner), [Vector::new(-140.0, -130.0, 8.0), Vector::new(160.0, 170.0, 52.0)]);
}

#[test]
fn the_cull_distance_cuts_farther_things_and_a_negative_one_nearer_things() {
    assert!(!cut_by_distance(0.0, 1.0e9));
    assert!(cut_by_distance(4000.0, 4000.5) && !cut_by_distance(4000.0, 4000.0));
    assert!(cut_by_distance(-500.0, 499.0) && !cut_by_distance(-500.0, 500.0));
}

#[test]
fn parses_commands_and_options() {
    assert_eq!(parse_command("OnRelease HideScoreboard", "onrelease"), Some("HideScoreboard"));
    assert_eq!(parse_command("OnReleased X", "OnRelease"), None);
    assert_eq!(split_word("  Axis aBaseY  Speed=+1200.0"), ("Axis", " aBaseY  Speed=+1200.0"));
    assert_eq!(parse_option(" aBaseY  Speed=+1200.0", "SPEED="), Some(1200.0));
    assert_eq!(parse_option(" aStrafe SPEEDBASE=4.00 DEADZONE=0.10", "SPEED="), None);
    assert_eq!(parse_option(" aStrafe SPEEDBASE=4.00 DEADZONE=0.10", "SPEEDBASE="), Some(4.0));
    assert_eq!(parse_option(" aBaseY  speed=+1200.0", "SPEED="), Some(1200.0));
    assert_eq!(InputCommand::parse("Axis aBaseY  Speed=+1200.0 Invert=-1"), InputCommand::Axis { name: "aBaseY".into(), speed: 1200.0, invert: -1.0, joystick: false });
    assert_eq!(InputCommand::parse("button bFire"), InputCommand::Byte { kind: ByteKind::Button, name: "bFire".into() });
    assert_eq!(InputCommand::parse("MoveForward"), InputCommand::Word("MoveForward".into()));
}

#[test]
fn binds_keys_and_aliases() {
    let ini = Ini::parse(
        "[Engine.Input]\nAliases[2]=(Command=\"Axis aBaseY  Speed=+1200.0\",alias=\"MoveForward\")\n\
             Aliases[32]=(Command=\"\",Alias=\"None\")\nW=MoveForward\nX=\n",
    );
    let mut input = Input::default();
    let native = [INPUT_SECTION.to_owned()];
    input.bind(&[&ini], &native);
    assert_eq!(input.keys.get("w").map(|commands| &*commands.text), Some("MoveForward"));
    assert!(!input.keys.contains_key("x"));
    let rebound = Ini::parse("[Engine.Input]
W=
X=Jump
");
    input.bind(&[&ini, &rebound], &native);
    assert!(!input.keys.contains_key("w"));
    assert_eq!(input.keys.get("x").map(|commands| &*commands.text), Some("Jump"));
    assert_eq!(input.aliases, [(2, ("MoveForward".to_owned(), Arc::new(BoundCommands::parse("Axis aBaseY  Speed=+1200.0"))))].into());
    let sub = Ini::parse("[Engine.Input]\nAliases[1]=(Command=\"Fire\",Alias=\"Shoot\")\nAliases[2]=(Command=\"Jump\",Alias=\"Hop\")\nW=Fire\n\
                              [Mine.MyInput]\nAliases[2]=(Command=\"Duck\",Alias=\"Hop\")\nAliases[1]=(Command=\"\",Alias=\"None\")\nX=Duck\n");
    input.bind(&[&sub], &[INPUT_SECTION.to_owned(), "Mine.MyInput".to_owned()]);
    assert_eq!(["w", "x"].map(|key| input.keys.get(key).map(|commands| commands.text.to_string())), [Some("Fire".to_owned()), Some("Duck".to_owned())]);
    assert_eq!(input.aliases, [(2, ("Hop".to_owned(), Arc::new(BoundCommands::parse("Duck"))))].into());
    input.bind_key("Aliases[2]", "(Command=\"\",Alias=\"None\")");
    input.bind_key("W", "");
    assert!(input.aliases.is_empty() && !input.keys.contains_key("w"));
}

#[test]
fn a_paused_level_still_hands_the_players_input_to_its_input_object_and_clears_it() {
    use p2_test_package::token::Token;
    use p2_test_package::{PackageBuilder, PropertyType, Script};
    let mut package = PackageBuilder::new("Fixture");
    let controller = package.class("PlayerController", None);
    package.property(controller, "PlayerInput", PropertyType::Object, 0);
    package.property(controller, "aForward", PropertyType::Float, CPF_INPUT);
    let input = package.class("PlayerInput", None);
    let seen = package.property(input, "Seen", PropertyType::Float, 0);
    let event = package.function(input, "PlayerInput", 0);
    let delta = package.property(event, "DeltaTime", PropertyType::Float, p2_script::flags::CPF_PARM);
    package.script(event, Script::new().token(Token::Let).token(Token::InstanceVariable).object(seen).token(Token::LocalVariable).object(delta).token(Token::Return).token(Token::Nothing));
    let dir = package.write_to_temp("paused-input").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let (controller, input) = (vm.find_class("Fixture", "PlayerController").unwrap(), vm.find_class("Fixture", "PlayerInput").unwrap());
    let (player, input) = (vm.new_object(controller, None), vm.new_object(input, None));
    vm.store.set(player, classes::PlayerController::PlayerInput, Value::Object(Some(input)));
    vm.store.set(player, classes::PlayerController::aForward, Value::Float(3.0));
    vm.set_player(player).unwrap();
    vm.paused_input(0.25).unwrap();
    assert_eq!(vm.store.get(input, "Seen"), Some(Value::Float(0.25)));
    assert_eq!(vm.store.read_or(player, classes::PlayerController::aForward, -1.0_f32), 0.0);
}

#[test]
fn an_input_slot_is_the_first_input_property_of_that_name_and_type_in_layout_order() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let controller = package.class("PlayerController", None);
    package.property(controller, "aTurn", PropertyType::Float, 0);
    package.property(controller, "bFire", PropertyType::Float, CPF_INPUT);
    package.property(controller, "bfire", PropertyType::Byte, CPF_INPUT);
    package.property(controller, "ATURN", PropertyType::Float, CPF_INPUT);
    package.property(controller, "aturn", PropertyType::Float, CPF_INPUT);
    let dir = package.write_to_temp("input-slots").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "PlayerController").unwrap();
    let player = vm.new_object(class, None);
    let properties = &vm.store.class(class).layout.properties;
    let scan = |name: &str, ty: &Type| properties.iter().position(|f| f.flags & CPF_INPUT != 0 && f.name.eq_ignore_ascii_case(name) && std::mem::discriminant(&f.ty) == std::mem::discriminant(ty));
    assert!(scan("aturn", &Type::Float).is_some() && scan("BFIRE", &Type::Byte).is_some());
    for (name, ty) in [("aturn", Type::Float), ("BFIRE", Type::Byte), ("bFire", Type::Float), ("aTurn", Type::Byte), ("aLookUp", Type::Float)] {
        assert_eq!(vm.input_slot(player, name, &ty), scan(name, &ty));
    }
}

#[test]
fn exclusive_menu_button_takes_the_table_order() {
    assert_eq!(exclusive_menu_button("InventoryNext | MenuRightButton"), Some("MenuRightButton"));
    assert_eq!(exclusive_menu_button("MenuUpButton | MenuLeftButton"), Some("MenuLeftButton"));
    assert_eq!(exclusive_menu_button("Fire"), None);
}
