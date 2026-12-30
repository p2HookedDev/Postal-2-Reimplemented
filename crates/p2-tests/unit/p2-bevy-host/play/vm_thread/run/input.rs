use super::*;
use bevy::ecs::system::RunSystemOnce;
use p2_script::flags::{CPF_INPUT, CPF_OUT_PARM, CPF_RETURN_PARM, FUNC_EXEC};
use p2_unreal::classes::{Player, PlayerController};

#[path = "input/look.rs"]
mod look;

const ENGINE: &str = "Engine";
const PLAYER_TICK_PROBE: u32 = 37;
const CONCAT: u16 = 112;
const ADD: u16 = 174;
const COMMANDS: &str = "Commands";
const TYPED: &str = "Typed";
const TOTALS: [&str; 3] = ["Travelled", "Turned", "Pitched"];

fn accumulate(script: Script, into: i32, operation: u16) -> Script {
    script.token(Token::Let).token(Token::InstanceVariable).object(into).native(operation).token(Token::InstanceVariable).object(into)
}

fn input_level(tag: &str) -> (PlayWorld, ObjectId, ObjectId) {
    let mut p = PackageBuilder::new(ENGINE);
    let object = p.class("Object", None);
    for (name, id, ty) in [("Concat_StrStr", CONCAT, Ty::Str), ("Add_FloatFloat", ADD, Ty::Float)] {
        let op = p.native_function(object, name, id);
        for arg in ["A", "B"] {
            p.property(op, arg, ty, CPF_PARM);
        }
    }
    let actor = p.class("Actor", Some(object));
    let info = p.class("LevelInfo", Some(actor));
    p.property(info, "TimeSeconds", Ty::Float, 0);
    p.property(info, "Game", Ty::Object, 0);
    p.object(info, "MapLevel");
    let pawn = p.class("Pawn", Some(actor));
    p.object(pawn, "TestPawn");
    let controller = p.class("Controller", Some(actor));
    p.property(controller, "Pawn", Ty::Object, 0);
    let player = p.class("PlayerController", Some(controller));
    let owner = p.property(player, "Player", Ty::Object, 0);
    p.property(player, "PlayerInput", Ty::Object, 0);
    let target = p.object(player, "TestPlayer");
    p.class("PlayerInput", Some(object));
    look::script_camera(&mut p, object, actor, player);
    let game = p.class("GameInfo", Some(actor));
    let login = p.function(game, "Login", FUNC_EVENT);
    for param in ["Portal", "Options"] {
        p.property(login, param, Ty::Str, CPF_PARM);
    }
    p.property(login, "Error", Ty::Str, CPF_PARM | CPF_OUT_PARM);
    p.property(login, "ReturnValue", Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    p.script(login, Script::new().token(Token::Return).token(Token::ObjectConst).object(target));

    let viewport = p.class("Player", Some(object));
    let mouse = p.property(viewport, "bShowWindowsMouse", Ty::Bool, 0);
    let commands = p.property(player, COMMANDS, Ty::Str, 0);
    for (name, symbol, show) in [("Fire", "F", None), ("StopFire", "R", None), ("OpenMenu", "M", Some(Token::True)), ("CloseMenu", "C", Some(Token::False))] {
        let event = p.function(player, name, FUNC_EXEC);
        let mut body = accumulate(Script::new(), commands, CONCAT).ascii(symbol).token(Token::EndFunctionParms);
        if let Some(value) = show {
            body = body.token(Token::LetBool).context_field(owner, mouse, 1).token(value);
        }
        p.script(event, body.return_void());
    }
    p.probe(player, PLAYER_TICK_PROBE);
    let tick = p.function(player, "PlayerTick", FUNC_EVENT);
    p.property(tick, "Delta", Ty::Float, CPF_PARM);
    let mut script = Script::new();
    for (name, total) in ["aMove", "aTurn", "aPitch"].into_iter().zip(TOTALS) {
        let axis = p.property(player, name, Ty::Float, CPF_INPUT);
        let output = p.property(player, total, Ty::Float, 0);
        script = accumulate(script, output, ADD).token(Token::InstanceVariable).object(axis).token(Token::EndFunctionParms);
    }
    p.script(tick, script.return_void());

    for field in ["Actor", "InteractionMaster"] {
        p.property(viewport, field, Ty::Object, 0);
    }
    let master = p.class("InteractionMaster", Some(object));
    p.array_property(master, "GlobalInteractions", Ty::Object, 0);
    let typed = p.property(master, TYPED, Ty::Str, 0);
    let event = p.function(master, "Process_KeyType", FUNC_EVENT);
    p.array_property(event, "Interactions", Ty::Object, CPF_PARM);
    p.property(event, "Code", Ty::Byte, CPF_PARM);
    let text = p.property(event, "Text", Ty::Str, CPF_PARM);
    p.script(event, accumulate(Script::new(), typed, CONCAT).token(Token::LocalVariable).object(text).token(Token::EndFunctionParms).return_void());

    let mut play = level(p, ENGINE, tag);
    let sim = play.sim_mut().unwrap();
    let vm = &mut sim.vm;
    vm.add_config("User", p2_package::Ini::parse("[Engine.Input]\nW=Axis aMove Speed=1\nMouseX=Axis aTurn Speed=1\nMouseY=Axis aPitch Speed=1\nLeftMouse=Fire | OnRelease StopFire\nEscape=OpenMenu\nTab=CloseMenu\n"));
    vm.init_client().unwrap();
    let master = vm.store.read_or(vm.viewport().unwrap(), Player::InteractionMaster, None).unwrap();
    let (player, _) = vm.login("").unwrap().unwrap();
    let pawn = vm.actors().find(|&id| vm.store.is_a(id, Kind::Pawn)).unwrap();
    let input = vm.find_class(ENGINE, "PlayerInput").unwrap();
    let input = vm.new_object(input, None);
    assert!(vm.store.set(player, PlayerController::PlayerInput, Value::Object(Some(input))));
    assert!(vm.store.set(player, Controller::Pawn, Value::Object(Some(pawn))));
    sim.player = Some(player);
    (play, player, master)
}

fn input_world(tag: &str) -> (World, ObjectId, ObjectId) {
    let (map, player, master) = input_level(tag);
    let mut play = Play { fixed: Some(SimulationClock::default()), threaded: false, ..Play::default() };
    play.set(Some(map));
    let mut world = World::new();
    world.init_resource::<Time>();
    world.init_resource::<FrameTimes>();
    world.init_resource::<MoversSeen>();
    world.init_resource::<ShadowOnly>();
    world.init_resource::<sound::SoundSources>();
    world.insert_resource(play);
    world.insert_resource(PlayerInput { playing: true, ..Default::default() });
    (world, player, master)
}

fn frame(world: &mut World, ms: u64) {
    world.resource_mut::<Time>().advance_by(Duration::from_millis(ms));
    world.run_system_once(gather_input).unwrap();
    world.run_system_once(hand_off).unwrap();
}

fn check(world: &mut World, player: ObjectId, master: ObjectId, commands: &str, typed: &str, expected: [f32; 3]) {
    world.resource_mut::<Play>().world_mut().unwrap().with_vm(|vm| {
        assert_eq!(vm.store.get(player, COMMANDS), Some(Value::Str(commands.into())));
        assert_eq!(vm.store.get(master, TYPED), Some(Value::Str(typed.into())));
        for (total, target) in TOTALS.into_iter().zip(expected) {
            let Some(Value::Float(value)) = vm.store.get(player, total) else { panic!("{total}") };
            assert!((value - target).abs() < 0.001, "{total} was {value}, wanted {target}");
        }
    }).unwrap();
}

#[test]
fn a_stall_drains_clicks_text_and_mouse_counts_once_but_keeps_movement() {
    let (mut world, player, master) = input_world("input-stall");
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.held.extend(["W", "LeftMouse"]);
        input.key_events.extend([("W", true), ("LeftMouse", true)]);
        input.typed.push('a');
        input.mouse = [2.0, -1.0];
    }
    frame(&mut world, 5);
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.held.pop();
        input.key_events.push(("LeftMouse", false));
        input.typed.push('é');
        input.mouse = [3.0, -3.0];
    }
    frame(&mut world, 5);
    world.resource_mut::<PlayerInput>().key_events.extend([("Escape", true), ("Escape", false)]);
    frame(&mut world, 5);
    assert_eq!(world.resource::<FrameTimes>().vm_steps, 0);
    assert_eq!(world.resource::<Play>().backlog.total_motion(), [5.0, -4.0]);
    check(&mut world, player, master, "", "", [0.0; 3]);
    frame(&mut world, 80);
    assert_eq!(world.resource::<FrameTimes>().vm_steps, 4);
    assert!(world.resource::<Play>().world().unwrap().shows_mouse());
    check(&mut world, player, master, "FRM", "aé", [80.0, 60.0, -48.0]);
    frame(&mut world, 5);
    assert_eq!(world.resource::<FrameTimes>().vm_steps, 6);
    check(&mut world, player, master, "FRM", "aé", [120.0, 60.0, -48.0]);
    world.resource_mut::<PlayerInput>().held.clear();
    frame(&mut world, 17);
    check(&mut world, player, master, "FRM", "aé", [120.0, 60.0, -48.0]);
}

#[test]
fn closing_a_menu_does_not_turn_the_camera_by_earlier_pointer_motion() {
    let (mut world, player, master) = input_world("input-menu");
    world.resource_mut::<PlayerInput>().key_events.extend([("Escape", true), ("Escape", false)]);
    frame(&mut world, 17);
    assert!(world.resource::<Play>().world().unwrap().shows_mouse());
    world.resource_mut::<PlayerInput>().mouse = [20.0, -10.0];
    frame(&mut world, 5);
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.key_events.extend([("Tab", true), ("Tab", false)]);
        input.mouse = [1.0, 2.0];
    }
    frame(&mut world, 80);
    assert!(!world.resource::<Play>().world().unwrap().shows_mouse());
    check(&mut world, player, master, "MC", "", [0.0, 12.0, 24.0]);
}

#[test]
fn a_threaded_job_consumes_both_taps_and_never_replays_a_held_fire_command() {
    let (mut world, player, master) = input_world("input-thread");
    world.resource_mut::<Play>().threaded = true;
    frame(&mut world, 17);
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.held.extend(["W", "LeftMouse"]);
        input.key_events.extend([("W", true), ("LeftMouse", true), ("LeftMouse", false), ("LeftMouse", true)]);
        input.typed.push_str("hi");
        input.mouse = [2.0, 3.0];
    }
    frame(&mut world, 80);
    check(&mut world, player, master, "FRF", "hi", [80.0, 24.0, 36.0]);
    frame(&mut world, 3);
    check(&mut world, player, master, "FRF", "hi", [100.0, 24.0, 36.0]);
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.held.clear();
        input.key_events.extend([("LeftMouse", false), ("W", false)]);
    }
    frame(&mut world, 17);
    check(&mut world, player, master, "FRFR", "hi", [100.0, 24.0, 36.0]);
    frame(&mut world, 34);
    check(&mut world, player, master, "FRFR", "hi", [100.0, 24.0, 36.0]);
}

#[test]
fn a_reveal_hold_discards_motion_on_both_sides_of_a_queued_release() {
    let (mut world, player, master) = input_world("input-reveal");
    world.resource_mut::<PlayerInput>().held.push("LeftMouse");
    frame(&mut world, 17);
    check(&mut world, player, master, "F", "", [0.0; 3]);
    world.resource_mut::<PlayerInput>().mouse = [2.0, 3.0];
    frame(&mut world, 5);
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.held.clear();
        input.key_events.extend([("LeftMouse", false), ("Escape", true), ("Escape", false)]);
        input.typed.push('x');
        input.mouse = [4.0, 5.0];
    }
    frame(&mut world, 5);
    assert_eq!(world.resource::<Play>().backlog.total_motion(), [6.0, 8.0]);
    world.resource_mut::<Play>().backlog.drop_held_input();
    assert_eq!(world.resource::<Play>().backlog.total_motion(), [0.0; 2]);
    frame(&mut world, 7);
    check(&mut world, player, master, "FR", "", [0.0; 3]);
}

fn rebuild_without_a_pawn(world: &mut World, player: ObjectId) -> ObjectId {
    let mut play = world.resource_mut::<Play>();
    let loader = Arc::clone(play.world().unwrap().loader());
    let mut vm = play.take_vm().unwrap();
    let pawn = vm.store.read_or(player, Controller::Pawn, None).unwrap();
    assert!(vm.store.set(player, Controller::Pawn, Value::Object(None)));
    let login = vm.player().map(|controller| (controller, vm.store.read_or(controller, Controller::Pawn, None)));
    assert_eq!(login, Some((player, None)));
    play.set(Some(PlayWorld::new(vm, loader, Vec3::ZERO, login, PathBuf::new())));
    pawn
}

#[test]
fn a_rebuilt_world_without_a_pawn_opens_and_closes_a_menu_only_while_input_is_enabled() {
    let (mut world, player, master) = input_world("input-pawnless-menu");
    rebuild_without_a_pawn(&mut world, player);
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.playing = false;
        input.held.push("W");
        input.key_events.extend([("W", true), ("Escape", true), ("Escape", false)]);
        input.mouse = [2.0, -1.0];
    }
    frame(&mut world, 17);
    check(&mut world, player, master, "", "", [0.0; 3]);
    assert!(!world.resource::<Play>().world().unwrap().shows_mouse());
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.playing = true;
        input.held.clear();
    }
    frame(&mut world, 17);
    check(&mut world, player, master, "", "", [0.0; 3]);
    world.resource_mut::<PlayerInput>().key_events.extend([("Escape", true), ("Escape", false)]);
    frame(&mut world, 17);
    check(&mut world, player, master, "M", "", [0.0; 3]);
    assert!(world.resource::<Play>().world().unwrap().shows_mouse());
    world.resource_mut::<PlayerInput>().key_events.extend([("Tab", true), ("Tab", false)]);
    frame(&mut world, 17);
    check(&mut world, player, master, "MC", "", [0.0; 3]);
    assert!(!world.resource::<Play>().world().unwrap().shows_mouse());
}

#[test]
fn keys_held_without_a_pawn_carry_through_a_later_possession() {
    let (mut world, player, master) = input_world("input-pawnless-possess");
    let pawn = rebuild_without_a_pawn(&mut world, player);
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.held.extend(["W", "LeftMouse"]);
        input.key_events.extend([("W", true), ("LeftMouse", true)]);
    }
    frame(&mut world, 17);
    check(&mut world, player, master, "F", "", [20.0, 0.0, 0.0]);
    world.resource_mut::<Play>().world_mut().unwrap().with_vm(|vm| assert!(vm.store.set(player, Controller::Pawn, Value::Object(Some(pawn))))).unwrap();
    frame(&mut world, 17);
    check(&mut world, player, master, "F", "", [40.0, 0.0, 0.0]);
    {
        let mut input = world.resource_mut::<PlayerInput>();
        input.held.clear();
        input.key_events.extend([("LeftMouse", false), ("W", false)]);
        input.mouse = [2.0, 3.0];
    }
    frame(&mut world, 17);
    check(&mut world, player, master, "FR", "", [40.0, 24.0, 36.0]);
}
