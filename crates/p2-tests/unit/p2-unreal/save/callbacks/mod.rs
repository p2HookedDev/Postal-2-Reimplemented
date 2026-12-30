use super::*;
use p2_package::Loader;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use std::sync::Arc;
use Value::{Int, Object};

const PACKAGE: &str = "Fixture";
const LEVEL: &str = "LevelInfo";
const ACTOR: &str = "Actor";
const CHILD: &str = "Child";
const PHASE: &str = "Phase";
const BEFORE: &str = "PreSaveGame";
const AFTER: &str = "PostSaveGame";
const LOADED: &str = "PostLoadGame";

pub(crate) fn save_fixture(p: PackageBuilder, tag: &str) -> Vm<Arc<Loader>> {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let map = loader.loaded_id(PACKAGE).unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    vm.load_level(map).unwrap();
    assert!(vm.level().is_some());
    vm
}

pub(crate) fn saved_copy(vm: &mut Vm<Arc<Loader>>, setup: impl FnOnce(&mut Vm<Arc<Loader>>)) -> Vm<Arc<Loader>> {
    assert!(vm.save_game(3).unwrap());
    let Some(HostCommand::SaveGame { slot: 3, save }) = vm.host.commands.pop() else { panic!() };
    let decoded = SaveGame::decode(&save.encode().unwrap()).unwrap();
    let mut restored = Vm::new(vm.loader.clone());
    restored.intern("LoadOnly");
    setup(&mut restored);
    let map = restored.loader.loaded_id(PACKAGE).unwrap();
    restored.restore(map, &decoded).unwrap();
    restored
}

#[test]
fn actors_spawned_in_save_events_join_the_current_pass() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let level = p.class(LEVEL, Some(actor));
    p.object(level, "MapLevel");
    let child = p.class(CHILD, Some(actor));
    let phase = p.int_property(child, PHASE, 0);
    let spawn = p.native_function(actor, "Spawn", 278);
    p.property(spawn, "SpawnClass", Ty::Object, CPF_PARM);
    p.property(spawn, "ReturnValue", Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    for (event, marker) in [(BEFORE, 1), (AFTER, 2), (LOADED, 3), ("PreLoadGame", 4)] {
        let field = p.property(level, &format!("From{event}"), Ty::Object, 0);
        let create = p.function(level, event, FUNC_EVENT);
        p.script(create, Script::new().token(Token::Let).token(Token::InstanceVariable).object(field)
            .byte(0x61).byte(22).token(Token::ObjectConst).object(child).token(Token::EndFunctionParms).return_void());
        let mark = p.function(child, event, FUNC_EVENT);
        p.script(mark, Script::new().set_instance_int(phase, marker).return_void());
    }
    let mut vm = save_fixture(p, "save-live-actors");
    let mut restored = saved_copy(&mut vm, |_| {});
    let level = restored.level().unwrap();
    let Some(Object(Some(saved))) = restored.store.get(level, "FromPreSaveGame") else { panic!() };
    assert_eq!(restored.store.get(saved, PHASE), Some(Int(1)));
    assert_eq!(restored.store.get(level, "FromPostSaveGame"), Some(Object(None)));
    assert!(restored.finish_load().is_empty());
    let Some(Object(Some(loaded))) = restored.store.get(level, "FromPostLoadGame") else { panic!() };
    assert_eq!(restored.store.get(loaded, PHASE), Some(Int(3)));
    restored.each_live_actor(crate::states::Event::PreLoadGame).unwrap();
    let Some(Object(Some(leaving))) = restored.store.get(level, "FromPreLoadGame") else { panic!() };
    assert_eq!(restored.store.get(leaving, PHASE), Some(Int(4)));
    for event in [BEFORE, AFTER] {
        let field = format!("From{event}");
        let Some(Object(Some(id))) = vm.store.get(vm.level().unwrap(), field.as_str()) else { panic!() };
        assert_eq!(vm.store.get(id, PHASE), Some(Int(2)));
    }
}

#[test]
fn restore_resumes_an_inherited_sleep_and_dispatches_to_the_child_state() {
    const WAITING: &str = "Waiting";
    const TARGET: &str = "Target";
    const START: &str = "StartHere";
    const SCRATCH: &str = "Scratch";
    const TIMER: &str = "Timer";
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let level = p.class(LEVEL, Some(actor));
    p.object(level, "SavedLevel");
    let sleeper = p.class(CHILD, Some(actor));
    p.property(level, TARGET, Ty::Object, 0);
    let phase = p.int_property(sleeper, PHASE, 0);
    p.int_property(sleeper, SCRATCH, CPF_TRANSIENT);
    let sleep = p.native_function(actor, "Sleep", 256);
    p.property(sleep, "Seconds", Ty::Float, CPF_PARM);
    let base = p.state(sleeper, "Base");
    let child = p.derived_state(sleeper, WAITING, base);
    let start = p.name(START);
    let code = Script::new().set_instance_int(phase, 9).token(Token::Stop);
    let label = code.offset();
    let code = code.byte(0x61).byte(0).token(Token::FloatConst).int(1.0_f32.to_bits() as i32).token(Token::EndFunctionParms);
    p.script(base, code.set_instance_int(phase, 3).token(Token::Stop).label_table(&[(start, label)]));
    let timer = crate::states::probe_bit(TIMER).unwrap();
    p.probe(child, timer);
    for (owner, event, value) in [(sleeper, LOADED, 8), (child, LOADED, 2), (child, TIMER, 7)] {
        let f = p.function(owner, event, FUNC_EVENT);
        p.script(f, Script::new().set_instance_int(phase, value).return_void());
    }
    let mut vm = save_fixture(p, "save-inherited-sleep");
    let class = vm.find_class(PACKAGE, CHILD).unwrap();
    let id = vm.new_object(class, None);
    let level = vm.level().unwrap();
    assert!(vm.store.set(level, TARGET, Object(Some(id))));
    assert!(vm.store.set(id, SCRATCH, Int(17)));
    vm.init_execution(id);
    let state = vm.intern(WAITING);
    let label = vm.intern(START);
    vm.goto_state(id, state, label).unwrap();
    vm.tick(id, 0.125).unwrap();
    vm.tick(id, 0.25).unwrap();
    vm.script.states.set_probes_disabled(id, 1 << timer);
    let mut restored = saved_copy(&mut vm, |loading| {
        let class = loading.find_class(PACKAGE, CHILD).unwrap();
        let index = loading.store.property_index(class, SCRATCH).unwrap();
        let field = loading.store.memory.get(loading.store.class(class).mem).fields[index];
        loading.store.memory.write_field(&field, &mut loading.store.classes[class.0 as usize].defaults, Int(13));
    });
    let level = restored.level().unwrap();
    let Some(Object(Some(id))) = restored.store.get(level, TARGET) else { panic!() };
    assert_eq!(restored.store.get(id, SCRATCH), Some(Int(13)));
    assert_eq!(restored.store.name(restored.state_name(id)), WAITING);
    let frame = restored.script.states.of(id).unwrap();
    assert_ne!(frame.state, frame.code_state);
    assert_eq!(frame.latent, Latent::Sleep(0.75));
    assert_eq!(restored.store.get(id, PHASE), Some(Int(0)));
    assert!(restored.finish_load().is_empty());
    assert_eq!(restored.store.get(id, PHASE), Some(Int(2)));
    restored.event(id, crate::states::Event::Timer, []).unwrap();
    restored.tick(id, 0.5).unwrap();
    assert_eq!(restored.store.get(id, PHASE), Some(Int(2)));
    restored.tick(id, 0.25).unwrap();
    assert_eq!(restored.store.get(id, PHASE), Some(Int(3)));
    assert_eq!(restored.script.states.of(id).unwrap().code, None);
}

mod collision;
mod waits;
