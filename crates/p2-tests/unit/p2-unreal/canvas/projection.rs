use super::*;
use p2_package::Loader;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_OUT_PARM, CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use Value::{Bool, Float, Object};

const PACKAGE: &str = "Fixture";
const CANVAS: &str = "Canvas";
const INTERACTION: &str = "Interaction";
const VIEWPORT: &str = "Viewport";
const CONTROLLER: &str = "PlayerController";
const TARGET: &str = "SeenTarget";
const EYE: &str = "SeenLocation";
const ANGLE: &str = "SeenRotation";
const WORLD: &str = "WorldToScreen";
const SCREEN: &str = "ScreenToWorld";
const SELECTED: &str = "Selected";
const MOVED: &str = "MovedController";
const LATER: &str = "Later";
const PORTAL: &str = "DrawPortal";
const PORTAL_CALL: &str = "ShowPortal";
const ORIGIN: Vector = Vector::new(1.0, 2.0, 3.0);

struct Scene {
    vm: Vm<Arc<Loader>>,
    canvas: ObjectId,
    interaction: ObjectId,
    player: ObjectId,
    local: ObjectId,
}

fn scene(tag: &str) -> Scene {
    let mut p = PackageBuilder::new(PACKAGE);
    let v = p.struct_type("Vector");
    for name in ["X", "Y", "Z"] {
        p.property(v, name, Ty::Float, 0);
    }
    let r = p.struct_type("Rotator");
    for name in ["Pitch", "Yaw", "Roll"] {
        p.property(r, name, Ty::Int, 0);
    }
    let canvas = p.class(CANVAS, None);
    let canvas_view = p.property(canvas, VIEWPORT, Ty::Object, 0);
    let interaction = p.class(INTERACTION, None);
    let owner_view = p.property(interaction, "ViewportOwner", Ty::Object, 0);
    let portal = p.native_function(canvas, PORTAL, 480);
    for (index, ty) in [Ty::Int, Ty::Int, Ty::Int, Ty::Int, Ty::Object, Ty::Struct(v), Ty::Struct(r), Ty::Int, Ty::Bool].into_iter().enumerate() {
        let flags = if index < 7 { CPF_PARM } else { CPF_PARM | CPF_OPTIONAL_PARM };
        p.property(portal, &format!("Arg{index}"), ty, flags);
    }
    let show = p.function(canvas, PORTAL_CALL, 0);
    let mut code = Script::new().byte(0x61).byte(224);
    for value in [10, 20, 80, 60] {
        code = code.token(Token::IntConstByte).byte(value);
    }
    p.script(show, code.token(Token::NoObject).token(Token::VectorConst).int(0).int(0).int(0)
        .token(Token::RotationConst).int(0).int(0).int(0).token(Token::Nothing).token(Token::False)
        .token(Token::EndFunctionParms).return_void());
    let actor = p.class("Actor", None);
    p.property(actor, "Level", Ty::Object, 0);
    let level = p.class("LevelInfo", Some(actor));
    p.property(level, "bBegunPlay", Ty::Bool, 0);
    let pc = p.class(CONTROLLER, Some(actor));
    let location = p.property(pc, "Location", Ty::Struct(v), 0);
    p.property(pc, "Rotation", Ty::Struct(r), 0);
    for (owner, slot) in [(canvas, canvas_view), (interaction, owner_view)] {
        let moved = p.property(owner, MOVED, Ty::Object, 0);
        let turn = p.function(owner, "Turn", 0);
        p.script(turn, Script::new().token(Token::Let).context_field(moved, location, 12)
            .token(Token::VectorConst).int(0).int(0).int(0)
            .token(Token::Return).token(Token::RotationConst).int(4).int(5).int(6));
        let [point, eye] = [SELECTED, LATER].map(|field| {
            let other = p.property(owner, field, Ty::Object, 0);
            let f = p.function(owner, &format!("Select{field}"), 0);
            p.script(f, Script::new().token(Token::Let).token(Token::InstanceVariable).object(slot)
                .token(Token::InstanceVariable).object(other).token(Token::Return)
                .token(Token::VectorConst).int(0).int(0).int(0));
            f
        });
        for name in [SCREEN, WORLD] {
            let native = p.native_function(owner, name, 0);
            p.property(native, "Point", Ty::Struct(v), CPF_PARM);
            p.property(native, "CameraLocation", Ty::Struct(v), CPF_PARM | CPF_OPTIONAL_PARM);
            p.property(native, "CameraRotation", Ty::Struct(r), CPF_PARM | CPF_OPTIONAL_PARM);
            p.property(native, "ReturnValue", Ty::Struct(v), CPF_PARM | CPF_RETURN_PARM);
            let switch = p.function(owner, &format!("Switch{name}"), 0);
            p.script(switch, Script::new().token(Token::Return).token(Token::FinalFunction).object(native)
                .token(Token::FinalFunction).object(point).token(Token::EndFunctionParms)
                .token(Token::FinalFunction).object(eye).token(Token::EndFunctionParms)
                .token(Token::Nothing).token(Token::EndFunctionParms));
            let caller = p.function(owner, &format!("Call{name}"), 0);
            let point = p.property(caller, "Input", Ty::Struct(v), CPF_PARM);
            p.script(caller, Script::new().token(Token::Return).token(Token::FinalFunction).object(native)
                .token(Token::LocalVariable).object(point).token(Token::Nothing)
                .token(Token::FinalFunction).object(turn).token(Token::EndFunctionParms).token(Token::EndFunctionParms));
        }
    }
    let viewport = p.class(VIEWPORT, None);
    p.property(viewport, "Actor", Ty::Object, 0);
    let fov = p.property(pc, "FovAngle", Ty::Float, 0);
    let event = p.function(pc, "PlayerCalcView", FUNC_EVENT);
    let mut code = Script::new();
    for (field, param, ty) in [(TARGET, "ViewActor", Ty::Object), (EYE, "ViewLocation", Ty::Struct(v)), (ANGLE, "ViewRotation", Ty::Struct(r))] {
        let seen = p.property(pc, field, ty, 0);
        let input = p.property(event, param, ty, CPF_PARM | CPF_OUT_PARM);
        code = code.token(Token::Let).token(Token::InstanceVariable).object(seen).token(Token::LocalVariable).object(input);
        if field == ANGLE {
            code = code.token(Token::Let).token(Token::LocalVariable).object(input)
                .token(Token::RotationConst).int(0).int(16384).int(0);
        }
    }
    p.script(event, code.token(Token::Let).token(Token::InstanceVariable).object(fov)
        .token(Token::FloatConst).int(90.0_f32.to_bits() as i32).return_void());
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [canvas, interaction, owned, first, player, local] = [CANVAS, INTERACTION, VIEWPORT, VIEWPORT, CONTROLLER, CONTROLLER].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    vm.host.client.viewport = Some(first);
    vm.set_player(local).unwrap();
    vm.media.canvas.size = [640.0, 480.0];
    vm.store.set(canvas, classes::Canvas::Viewport, Object(Some(owned)));
    vm.store.set(interaction, classes::Interaction::ViewportOwner, Object(Some(owned)));
    vm.store.set(owned, classes::Player::Actor, Object(Some(player)));
    vm.store.set(player, classes::Actor::Location, Value::Vector(ORIGIN));
    vm.store.set(player, classes::Actor::Rotation, Value::Rotator([1, 2, 3].into()));
    vm.store.set(player, classes::Controller::FovAngle, Float(60.0));
    Scene { vm, canvas, interaction, player, local }
}

#[test]
fn a_suppressed_camera_event_keeps_all_three_seed_values_until_begin_play() {
    let Scene { mut vm, player, .. } = scene("view-before-play");
    let level = vm.find_class(PACKAGE, "LevelInfo").unwrap();
    let level = vm.new_object(level, None);
    let viewport = vm.viewport().unwrap();
    assert!(vm.store.set(viewport, classes::Player::Actor, Object(Some(player))));
    assert!(vm.store.set(player, classes::Actor::Level, Object(Some(level))));
    let view = vm.player_view().unwrap().unwrap();
    assert_eq!(view.actor, Some(player));
    assert_eq!(view.location, ORIGIN);
    assert_eq!(view.rotation, [1, 2, 3].into());
    assert_eq!(vm.player_fov(), Some(60.0));
    assert_eq!(vm.store.get(player, TARGET), Some(Object(None)));
    assert!(vm.store.set(level, classes::LevelInfo::bBegunPlay, Bool(true)));
    assert_eq!(vm.player_view().unwrap().unwrap().rotation, [0, 16384, 0].into());
    assert_eq!(vm.player_fov(), Some(90.0));
}

#[test]
fn world_view_starts_with_the_active_viewport_controller_and_preserves_partial_outputs() {
    let Scene { mut vm, player, local, .. } = scene("world-view");
    let viewport = vm.viewport().unwrap();
    assert!(vm.store.set(viewport, classes::Player::Actor, Object(Some(player))));
    assert_eq!(vm.player_fov(), Some(60.0));
    let view = vm.player_view().unwrap().unwrap();
    assert_eq!(vm.store.get(player, TARGET), Some(Object(Some(player))));
    assert_eq!(vm.store.get(player, EYE), Some(Value::Vector(ORIGIN)));
    assert_eq!(vm.store.get(player, ANGLE), Some(Value::Rotator([1, 2, 3].into())));
    assert_eq!(view.actor, Some(player));
    assert_eq!(view.location, ORIGIN);
    assert_eq!(view.rotation, [0, 16384, 0].into());
    assert_eq!(vm.player_fov(), Some(90.0));
    assert_eq!(vm.player(), Some(local));
    assert_eq!(vm.store.get(local, TARGET), Some(Object(None)));
    vm.store.set(viewport, classes::Player::Actor, Object(None));
    assert!(vm.player_view().unwrap().is_none());
    assert_eq!(vm.player_fov(), None);
    vm.host.client.viewport = None;
    assert_eq!(vm.player_view().unwrap().unwrap().actor, Some(local));
}

#[test]
fn both_projections_use_the_receivers_viewport_and_the_script_camera() {
    let Scene { mut vm, canvas, interaction, player, local } = scene("projection-owner");
    for receiver in [canvas, interaction] {
        vm.store.set(player, EYE, Value::Vector(Vector::ZERO));
        vm.store.set(player, TARGET, Object(Some(player)));
        vm.store.set(player, classes::Controller::FovAngle, Float(60.0));
        let pixel = Value::Vector([640.0, 240.0, 0.0].into());
        let Some(Value::Vector(ray)) = vm.call_native(SCREEN, Some(receiver), &mut [pixel]).unwrap() else { panic!() };
        assert_eq!(vm.store.get(player, EYE), Some(Value::Vector(ORIGIN)));
        assert_eq!(vm.store.get(player, ANGLE), Some(Value::Rotator([1, 2, 3].into())));
        assert_eq!(vm.store.get(player, TARGET), Some(Object(None)));
        assert!((ray - Vector::new(-5.0, 5.0, 0.0)).size() < 0.001, "{ray:?}");
        let eye = Value::Vector([10.0, 0.0, 0.0].into());
        let point = Value::Vector([5.0, 10.0, 0.0].into());
        vm.store.set(player, classes::Controller::FovAngle, Float(60.0));
        let Some(Value::Vector(screen)) = vm.call_native(WORLD, Some(receiver), &mut [point, eye.clone(), Value::Rotator(Rotator::ZERO)]).unwrap() else { panic!() };
        assert_eq!(vm.store.get(player, EYE), Some(eye));
        assert_eq!(vm.store.get(player, ANGLE), Some(Value::Rotator(Rotator::ZERO)));
        assert!((screen - Vector::new(480.5, 240.5, 0.5)).size() < 0.001, "{screen:?}");
    }
    assert_eq!(vm.store.get(local, classes::Controller::FovAngle), Some(Float(0.0)));
}

#[test]
fn bytecode_preserves_a_skipped_eye_and_returns_the_projected_vector() {
    let Scene { mut vm, canvas, interaction, player, .. } = scene("projection-bytecode");
    for receiver in [canvas, interaction] {
        let class = vm.store.object(receiver).class.unwrap();
        for (name, point, expected) in [
            (SCREEN, [320.0, 240.0, 0.0], [0.0, 5.0, 0.0]),
            (WORLD, [1.0, 12.0, 3.0], [320.5, 240.5, 0.5]),
        ] {
            vm.store.set(player, EYE, Value::Vector(Vector::ZERO));
            vm.store.set(player, ANGLE, Value::Rotator(Rotator::ZERO));
            vm.store.set(receiver, MOVED, Object(Some(player)));
            vm.store.set(player, classes::Actor::Location, Value::Vector(ORIGIN));
            let f = vm.find_function(class, &format!("Call{name}")).unwrap().unwrap();
            let Some(Value::Vector(result)) = vm.call(&f, Some(receiver), class, [Value::Vector(point.into())]).unwrap() else { panic!() };
            assert_eq!(vm.store.get(player, EYE), Some(Value::Vector(ORIGIN)));
            assert_eq!(vm.store.get(player, classes::Actor::Location), Some(Value::Vector(Vector::ZERO)));
            assert_eq!(vm.store.get(player, ANGLE), Some(Value::Rotator([4, 5, 6].into())));
            assert!((result - Vector::from(expected)).size() < 0.001, "{name} {result:?}");
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn projection_selects_the_controller_between_point_and_eye_expressions() {
    let Scene { mut vm, canvas, interaction, player, local } = scene("projection-evaluation");
    let owned = vm.store.read_or(canvas, classes::Canvas::Viewport, None).unwrap();
    let host = vm.viewport().unwrap();
    for mode in [crate::FunctionProfiling::Off, crate::FunctionProfiling::On] {
        vm.profile_functions(mode);
        for receiver in [canvas, interaction] {
            let class = vm.store.object(receiver).class.unwrap();
            for name in [SCREEN, WORLD] {
                let f = vm.find_function(class, &format!("Switch{name}")).unwrap().unwrap();
                for (first, second, selected, skipped) in [(owned, host, player, local), (host, owned, local, player)] {
                    vm.store.set(receiver, SELECTED, Object(Some(first)));
                    vm.store.set(receiver, LATER, Object(Some(second)));
                    for pc in [player, local] {
                        vm.store.set(pc, EYE, Value::Vector(ORIGIN));
                    }
                    vm.call(&f, Some(receiver), class, []).unwrap();
                    assert_eq!(vm.store.get(selected, EYE), Some(Value::Vector(Vector::ZERO)));
                    assert_eq!(vm.store.get(skipped, EYE), Some(Value::Vector(ORIGIN)));
                }
            }
        }
    }
    vm.store.set(canvas, SELECTED, Object(None));
    let class = vm.store.object(canvas).class.unwrap();
    let f = vm.find_function(class, &format!("Switch{WORLD}")).unwrap().unwrap();
    vm.call(&f, Some(canvas), class, []).unwrap();
    assert_eq!(vm.store.get(canvas, classes::Canvas::Viewport), Some(Object(None)));
}

#[test]
fn only_an_ownerless_interaction_uses_the_first_viewport() {
    let Scene { mut vm, canvas, interaction, local, .. } = scene("projection-fallback");
    vm.store.set(canvas, classes::Canvas::Viewport, Object(None));
    vm.store.set(interaction, classes::Interaction::ViewportOwner, Object(None));
    for name in [SCREEN, WORLD] {
        let warnings = vm.diagnostics.log.len();
        let angle = Value::Rotator([21, 22, 23].into());
        let mut args = [Value::Vector([0.0, 10.0, 0.0].into()), Value::Map, angle.clone()];
        vm.store.set(local, ANGLE, Value::Rotator(Rotator::ZERO));
        assert_eq!(vm.call_native(name, Some(canvas), &mut args).unwrap(), None);
        assert_eq!(vm.diagnostics.log.len(), warnings + 1);
        assert_eq!(vm.store.get(local, ANGLE), Some(Value::Rotator(Rotator::ZERO)));
        assert!(matches!(vm.call_native(name, Some(interaction), &mut args).unwrap(), Some(Value::Vector(_))));
        assert_eq!(vm.store.get(local, ANGLE), Some(angle));
    }
}

#[test]
fn actor_draws_capture_fov_before_the_callback_and_consume_a_clear_once() {
    let Scene { mut vm, canvas, player, local, .. } = scene("actor-view");
    let actor = Object(Some(local));
    for args in [
        &mut [Object(None), Bool(false), Bool(true)][..],
        &mut [actor.clone(), Bool(false), Bool(true)][..],
        &mut [actor, Bool(false), Value::Map, Float(75.0)][..],
    ] {
        assert_eq!(vm.call_native("DrawActor", Some(canvas), args).unwrap(), None);
    }
    let [CanvasItem::Actor { clear_z: true, fov: 60.0, view, .. }, CanvasItem::Actor { clear_z: false, fov: 75.0, .. }] = vm.media.canvas.items.as_slice() else {
        panic!("{:?}", vm.media.canvas.items);
    };
    assert_eq!(*view, Some((ORIGIN, [0, 16384, 0].into())));
    assert_eq!(vm.store.get(player, TARGET), Some(Object(Some(player))));
}

#[test]
fn canvas_lines_start_with_an_empty_view_on_the_viewport_controller() {
    let Scene { mut vm, canvas, player, .. } = scene("canvas-line-view");
    vm.store.set(player, TARGET, Object(Some(player)));
    let mut args = [Value::Vector([0.0, 10.0, 0.0].into()), Value::Vector([1.0, 10.0, 0.0].into())];
    assert_eq!(vm.call_native("Draw3DLine", Some(canvas), &mut args).unwrap(), None);
    assert_eq!(vm.store.get(player, TARGET), Some(Object(None)));
    assert_eq!(vm.store.get(player, EYE), Some(Value::Vector(Vector::ZERO)));
    assert_eq!(vm.store.get(player, ANGLE), Some(Value::Rotator(Rotator::ZERO)));
    assert_eq!(vm.store.get(player, classes::Controller::FovAngle), Some(Float(90.0)));
    assert!(matches!(vm.media.canvas.items.as_slice(), [CanvasItem::Line { .. }]));
}

#[test]
fn portal_calls_keep_order_with_an_omitted_fov_and_no_camera_actor() {
    use Value::Int;
    let Scene { mut vm, canvas, player, .. } = scene("portal-order");
    let class = vm.store.object(canvas).class.unwrap();
    let f = vm.find_function(class, PORTAL_CALL).unwrap().unwrap();
    assert_eq!(vm.call(&f, Some(canvas), class, []).unwrap(), None);
    let mut args = [Int(1), Int(2), Int(3), Int(4), Object(None), Value::Vector(ORIGIN), Value::Rotator(Rotator::ZERO), Int(75)];
    assert_eq!(vm.call_native(PORTAL, Some(canvas), &mut args).unwrap(), None);
    assert_eq!(vm.media.canvas.items, [
        CanvasItem::Portal { rect: [10.0, 20.0, 80.0, 60.0], location: Vector::ZERO, rotation: Rotator::ZERO, fov: 90.0 },
        CanvasItem::Portal { rect: [1.0, 2.0, 3.0, 4.0], location: ORIGIN, rotation: Rotator::ZERO, fov: 75.0 },
    ]);
    assert_eq!(vm.store.get(player, classes::Controller::FovAngle), Some(Float(60.0)));
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn named_canvas_draws_and_measurements_have_no_return_slot() {
    let Scene { mut vm, canvas, .. } = scene("canvas-void");
    for name in ["DrawText", "DrawTextClipped", "StrLen", "TextSize"] {
        let mut args = [Value::Str("Sample".into()), Float(2.0), Float(3.0)];
        let count = if name.starts_with("Draw") { 1 } else { 3 };
        assert_eq!(vm.call_native(name, Some(canvas), &mut args[..count]).unwrap(), None, "{name}");
    }
    for name in ["DrawTile", "DrawTileClipped"] {
        let mut args = [Object(None), Float(8.0), Float(4.0), Float(0.0), Float(0.0), Float(8.0), Float(4.0)];
        assert_eq!(vm.call_native(name, Some(canvas), &mut args).unwrap(), None, "{name}");
    }
    let mut camera = [Value::Vector(Vector::ZERO), Value::Rotator(Rotator::ZERO)];
    assert_eq!(vm.call_native("GetCameraLocation", Some(canvas), &mut camera).unwrap(), None);
    assert_eq!(camera, [Value::Vector(ORIGIN), Value::Rotator([0, 16384, 0].into())]);
    assert!(vm.media.canvas.items.is_empty());
    assert!(vm.diagnostics.missing_natives.is_empty());
}
