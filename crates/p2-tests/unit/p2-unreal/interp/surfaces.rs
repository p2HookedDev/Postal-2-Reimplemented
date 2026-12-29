use super::*;
use crate::FunctionProfiling::{Off, On};
use crate::classes::{Actor, Controller, LevelInfo};
use PropertyType as Ty;

const LEVEL: &str = "LevelInfo";
const PLAYER: &str = "PlayerController";
const CONTROLLER: &str = "Controller";
const WALKER: &str = "Walker";
const MOD: &str = "ModWalker";
const SURFACE: &str = "SurfaceType";
const UPDATE: &str = "UpdateSurfaceType";
const PLAY: &str = "PlayFootstep";
const ENABLED: &str = "bDoFootsteps";
const STARTED: &str = "bPlayingFootstepSound";
const RULES: &str = "Steps";
const SPEED: &str = "GroundSpeed";
const HEARD: &str = "Heard";
const MATERIAL: &str = "Material";
const SOUND: &str = "Sound";
const ATTENUATE: &str = "Attenuate";
const PAUSE: &str = "bAllowPause";
const PRIORITY: &str = "bMaxPriority";
const OPTIONAL: u32 = CPF_PARM | CPF_OPTIONAL_PARM;

fn guarded(code: Script, block: impl Fn(Script, u16) -> Script) -> Script {
    let end = code.offset() + block(Script::new(), 0).offset();
    let code = block(code, end as u16);
    assert_eq!(code.offset(), end);
    code
}

fn surface_query(p: &mut PackageBuilder, actor: i32, body: i32, level: i32, vec: Ty, surface: i32) -> i32 {
    let base = p.property(actor, "Base", Ty::Object, 0);
    let equal = p.native_function(actor, "EqualEqual_ObjectObject", 114);
    for arg in ["A", "B"] {
        p.property(equal, arg, Ty::Object, CPF_PARM);
    }
    let trace = p.native_function(actor, "Trace", 277);
    for name in ["HitLocation", "HitNormal"] {
        p.property(trace, name, vec, CPF_PARM | CPF_OUT_PARM);
    }
    p.property(trace, "End", vec, CPF_PARM);
    p.property(trace, "Start", vec, OPTIONAL);
    p.property(trace, "bTraceActors", Ty::Bool, OPTIONAL);
    p.property(trace, "Extent", vec, OPTIONAL);
    p.property(trace, MATERIAL, Ty::Object, OPTIONAL | CPF_OUT_PARM);
    p.property(trace, "ReturnValue", Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    let update = p.function(body, UPDATE, 0);
    let [point, normal] = ["Point", "Normal"].map(|name| p.property(update, name, vec, 0));
    let [hit, material] = ["Hit", "OutMaterial"].map(|name| p.property(update, name, Ty::Object, 0));
    let material_class = p.class(MATERIAL, None);
    let material_surface = p.property(material_class, SURFACE, Ty::Byte, 0);
    let base_surface = |s: Script| {
        s.token(Token::Context).token(Token::InstanceVariable).object(base).word(5).byte(1)
            .token(Token::InstanceVariable).object(surface)
    };
    let code = guarded(Script::new(), |s, next| {
        let s = s.token(Token::JumpIfNot).word(next).token(Token::InstanceVariable).object(base)
            .token(Token::JumpIfNot).word(next).byte(114).token(Token::DynamicCast).object(level)
            .token(Token::InstanceVariable).object(base).token(Token::NoObject).token(Token::EndFunctionParms);
        let s = base_surface(s.token(Token::JumpIfNot).word(next));
        base_surface(s.token(Token::Let).token(Token::InstanceVariable).object(surface))
            .token(Token::Return).token(Token::Nothing)
    });
    let mut code = code.token(Token::Let).token(Token::LocalVariable).object(hit).byte(0x61).byte(0x15)
        .token(Token::LocalVariable).object(point).token(Token::LocalVariable).object(normal)
        .token(Token::VectorConst).int(0).int(0).int((-20_f32).to_bits() as i32)
        .token(Token::VectorConst).int(0).int(0).int(20_f32.to_bits() as i32)
        .token(Token::Nothing).token(Token::Nothing).token(Token::LocalVariable).object(material).token(Token::EndFunctionParms);
    for (receiver, field) in [(material, material_surface), (hit, surface)] {
        code = guarded(code, |s, next| s.token(Token::JumpIfNot).word(next).token(Token::LocalVariable).object(receiver)
            .token(Token::Let).token(Token::InstanceVariable).object(surface)
            .token(Token::Context).token(Token::LocalVariable).object(receiver).word(5).byte(1)
            .token(Token::InstanceVariable).object(field).token(Token::Return).token(Token::Nothing));
    }
    p.script(update, code.token(Token::Return).token(Token::Nothing));
    update
}

fn sound_recorder(p: &mut PackageBuilder, actor: i32, player: i32, vec: Ty) {
    let play = p.native_function(actor, "PlaySound", 264);
    p.property(play, SOUND, Ty::Object, CPF_PARM);
    for (name, ty) in [("Slot", Ty::Byte), ("Volume", Ty::Float), ("bNoOverride", Ty::Bool), ("Radius", Ty::Float),
        ("Pitch", Ty::Float), (ATTENUATE, Ty::Bool), (PAUSE, Ty::Bool), (PRIORITY, Ty::Bool)] {
        p.property(play, name, ty, OPTIONAL);
    }
    let heard = p.property(player, HEARD, Ty::Object, 0);
    let receive = p.function(player, "ClientHearSound", p2_script::flags::FUNC_EVENT);
    p.property(receive, "Source", Ty::Object, CPF_PARM);
    p.property(receive, "Id", Ty::Int, CPF_PARM);
    let sound = p.property(receive, "S", Ty::Object, CPF_PARM);
    for name in ["SoundLocation", "Parameters"] {
        p.property(receive, name, vec, CPF_PARM);
    }
    for name in [ATTENUATE, PAUSE] {
        p.property(receive, name, Ty::Bool, CPF_PARM);
    }
    let priority = p.property(receive, PRIORITY, Ty::Bool, CPF_PARM);
    let code = guarded(Script::new(), |s, next| s.token(Token::JumpIfNot).word(next).token(Token::LocalVariable).object(priority)
        .token(Token::Let).token(Token::InstanceVariable).object(heard).token(Token::LocalVariable).object(sound));
    p.script(receive, code.token(Token::Return).token(Token::Nothing));
}

fn step_package() -> PackageBuilder {
    let (mut p, actor, body, vec) = engine::trace_package();
    p.array_property(actor, "Skins", Ty::Object, 0);
    let level = p.class(LEVEL, Some(actor));
    p.property(level, "ControllerList", Ty::Object, 0);
    let controller = p.class(CONTROLLER, Some(actor));
    p.property(controller, "bIsPlayer", Ty::Bool, 0);
    let player = p.class(PLAYER, Some(controller));
    sound_recorder(&mut p, actor, player, vec);
    let surface = p.property(actor, SURFACE, Ty::Byte, 0);
    let update = surface_query(&mut p, actor, body, level, vec, surface);
    let update_name = p.name(UPDATE) as i32;
    let driver = p.property(body, CONTROLLER, Ty::Object, 0);
    let enabled = p.property(body, ENABLED, Ty::Bool, 0);
    let speed = p.property(body, SPEED, Ty::Float, 0);
    let row = p.struct_type("Step");
    let sound = p.property(row, "Clip", Ty::Object, 0);
    let pace = p.property(row, "Pace", Ty::Float, 0);
    let rules = p.array_property(body, RULES, Ty::Struct(row), 0);
    let field = |s: Script, member| s.token(Token::StructMember).object(member).token(Token::DynArrayElement)
        .token(Token::PrimitiveCast).byte(0x3a).token(Token::InstanceVariable).object(surface)
        .token(Token::InstanceVariable).object(rules);
    let play = p.function(body, PLAY, 0);
    let code = guarded(Script::new(), |s, next| {
        let s = s.token(Token::JumpIfNot).word(next).token(Token::InstanceVariable).object(enabled)
            .token(Token::JumpIfNot).word(next).token(Token::DynamicCast).object(player).token(Token::InstanceVariable).object(driver)
            .token(Token::VirtualFunction).object(update_name).token(Token::EndFunctionParms);
        let s = field(s.token(Token::Let).token(Token::InstanceVariable).object(speed), pace);
        let s = field(s.token(Token::JumpIfNot).word(next), sound);
        field(s.byte(0x61).byte(8), sound).token(Token::ByteConst).byte(3)
            .token(Token::FloatConst).int(0.75_f32.to_bits() as i32).token(Token::Nothing)
            .token(Token::FloatConst).int(64_f32.to_bits() as i32).token(Token::FloatConst).int(1_f32.to_bits() as i32)
            .token(Token::Nothing).token(Token::Nothing).token(Token::True).token(Token::EndFunctionParms)
    });
    p.script(play, code.token(Token::Return).token(Token::Nothing));
    let walker = p.class(WALKER, Some(body));
    let started = p.property(walker, STARTED, Ty::Bool, 0);
    let wrapper = p.override_function(walker, PLAY, 0, play);
    p.script(wrapper, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(started).token(Token::True)
        .token(Token::FinalFunction).object(play).token(Token::EndFunctionParms).token(Token::Return).token(Token::Nothing));
    let child = p.class(MOD, Some(walker));
    let custom = p.override_function(child, UPDATE, 0, update);
    p.script(custom, Script::new().token(Token::Let).token(Token::InstanceVariable).object(surface)
        .token(Token::ByteConst).byte(3).token(Token::Return).token(Token::Nothing));
    p
}

#[test]
fn footstep_super_call_respects_the_player_gate_live_floor_and_virtual_surface_override() {
    let (mut vm, body, base) = fixture(step_package(), "surface-steps");
    let [info, player, bot, walker, child, skin] = [LEVEL, PLAYER, CONTROLLER, WALKER, MOD, MATERIAL].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    vm.level = Some(info);
    assert!(vm.store.set(info, LevelInfo::ControllerList, Object(Some(player))));
    assert!(vm.store.set(player, Controller::bIsPlayer, Bool(true)));
    let floor = engine::trace_target(&mut vm, body);
    assert!(vm.store.set(floor, Actor::Location, vector(0.0, 0.0, 0.0)));
    assert!(vm.store.set(floor, Actor::SurfaceType, Byte(2)));
    assert!(vm.store.set(info, Actor::SurfaceType, Byte(1)));
    assert!(vm.store.set(skin, crate::classes::Material::SurfaceType, Byte(3)));
    assert!(vm.store.set(floor, Actor::Skins, Value::Array(vec![Object(Some(skin))])));
    let [first, second, custom] = ["Fixture.BaseStep", "Fixture.FloorStep", "Fixture.CustomStep"].map(|path| vm.stub(path, SOUND));
    let clips = [None, Some(first), Some(second), Some(custom), None];
    let speeds = [100.0, 80.0, 110.0, 200.0, 50.0];
    let rules = Value::Array(clips.into_iter().zip(speeds).map(|(clip, speed)| Value::Struct(vec![Object(clip), Float(speed)])).collect());
    vm.diagnostics.count_work = true;
    for mode in [Off, On] {
        vm.profile_functions(mode);
        vm.world = Default::default();
        for (actor, enabled, driver, on, kind, collide, expected, traces) in [
            (walker, false, Some(player), Some(base), 1, true, None, 0),
            (walker, true, None, None, 0, true, None, 0),
            (walker, true, Some(bot), None, 0, true, None, 0),
            (walker, true, Some(player), Some(base), 1, true, Some(1), 0),
            (walker, true, Some(player), Some(base), 0, true, Some(2), 1),
            (walker, true, Some(player), Some(info), 0, true, Some(2), 1),
            (walker, true, Some(player), None, 0, false, Some(1), 1),
            (walker, true, Some(player), Some(base), 4, true, Some(4), 0),
            (child, true, Some(player), Some(base), 1, true, Some(3), 0),
        ] {
            assert!(vm.store.set(actor, RULES, rules.clone()));
            assert!(vm.store.set(actor, ENABLED, Bool(enabled)));
            assert!(vm.store.set(actor, CONTROLLER, Object(driver)));
            assert!(vm.store.set(actor, Actor::Base, Object(on)));
            assert!(vm.store.set(actor, Actor::bCollideActors, Bool(collide)));
            assert!(vm.store.set(base, Actor::SurfaceType, Byte(kind)));
            assert!(vm.store.set(actor, Actor::SurfaceType, Byte(1)));
            assert!(vm.store.set(actor, SPEED, Float(0.0)));
            assert!(vm.store.set(actor, STARTED, Bool(false)));
            assert!(vm.store.set(player, HEARD, Object(None)));
            vm.event(actor, PLAY, []).unwrap();
            assert!(vm.take_work_counts().contains(&("trace", traces)));
            assert_eq!(vm.store.get(actor, STARTED), Some(Bool(true)));
            assert_eq!(vm.store.get(actor, Actor::SurfaceType), Some(Byte(expected.unwrap_or(1))));
            assert_eq!(vm.store.get(actor, SPEED), Some(Float(expected.map_or(0.0, |i| speeds[usize::from(i)]))));
            assert_eq!(vm.store.get(player, HEARD), Some(Object(expected.and_then(|i| clips[usize::from(i)]))));
        }
        vm.world.set_test_mesh(floor, [[[-8.0, -8.0, 14.0], [8.0, -8.0, 14.0], [0.0, 8.0, 14.0]]], [0]);
        assert!(vm.store.set(walker, RULES, rules.clone()));
        assert!(vm.store.set(walker, ENABLED, Bool(true)));
        assert!(vm.store.set(walker, CONTROLLER, Object(Some(player))));
        assert!(vm.store.set(walker, Actor::SurfaceType, Byte(1)));
        assert!(vm.store.set(walker, Actor::Base, Object(None)));
        assert!(vm.store.set(player, HEARD, Object(None)));
        vm.event(walker, PLAY, []).unwrap();
        assert!(vm.take_work_counts().contains(&("trace", 1)));
        assert_eq!(vm.store.get(walker, Actor::SurfaceType), Some(Byte(3)));
        assert_eq!(vm.store.get(walker, SPEED), Some(Float(speeds[3])));
        assert_eq!(vm.store.get(player, HEARD), Some(Object(Some(custom))));
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
