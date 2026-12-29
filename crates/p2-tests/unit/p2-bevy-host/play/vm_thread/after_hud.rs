use super::*;
use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};
use p2_unreal::Value;

#[test]
fn canvas_children_keep_their_glow_and_leave_direct_draw_ordinals_alone() {
    use p2_unreal::{CanvasActorSample, CanvasEffect, CanvasModel, CanvasParent};
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [base, part, tip] = ["Fixture.Base", "Fixture.Part", "Fixture.Tip"].map(|path| vm.stub(path, "Actor"));
    let mesh = vm.stub("Fixture.Mesh", p2_assets::SKELETAL_MESH_CLASS);
    let bone = vm.intern("Socket");
    let mut sim = Simulation::new(vm, None, PathBuf::new());
    let sample = |actor, parent: Option<usize>, glow| CanvasActorSample {
        parent: parent.map(|index| CanvasParent {
            index, bone, relative_location: Vector::ZERO, relative_rotation: Default::default(),
        }),
        actor, glow, location: [f32::from(glow), 0.0, 0.0].into(), rotation: Default::default(),
        scale: [1.0; 3].into(), pre_pivot: Vector::ZERO, pose: None, ragdoll: None, effect: None,
        model: Some(CanvasModel { mesh, static_mesh: false, skins: vec![], unlit: false }),
    };
    let flash = |parent, shown, glow| CanvasActorSample {
        effect: Some(CanvasEffect::Particle { shown }), model: None, ..sample(tip, parent, glow)
    };
    let draws = sim.canvas_draws(vec![
        sample(base, None, 10), sample(part, Some(0), 11), flash(Some(1), Some(false), 12),
        sample(part, None, 13), sample(base, None, 20), sample(part, Some(4), 21),
        flash(None, Some(true), 25), flash(Some(5), None, 26),
    ]);
    assert_eq!(draws.len(), 8);
    for (call, shown) in [Some(true), Some(false), None].into_iter().enumerate() {
        let draw = &draws[&(tip, call)];
        assert_eq!(draw.effect, Some(crate::play::CanvasEffect::Particle { shown }));
        assert!(draw.model.is_none());
    }
    assert_eq!(draws[&(part, 0)].place.location.x, 13.0);
    for (call, x, glow) in [(0, 10.0, 11), (1, 20.0, 21)] {
        let child = &draws[&(base, call)].children[0];
        assert_eq!(child.key, (part, call + 1));
        assert_eq!(draws[&child.key].root, Some((base, call)));
        assert_eq!(&*child.attachment.bone, "socket");
        let light = draws[&child.key].place;
        assert_eq!((light.location.x, light.glow), (x, glow));
    }
    let nested = draws[&(part, 1)].children[0].key;
    assert_eq!(nested, (tip, 1));
    assert_eq!(draws[&nested].root, Some((base, 0)));
    assert_eq!(draws[&nested].place.glow, 12);
}

#[test]
fn each_sprite_draw_names_the_texture_and_style_it_was_sampled_with() {
    use p2_unreal::{CanvasActorSample, ERenderStyle};
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let icon = vm.stub("Fixture.Icon", "Actor");
    let looks = [("Icons.First", ERenderStyle::Masked), ("Icons.Second", ERenderStyle::Translucent)].map(|(path, style)| (path, vm.stub(path, "Texture"), Some(style)));
    let mut sim = Simulation::new(vm, None, PathBuf::new());
    let samples = || looks.map(|(_, texture, style)| CanvasActorSample {
        parent: None, actor: icon, glow: 0, location: Vector::ZERO, rotation: Default::default(), scale: [1.0; 3].into(),
        pre_pivot: Vector::ZERO, pose: None, ragdoll: None, model: None, effect: Some(p2_unreal::CanvasEffect::Sprite { texture, style }),
    });
    let draws = sim.canvas_draws(samples().into());
    let again = sim.canvas_draws(samples().into());
    for (call, (path, _, style)) in looks.into_iter().enumerate() {
        assert_eq!(draws[&(icon, call)].effect, Some(CanvasEffect::Sprite { texture: path.into(), style }));
        let [Some(CanvasEffect::Sprite { texture, .. }), Some(CanvasEffect::Sprite { texture: kept, .. })] = [&draws, &again].map(|draws| draws[&(icon, call)].effect.as_ref()) else { panic!("two sprites") };
        assert!(Arc::ptr_eq(texture, kept), "the path was copied again");
    }
}

#[test]
fn repeated_draws_capture_each_mesh_before_the_script_restores_it() {
    use p2_script::flags::CPF_PARM;
    use p2_unreal::classes::{Actor, PlayerController};

    let mut p = PackageBuilder::new("Engine");
    let canvas = p.class("Canvas", None);
    let draw = p.native_function(canvas, "DrawActor", 0);
    p.property(draw, "A", PropertyType::Object, CPF_PARM);
    let actor = p.class("Actor", None);
    p.property(actor, "DrawType", PropertyType::Byte, 0);
    let mesh = p.property(actor, "Mesh", PropertyType::Object, 0);
    let player = p.class("PlayerController", Some(actor));
    p.property(player, "myHUD", PropertyType::Object, 0);
    p.property(player, "ShowFlags", PropertyType::Int, 0);
    let hud = p.class("HUD", Some(actor));
    let other = p.property(hud, "OtherMesh", PropertyType::Object, 0);
    let saved = p.property(hud, "SavedMesh", PropertyType::Object, 0);
    let post = p.function(hud, "PostRender", 0);
    let param = p.property(post, "C", PropertyType::Object, CPF_PARM);
    let set = |s: Script, from| s.token(Token::Let).token(Token::InstanceVariable).object(mesh).token(Token::InstanceVariable).object(from);
    let emit = |s: Script| s.token(Token::Context).token(Token::LocalVariable).object(param).word(7).byte(0)
        .token(Token::FinalFunction).object(draw).token(Token::SelfObject).token(Token::EndFunctionParms);
    p.script(post, set(emit(set(emit(Script::new()), other)), saved).return_void());
    let dir = p.write_to_temp("hud-two-meshes").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [player, actor] = ["PlayerController", "HUD"].map(|name| {
        let class = vm.find_class("Engine", name).unwrap();
        vm.new_object(class, None)
    });
    let [first, second] = ["Hands.Left", "Hands.Right"].map(|path| vm.stub(path, p2_assets::SKELETAL_MESH_CLASS));
    assert!(vm.store.set(player, PlayerController::myHUD, Value::Object(Some(actor))));
    assert!(vm.store.set(player, PlayerController::ShowFlags, Value::Int(p2_unreal::SHOW_ACTORS as i32)));
    assert!(vm.store.set(actor, Actor::DrawType, Value::Byte(p2_assets::EDrawType::Mesh as u8)));
    assert!(vm.store.set(actor, Actor::Mesh, Value::Object(Some(first))));
    assert!(vm.store.set(actor, "SavedMesh", Value::Object(Some(first))));
    assert!(vm.store.set(actor, "OtherMesh", Value::Object(Some(second))));
    let mut sim = Simulation::new(vm, Some((player, None)), PathBuf::new());
    let mut frame = VmFrame::default();
    sim.draw_hud(&mut frame, HudCanvas { size: [800.0, 600.0], window_pixels: [800, 600], ..Default::default() });
    sim.read_hud_actors(&mut frame);
    assert_eq!(frame.hud.items.len(), 2);
    assert_eq!(sim.vm.store.read_or(actor, Actor::Mesh, None), Some(first));
    let draws = &frame.hud.draws;
    assert_eq!(draws.len(), 2);
    assert_eq!(draws[&(actor, 0)].model.as_ref().unwrap().path, "Hands.Left");
    assert_eq!(draws[&(actor, 1)].model.as_ref().unwrap().path, "Hands.Right");
    let left = Arc::clone(draws[&(actor, 0)].model.as_ref().unwrap());
    assert!(sim.vm.store.set(actor, "OtherMesh", Value::Object(Some(first))));
    sim.draw_hud(&mut frame, HudCanvas::default());
    for call in 0..2 {
        assert!(Arc::ptr_eq(&left, frame.hud.draws[&(actor, call)].model.as_ref().unwrap()));
    }
}

#[test]
fn hud_zoom_does_not_change_the_world_projection_already_drawn() {
    let mut package = PackageBuilder::new("Engine");
    package.class("InteractionMaster", None);
    package.class("Canvas", None);
    let viewport = package.class("Player", None);
    package.property(viewport, "Actor", PropertyType::Object, 0);
    let player = package.class("PlayerController", None);
    package.property(player, "myHUD", PropertyType::Object, 0);
    let fov = package.property(player, "FovAngle", PropertyType::Float, 0);
    let overlays = package.function(player, "WorldSpaceOverlays", 0);
    package.script(overlays, Script::new().token(Token::Let).token(Token::InstanceVariable).object(fov)
        .token(Token::FloatConst).int(45_f32.to_bits() as i32).return_void());
    let dir = package.write_to_temp("hud-zoom").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    vm.init_client().unwrap();
    let class = vm.find_class("Engine", "PlayerController").unwrap();
    let player = vm.new_object(class, None);
    let viewport = vm.viewport().unwrap();
    assert!(vm.store.set(viewport, classes::Player::Actor, Value::Object(Some(player))));
    assert!(vm.store.set(player, classes::PlayerController::myHUD, Value::Object(Some(player))));
    assert!(vm.store.set(player, classes::Controller::FovAngle, Value::Float(80.0)));
    let mut sim = Simulation::new(vm, Some((player, None)), PathBuf::new());
    let mut frame = VmFrame::default();
    let canvas = HudCanvas { size: [800.0, 600.0], window_pixels: [800, 600], ..Default::default() };
    sim.draw_hud(&mut frame, canvas);
    assert_eq!(sim.vm.player_fov(), Some(45.0));
    assert_eq!(frame.render.fov, Some(80.0));
    sim.draw_hud(&mut frame, canvas);
    assert_eq!(frame.render.fov, Some(45.0));
}

#[test]
fn repeated_draws_keep_the_calls_but_refresh_the_pose_once_after_hud_scripts() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let actor = vm.stub("Fixture.Viewmodel", "Actor");
    let mut sim = Simulation::new(vm, None, PathBuf::new());
    let mut frame = VmFrame::default();
    let stale = ActorPose {
        base: None, blends: Vec::new(), scales: Vec::new(), controls: Vec::new(), directions: Vec::new(),
        root_pin: Some([1.0; 3]), vertex: None,
    };
    frame.poses.insert(actor, Some(stale));
    frame.hud.items = [1.0, 2.0, 3.0].map(|x| CanvasItem::Actor {
        actor, wireframe: false, clear_z: false, fov: 75.0, view: None,
        location: [x, 0.0, 0.0].into(), rotation: Default::default(), scale: [1.0; 3].into(),
    }).into();
    sim.read_hud_actors(&mut frame);
    assert_eq!(frame.hud.items.len(), 3);
    assert_eq!(sim.hud.drawn, [actor]);
    assert!(frame.poses[&actor].is_none());
    assert!(frame.hud.draws.is_empty());
}
