use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_PARM, FUNC_NATIVE};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::CanvasItem;
use crate::classes::{Canvas, Pawn, PlayerController};
use crate::{FunctionProfiling, Value, Vm};

const ENGINE: &str = "Engine";
const PLAYER: &str = "PlayerController";
const OWNER: &str = "PlayerOwner";
const BODY: &str = "PawnOwner";
const PAWN: &str = "Pawn";
const WEAPON: &str = "Weapon";
const MOD_WEAPON: &str = "ModWeapon";
const FOOT: &str = "Foot";
const MY_FOOT: &str = "MyFoot";
const REPLACEMENT: &str = "Replacement";
const MOD_HUD: &str = "ModHUD";
const HUD: &str = "HUD";
const CANVAS: &str = "Canvas";
const CURRENT: &str = "myHUD";
const FLAGS: &str = "ShowFlags";
const VISIBLE: i32 = crate::show::SHOW_ACTORS as i32;
const BLOCKED: &str = "WindowOpen";
const PREVIEW: &str = "bForceViewmodel";
const MATERIAL: &str = "Material";
const MARKER: &str = "Marker";
const POST: &str = "PostRender";
const DRAW: &str = "DrawHUD";
const WORLD_OVERLAYS: &str = "WorldSpaceOverlays";
const OVERLAY: &str = "RenderOverlays";
const PARAM: &str = "C";

fn load_hud_package(p: PackageBuilder, tag: &str) -> Vm<Arc<Loader>> {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

fn hud_fixture() -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(ENGINE);
    let canvas = p.class(CANVAS, None);
    let x = p.property(canvas, "CurX", Ty::Float, 0);
    p.property(canvas, "CurYL", Ty::Float, 0);
    let style = p.property(canvas, "Style", Ty::Byte, 0);
    let reset = p.function(canvas, "Reset", 0);
    p.script(reset, Script::new().token(Token::Let).token(Token::InstanceVariable).object(x)
        .token(Token::FloatConst).int(0).token(Token::Let).token(Token::InstanceVariable).object(style)
        .token(Token::ByteConst).byte(1).return_void());
    let tile = p.function(canvas, "DrawTile", FUNC_NATIVE);
    p.property(tile, "Mat", Ty::Object, CPF_PARM);
    for arg in ["XL", "YL", "U", "V", "UL", "VL"] {
        p.property(tile, arg, Ty::Float, CPF_PARM);
    }

    p.class(MATERIAL, None);
    let actor = p.class("Actor", None);
    let marker = p.property(actor, MARKER, Ty::Object, 0);
    let player = p.class(PLAYER, Some(actor));
    p.property(player, CURRENT, Ty::Object, 0);
    p.property(player, FLAGS, Ty::Int, 0);
    let behind = p.property(player, "bBehindView", Ty::Bool, 0);
    let preview = p.property(player, PREVIEW, Ty::Bool, 0);
    let view = p.property(player, "ViewTarget", Ty::Object, 0);
    let pawn = p.class(PAWN, Some(actor));
    let equipped = p.property(pawn, WEAPON, Ty::Object, 0);
    let my_foot = p.property(pawn, MY_FOOT, Ty::Object, 0);
    let weapon = p.class(WEAPON, Some(actor));
    let mod_weapon = p.class(MOD_WEAPON, Some(weapon));
    let foot = p.class(FOOT, Some(weapon));
    let viewer = p.property(foot, OWNER, Ty::Object, 0);
    let replacement = p.property(foot, REPLACEMENT, Ty::Object, 0);
    let draw = |param| {
        let mut s = Script::new().token(Token::Context).token(Token::LocalVariable).object(param).word(41).byte(0)
            .token(Token::FinalFunction).object(tile).token(Token::InstanceVariable).object(marker);
        for value in [8_f32, 4.0, 0.0, 0.0, 8.0, 4.0] {
            s = s.token(Token::FloatConst).int(value.to_bits() as i32);
        }
        s.token(Token::EndFunctionParms)
    };
    let render = p.function(weapon, OVERLAY, 0);
    let param = p.property(render, PARAM, Ty::Object, CPF_PARM);
    p.script(render, draw(param).return_void());
    let kick = p.override_function(foot, OVERLAY, 0, render);
    let param = p.property(kick, PARAM, Ty::Object, CPF_PARM);
    p.script(kick, draw(param).token(Token::Let).token(Token::Context).token(Token::LocalVariable).object(param)
        .word(5).byte(1).token(Token::InstanceVariable).object(style).token(Token::ByteConst).byte(3)
        .token(Token::Let).context_field(viewer, view, 4)
        .token(Token::InstanceVariable).object(replacement).return_void());

    let hud = p.class(HUD, Some(actor));
    let owner = p.property(hud, OWNER, Ty::Object, 0);
    let derived = p.class(MOD_HUD, Some(hud));
    let body = p.property(derived, BODY, Ty::Object, 0);
    let blocked = p.property(derived, BLOCKED, Ty::Bool, 0);
    let base_draw = p.function(hud, DRAW, 0);
    p.property(base_draw, PARAM, Ty::Object, CPF_PARM);
    p.script(base_draw, Script::new().return_void());
    let mod_draw = p.override_function(derived, DRAW, 0, base_draw);
    let param = p.property(mod_draw, PARAM, Ty::Object, CPF_PARM);
    p.script(mod_draw, draw(param).return_void());

    let not = p.native_function(actor, "Not_PreBool", 129);
    p.property(not, "A", Ty::Bool, CPF_PARM);
    let first_person = |s: Script, next| s.token(Token::JumpIfNot).word(next)
        .byte(129).context_field(owner, behind, 4).token(Token::EndFunctionParms);
    let overlay = p.name(OVERLAY) as i32;
    let call = |s: Script, param| s.word(11).byte(0).token(Token::VirtualFunction).object(overlay)
        .token(Token::LocalVariable).object(param).token(Token::EndFunctionParms);
    let base = p.function(hud, POST, 0);
    let param = p.property(base, PARAM, Ty::Object, CPF_PARM);
    let target = p.property(base, "Target", Ty::Object, 0);
    let target_weapon = |s: Script| s.token(Token::Context).token(Token::LocalVariable).object(target)
        .word(5).byte(4).token(Token::InstanceVariable).object(equipped);
    let weapon_pass = |next| {
        let s = first_person(Script::new(), next).token(Token::Let).token(Token::LocalVariable).object(target)
            .token(Token::DynamicCast).object(pawn).context_field(owner, view, 4)
            .token(Token::JumpIfNot).word(next).token(Token::LocalVariable).object(target);
        let s = target_weapon(s.token(Token::JumpIfNot).word(next));
        call(target_weapon(s.token(Token::Context)), param)
    };
    let code = weapon_pass(weapon_pass(0).offset() as u16);
    let draw_hud = p.name(DRAW) as i32;
    p.script(base, code.token(Token::VirtualFunction).object(draw_hud)
        .token(Token::LocalVariable).object(param).token(Token::EndFunctionParms).return_void());
    let post = p.override_function(derived, POST, 0, base);
    let param = p.property(post, PARAM, Ty::Object, CPF_PARM);
    let preview_weapon = |s: Script| s.token(Token::DynamicCast).object(mod_weapon).context_field(body, equipped, 4);
    let window_pass = |normal, done| {
        let s = Script::new().token(Token::JumpIfNot).word(normal).token(Token::InstanceVariable).object(blocked)
            .token(Token::JumpIfNot).word(done).token(Token::InstanceVariable).object(body);
        let s = preview_weapon(s.token(Token::JumpIfNot).word(done))
            .token(Token::JumpIfNot).word(done).context_field(owner, preview, 4);
        call(preview_weapon(first_person(s, done).token(Token::Context)), param)
    };
    let done = window_pass(0, 0).offset() as u16;
    let normal = window_pass(0, done).return_void().offset() as u16;
    let foot_pass = |next| {
        let s = window_pass(normal, done).return_void();
        let s = first_person(s, next).token(Token::JumpIfNot).word(next).token(Token::InstanceVariable).object(body)
            .token(Token::JumpIfNot).word(next).context_field(body, my_foot, 4);
        call(s.token(Token::Context).context_field(body, my_foot, 4), param)
    };
    let code = foot_pass(foot_pass(0).offset() as u16);
    p.script(post, code.token(Token::FinalFunction).object(base)
        .token(Token::LocalVariable).object(param).token(Token::EndFunctionParms).return_void());

    load_hud_package(p, "hud-callbacks")
}

#[test]
fn inherited_post_render_reads_the_view_target_after_the_foot_and_shares_the_canvas() {
    let mut vm = hud_fixture();
    let [player, hud, body, other, foot, old, new] = [PLAYER, MOD_HUD, PAWN, PAWN, FOOT, MOD_WEAPON, WEAPON].map(|name| {
        let class = vm.find_class(ENGINE, name).unwrap();
        vm.new_object(class, None)
    });
    let material = vm.find_class(ENGINE, MATERIAL).unwrap();
    let names = ["Kick", "Original", "Switched", "Display"];
    let [kick, original, switched, display] = names;
    for (receiver, name) in [foot, old, new, hud].into_iter().zip(names) {
        let marker = vm.new_object(material, Some(name));
        assert!(vm.store.set(receiver, MARKER, Value::Object(Some(marker))));
    }
    for (receiver, field, object) in [(hud, OWNER, player), (foot, OWNER, player), (hud, BODY, body)] {
        assert!(vm.store.set(receiver, field, Value::Object(Some(object))));
    }
    assert!(vm.store.set(player, PlayerController::myHUD, Value::Object(Some(hud))));
    assert!(vm.store.set(player, PlayerController::ShowFlags, Value::Int(VISIBLE)));
    enum View { First, Behind, Window, Preview, RearPreview, InvalidPreview }
    use View::{Behind, First, InvalidPreview, Preview, RearPreview, Window};
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (view, item, replacement, weapon, expected) in [
            (First, Some(foot), other, Some(new), vec![kick, switched, display]),
            (First, None, other, Some(new), vec![original, display]),
            (First, Some(foot), other, None, vec![kick, display]),
            (First, Some(foot), player, Some(new), vec![kick, display]),
            (Behind, Some(foot), other, Some(new), vec![display]),
            (Window, Some(foot), other, Some(new), vec![]),
            (Preview, Some(foot), other, Some(new), vec![original]),
            (RearPreview, Some(foot), other, Some(new), vec![]),
            (InvalidPreview, Some(foot), other, Some(new), vec![]),
        ] {
            let window = !matches!(view, First | Behind);
            let initial = if window { other } else { body };
            let equipped = if matches!(view, InvalidPreview) { new } else { old };
            assert!(vm.store.set(player, PlayerController::ViewTarget, Value::Object(Some(initial))));
            assert!(vm.store.set(player, PlayerController::bBehindView, Value::Bool(matches!(view, Behind | RearPreview))));
            assert!(vm.store.set(player, PREVIEW, Value::Bool(window && !matches!(view, Window))));
            assert!(vm.store.set(hud, BLOCKED, Value::Bool(window)));
            assert!(vm.store.set(foot, REPLACEMENT, Value::Object(Some(replacement))));
            assert!(vm.store.set(body, MY_FOOT, Value::Object(item)));
            assert!(vm.store.set(body, Pawn::Weapon, Value::Object(Some(equipped))));
            assert!(vm.store.set(other, Pawn::Weapon, Value::Object(weapon)));
            let items = vm.render_hud(player, 640.0, 480.0).unwrap();
            let kicked = expected.contains(&kick);
            let target = if kicked { replacement } else { initial };
            assert_eq!(vm.store.read_or(player, PlayerController::ViewTarget, None), Some(target));
            assert_eq!(items.len(), expected.len(), "{items:?} expected {expected:?}");
            for (index, (item, name)) in items.iter().zip(expected).enumerate() {
                let CanvasItem::Tile { material, position, style, .. } = item else { panic!("{item:?}") };
                assert_eq!(material.as_ref(), format!("Transient.{name}"));
                assert_eq!(*position, [8.0 * index as f32, 0.0]);
                assert_eq!(*style, if kicked && index > 0 { 3 } else { 1 });
            }
            let canvas = vm.media.canvas.object.unwrap();
            assert_eq!(vm.store.read_or(canvas, Canvas::CurX, -1.0), 8.0 * items.len() as f32);
        }
    }
}

#[test]
fn post_render_uses_the_hud_left_by_world_space_overlays() {
    const WORLD: &str = "SawWorld";
    const SCREEN: &str = "SawScreen";
    let mut p = PackageBuilder::new(ENGINE);
    p.class(CANVAS, None);
    let player = p.class(PLAYER, None);
    p.property(player, FLAGS, Ty::Int, 0);
    let current = p.property(player, CURRENT, Ty::Object, 0);
    let hud = p.class(HUD, None);
    let owner = p.property(hud, OWNER, Ty::Object, 0);
    let replacement = p.property(hud, REPLACEMENT, Ty::Object, 0);
    let world = p.int_property(hud, WORLD, 0);
    let screen = p.int_property(hud, SCREEN, 0);
    let record = |field| Script::new().token(Token::Let).token(Token::InstanceVariable).object(field).token(Token::IntOne);
    let overlays = p.function(hud, WORLD_OVERLAYS, 0);
    p.script(overlays, record(world).token(Token::Let).context_field(owner, current, 4)
        .token(Token::InstanceVariable).object(replacement).return_void());
    let post = p.function(hud, POST, 0);
    p.property(post, PARAM, Ty::Object, CPF_PARM);
    p.script(post, record(screen).return_void());
    let mut vm = load_hud_package(p, "hud-replacement");
    let [player_class, hud_class] = [PLAYER, HUD].map(|name| vm.find_class(ENGINE, name).unwrap());
    let player = vm.new_object(player_class, None);
    assert!(vm.store.set(player, PlayerController::ShowFlags, Value::Int(VISIBLE)));
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for replacement in [Some(vm.new_object(hud_class, None)), None] {
            let original = vm.new_object(hud_class, None);
            assert!(vm.store.set(player, PlayerController::myHUD, Value::Object(Some(original))));
            assert!(vm.store.set(original, OWNER, Value::Object(Some(player))));
            assert!(vm.store.set(original, REPLACEMENT, Value::Object(replacement)));
            vm.render_hud(player, 640.0, 480.0).unwrap();
            assert_eq!(vm.store.read_or(player, PlayerController::myHUD, None), replacement);
            assert_eq!(vm.store.read_or(original, WORLD, -1), 1);
            assert_eq!(vm.store.read_or(original, SCREEN, -1), 0);
            if let Some(new) = replacement {
                assert_eq!(vm.store.read_or(new, WORLD, -1), 0);
                assert_eq!(vm.store.read_or(new, SCREEN, -1), 1);
            }
        }
    }
}

#[test]
fn post_render_follows_the_viewport_actor_after_an_overlay_switch() {
    const VIEW: &str = "Viewport";
    const SEEN: &str = "Seen";
    let mut p = PackageBuilder::new(ENGINE);
    p.class(CANVAS, None);
    let pc = p.class(PLAYER, None);
    p.property(pc, FLAGS, Ty::Int, 0);
    p.property(pc, CURRENT, Ty::Object, 0);
    let viewport = p.class(VIEW, None);
    let actor = p.property(viewport, "Actor", Ty::Object, 0);
    let hud = p.class(HUD, None);
    let source = p.property(hud, VIEW, Ty::Object, 0);
    let target = p.property(hud, REPLACEMENT, Ty::Object, 0);
    let seen = p.int_property(hud, SEEN, 0);
    let world = p.function(hud, WORLD_OVERLAYS, 0);
    p.script(world, Script::new().token(Token::Let).context_field(source, actor, 4)
        .token(Token::InstanceVariable).object(target).return_void());
    let post = p.function(hud, POST, 0);
    p.property(post, PARAM, Ty::Object, CPF_PARM);
    p.script(post, Script::new().set_instance_int(seen, 1).return_void());
    let mut vm = load_hud_package(p, "viewport-hud");
    let [view, old, new, first, second] = [VIEW, PLAYER, PLAYER, HUD, HUD].map(|name| {
        let class = vm.find_class(ENGINE, name).unwrap();
        vm.new_object(class, None)
    });
    vm.host.client.viewport = Some(view);
    for (pc, hud) in [(old, first), (new, second)] {
        vm.store.set(pc, PlayerController::myHUD, Value::Object(Some(hud)));
        vm.store.set(pc, PlayerController::ShowFlags, Value::Int(VISIBLE));
    }
    vm.store.set(first, VIEW, Value::Object(Some(view)));
    for replacement in [Some(new), None] {
        vm.store.set(view, crate::classes::Player::Actor, Value::Object(Some(old)));
        vm.store.set(first, REPLACEMENT, Value::Object(replacement));
        vm.store.set(second, SEEN, Value::Int(0));
        vm.render_hud(old, 640.0, 480.0).unwrap();
        assert_eq!(vm.store.read_or(first, SEEN, -1), 0);
        assert_eq!(vm.store.read_or(second, SEEN, -1), i32::from(replacement.is_some()));
    }
}
