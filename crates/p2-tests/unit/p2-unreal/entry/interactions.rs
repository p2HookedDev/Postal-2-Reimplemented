use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_OUT_PARM, CPF_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use crate::classes::{InteractionMaster, LevelInfo, Player};
use crate::{ObjectId, Value::{Array, Bool, Float, Object}, Vm};

const PACKAGE: &str = "Fixture";
const LEVEL: &str = "LevelInfo";
const MASTER: &str = "InteractionMaster";
const VIEWPORT: &str = "Player";
const SCREEN: &str = "Interaction";
const ACTIVE: &str = "bRequiresTick";
const AGAIN: &str = "Again";
const ELAPSED: &str = "Elapsed";
const LAST: &str = "LastDelta";
const DELTA: &str = "DeltaTime";
const OWNER: &str = "Owner";
const REPLACEMENT: &str = "Replacement";

struct Scene {
    vm: Vm<Arc<Loader>>,
    main: ObjectId,
    viewport: ObjectId,
    global: ObjectId,
    local: ObjectId,
}

fn scene(tag: &str) -> Scene {
    let mut p = PackageBuilder::new(PACKAGE);
    let level = p.class(LEVEL, None);
    for field in ["TimeDilation", "TimeSeconds", "TimeSecondsAlways"] {
        p.property(level, field, Ty::Float, 0);
    }
    p.property(level, "Pauser", Ty::Object, 0);
    let player = p.class(VIEWPORT, None);
    let locals = p.array_property(player, "LocalInteractions", Ty::Object, 0);
    let screen = p.class(SCREEN, None);
    let active = p.property(screen, ACTIVE, Ty::Bool, 0);
    let again = p.property(screen, AGAIN, Ty::Bool, 0);
    let last = p.property(screen, LAST, Ty::Float, 0);
    let elapsed = p.property(screen, ELAPSED, Ty::Float, 0);
    let owner = p.property(screen, OWNER, Ty::Object, 0);
    let replacement = p.array_property(screen, REPLACEMENT, Ty::Object, 0);
    let add = p.native_function(screen, "AddEqual_FloatFloat", 184);
    p.property(add, "A", Ty::Float, CPF_PARM | CPF_OUT_PARM);
    p.property(add, "B", Ty::Float, CPF_PARM);
    let tick = p.function(screen, "Tick", 0);
    let dt = p.property(tick, DELTA, Ty::Float, CPF_PARM);
    let body = |end| Script::new().token(Token::JumpIfNot).word(end).token(Token::InstanceVariable).object(active)
        .native(184).token(Token::InstanceVariable).object(elapsed).token(Token::LocalVariable).object(dt).token(Token::EndFunctionParms)
        .token(Token::Let).token(Token::InstanceVariable).object(last).token(Token::LocalVariable).object(dt)
        .token(Token::LetBool).token(Token::InstanceVariable).object(active).token(Token::InstanceVariable).object(again)
        .token(Token::JumpIfNot).word(end).token(Token::InstanceVariable).object(owner)
        .token(Token::Let).context_field(owner, locals, 12).token(Token::InstanceVariable).object(replacement);
    p.script(tick, body(body(0).offset() as u16).return_void());
    let master = p.class(MASTER, None);
    p.array_property(master, "GlobalInteractions", Ty::Object, 0);
    let event = p.function(master, "Process_Tick", FUNC_EVENT);
    let list = p.array_property(event, "InteractionArray", Ty::Object, CPF_PARM);
    let dt = p.property(event, DELTA, Ty::Float, CPF_PARM);
    p.script(event, Script::new().token(Token::Context).token(Token::DynArrayElement).token(Token::IntZero)
        .token(Token::LocalVariable).object(list).word(11).byte(0).token(Token::FinalFunction).object(tick)
        .token(Token::LocalVariable).object(dt).token(Token::EndFunctionParms).return_void());
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [main, master, viewport, global, local] = [LEVEL, MASTER, VIEWPORT, SCREEN, SCREEN].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    vm.level = Some(main);
    vm.host.client.master = Some(master);
    vm.host.client.viewport = Some(viewport);
    assert!(vm.store.set(main, LevelInfo::TimeDilation, Float(1.0)));
    assert!(vm.store.set(master, InteractionMaster::GlobalInteractions, Array(vec![Object(Some(global))])));
    assert!(vm.store.set(viewport, Player::LocalInteractions, Array(vec![Object(Some(local))])));
    for item in [global, local] {
        assert!(vm.store.set(item, ACTIVE, Bool(true)));
        assert!(vm.store.set(item, AGAIN, Bool(true)));
    }
    Scene { vm, main, viewport, global, local }
}

#[test]
fn each_distinct_level_supplies_its_own_interval_even_when_the_game_is_paused() {
    let Scene { mut vm, main, global, local, .. } = scene("entry-intervals");
    let class = vm.find_class(PACKAGE, LEVEL).unwrap();
    let entry = vm.new_object(class, None);
    vm.entry.level = Some(entry);
    vm.store.set(entry, LevelInfo::TimeDilation, Float(2.0));
    vm.store.set(main, LevelInfo::TimeDilation, Float(0.5));
    vm.store.set(main, LevelInfo::Pauser, Object(Some(main)));
    vm.store.set(global, AGAIN, Bool(false));
    assert!(vm.tick_level(0.125).is_empty());
    assert_eq!(vm.store.get(global, ELAPSED), Some(Float(0.0625)));
    assert_eq!(vm.store.get(local, LAST), Some(Float(0.25)));
    assert_eq!(vm.store.get(local, ELAPSED), Some(Float(0.3125)));
    assert_eq!(vm.store.get(main, LevelInfo::TimeSeconds), Some(Float(0.0)));
    assert_eq!(vm.store.get(main, LevelInfo::TimeSecondsAlways), Some(Float(0.0625)));
    assert_eq!(vm.store.get(entry, LevelInfo::TimeSeconds), Some(Float(0.25)));
    assert_eq!(vm.level(), Some(main));
    assert_eq!(vm.entry_level(), Some(entry));
}

#[test]
fn callback_intervals_are_clamped_independently_of_the_two_level_clocks() {
    let Scene { mut vm, main, global, local, .. } = scene("entry-clamp");
    let class = vm.find_class(PACKAGE, LEVEL).unwrap();
    let entry = vm.new_object(class, None);
    vm.entry.level = Some(entry);
    vm.store.set(entry, LevelInfo::TimeDilation, Float(0.0));
    vm.store.set(entry, LevelInfo::Pauser, Object(Some(entry)));
    vm.store.set(main, LevelInfo::TimeDilation, Float(3.0));
    assert!(vm.tick_level(0.25).is_empty());
    for interaction in [global, local] {
        assert_eq!(vm.store.get(interaction, LAST), Some(Float(0.0005)));
        assert_eq!(vm.store.get(interaction, ELAPSED), Some(Float(0.4 + 0.0005)));
    }
    assert_eq!(vm.store.get(main, LevelInfo::TimeSeconds), Some(Float(0.75)));
    assert_eq!(vm.store.get(entry, LevelInfo::TimeSecondsAlways), Some(Float(0.0)));
}

#[test]
fn a_continuous_interaction_gets_one_pass_per_level_at_each_rate() {
    let Scene { mut vm, main, global, local, .. } = scene("entry-pulse");
    let class = vm.find_class(PACKAGE, LEVEL).unwrap();
    let entry = vm.new_object(class, None);
    vm.store.set(entry, LevelInfo::TimeDilation, Float(1.0));
    for (other, expected) in [(None, 1.0), (Some(entry), 2.0), (Some(main), 1.0)] {
        vm.entry.level = other;
        for hz in [30, 60, 120, 240] {
            for item in [global, local] {
                vm.store.set(item, ELAPSED, Float(0.0));
            }
            for _ in 0..hz {
                assert!(vm.tick_level(1.0 / hz as f32).is_empty());
            }
            for item in [global, local] {
                let elapsed = vm.store.read_or(item, ELAPSED, 0.0_f32);
                assert!((elapsed - expected).abs() < 0.00002, "{hz} Hz, {other:?}, {elapsed}");
            }
        }
    }
}

#[test]
fn global_tick_can_replace_the_local_list_before_the_viewport_pass() {
    let Scene { mut vm, viewport, global, local, .. } = scene("entry-lists");
    vm.store.set(global, OWNER, Object(Some(viewport)));
    vm.store.set(global, REPLACEMENT, Array(vec![Object(Some(global))]));
    assert!(vm.tick_level(0.125).is_empty());
    assert_eq!(vm.store.get(local, ELAPSED), Some(Float(0.0)));
    assert_eq!(vm.store.get(global, ELAPSED), Some(Float(0.25)));
}
