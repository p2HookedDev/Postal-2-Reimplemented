use super::*;
use std::sync::Arc;
use p2_package::Loader;
use p2_script::flags::{CPF_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use crate::classes::{MatAction, PlayerController, SceneManager, SubtitleManager};
use crate::FunctionProfiling;
use Value::{Array, Bool, Float, Int, Object, Str, Struct};

const PACKAGE: &str = "Fixture";
const ACTOR: &str = "Actor";
const SCENE: &str = "SceneManager";
const ACTION: &str = "MatAction";
const TOTAL: &str = "GetTotalSceneTime";
const PROJECTOR: &str = "Projector";
const ATTACH: &str = "AttachProjector";
const DETACH: &str = "DetachProjector";
const ABANDON: &str = "AbandonProjector";
const RECEIVER: &str = "AttachActor";
const RELEASE: &str = "DetachActor";
const CONTROLLER: &str = "PlayerController";
const PLAYER: &str = "Player";
const VIEWPORT: &str = "Viewport";
const MANAGER: &str = "SubtitleManager";
const SHOW: &str = "ShowSubtitle";
const INDEX: &str = "SeenIndex";
const ACTOR_INDEX: &str = "SeenActorIndex";
const SOUND: &str = "SeenSound";
const SOURCE: &str = "SeenActor";
const SOUND_ARG: &str = "Sound";
const SUBTITLE_INDEX: &str = "Index";
const SPEAKER_INDEX: &str = "ActorIndex";
const TIME: &str = "Time";
const PENDING_SOUNDS: &str = "PendingSounds";
const CALL_SUBTITLE: &str = "CallSubtitle";
const SOURCE_ARG: &str = "A";

fn presentation_fixture<const N: usize>(p: PackageBuilder, tag: &str, classes: [&str; N]) -> (Vm<Arc<Loader>>, [ObjectId; N]) {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let objects = classes.map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    (vm, objects)
}

#[test]
fn scene_time_starts_at_positive_zero_and_counts_repeated_actions_without_updating_the_cache() {
    let mut p = PackageBuilder::new(PACKAGE);
    let action = p.class(ACTION, None);
    p.property(action, "Duration", Ty::Float, 0);
    let scene = p.class(SCENE, None);
    p.array_property(scene, "Actions", Ty::Object, 0);
    p.property(scene, "TotalSceneTime", Ty::Float, 0);
    let (mut vm, [scene, a, b]) = presentation_fixture(p, "presentation-scene", [SCENE, ACTION, ACTION]);
    assert!(vm.store.set(scene, SceneManager::TotalSceneTime, Float(19.0)));
    let Some(Float(empty)) = vm.call_native(TOTAL, Some(scene), &mut []).unwrap() else { panic!() };
    assert_eq!(empty.to_bits(), 0);
    assert!(vm.store.set(a, MatAction::Duration, Float(2.5)));
    assert!(vm.store.set(b, MatAction::Duration, Float(-0.25)));
    assert!(vm.store.set(scene, SceneManager::Actions, Array([a, b, a].map(|id| Object(Some(id))).into())));
    assert_eq!(vm.call_native(TOTAL, Some(scene), &mut []).unwrap(), Some(Float(4.75)));
    assert!(vm.store.set(a, MatAction::Duration, Float(1.0)));
    assert_eq!(vm.call_native(TOTAL, Some(scene), &mut []).unwrap(), Some(Float(1.75)));
    assert_eq!(vm.store.get(scene, SceneManager::TotalSceneTime), Some(Float(19.0)));
}

#[test]
fn projector_receivers_include_the_current_weapon_and_keep_other_projectors() {
    const PAWN: &str = "Pawn";
    const WEAPON: &str = "Weapon";
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, WEAPON, Ty::Object, 0);
    p.class(WEAPON, Some(actor));
    p.class(PROJECTOR, Some(actor));
    let (mut vm, [a, b, pawn, old, new]) = presentation_fixture(p, "projector-weapons", [PROJECTOR, PROJECTOR, PAWN, WEAPON, WEAPON]);
    let receive = |vm: &mut Vm<Arc<Loader>>, projector, name, target| {
        assert_eq!(vm.call_native(name, Some(projector), &mut [Object(Some(target))]).unwrap(), None);
    };
    assert!(vm.store.set(pawn, classes::Pawn::Weapon, Object(Some(old))));
    for projector in [a, b] {
        vm.call_native(ATTACH, Some(projector), &mut []).unwrap();
        receive(&mut vm, projector, RECEIVER, pawn);
    }
    assert_eq!(vm.projector_actors(), Some([pawn, old].into_iter().collect()));
    receive(&mut vm, b, RELEASE, pawn);
    assert_eq!(vm.projector_actors(), None);
    assert!(vm.store.set(pawn, classes::Pawn::Weapon, Object(Some(new))));
    receive(&mut vm, a, RECEIVER, pawn);
    assert_eq!(vm.projector_actors(), Some([pawn, old, new].into_iter().collect()));
    receive(&mut vm, a, RELEASE, pawn);
    assert_eq!(vm.projector_actors(), Some([old].into_iter().collect()));
    receive(&mut vm, a, RELEASE, old);
    assert_eq!(vm.projector_actors(), Some(Default::default()));
}

#[test]
fn projector_commands_preserve_actor_projections_after_abandon_but_not_after_detach() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    p.class(PROJECTOR, Some(actor));
    let (mut vm, [projector, receiver, other]) = presentation_fixture(p, "presentation-projector", [PROJECTOR, ACTOR, ACTOR]);
    let this = Some(projector);
    assert_eq!(vm.call_native(RECEIVER, this, &mut [Object(Some(receiver))]).unwrap(), None);
    assert_eq!(vm.projector_actors(), None);
    assert_eq!(vm.call_native(ATTACH, this, &mut []).unwrap(), None);
    assert_eq!(vm.call_native(RECEIVER, this, &mut [Object(Some(receiver))]).unwrap(), None);
    assert_eq!(vm.projector_actors(), Some([receiver].into_iter().collect()));
    assert_eq!(vm.call_native(DETACH, this, &mut [Bool(true)]).unwrap(), None);
    assert_eq!(vm.projector_actors(), Some(Default::default()));
    assert_eq!(vm.call_native(ATTACH, this, &mut []).unwrap(), None);
    assert_eq!(vm.call_native(RECEIVER, this, &mut [Object(Some(receiver))]).unwrap(), None);
    assert_eq!(vm.call_native(ABANDON, this, &mut []).unwrap(), None);
    assert_eq!(vm.call_native(DETACH, this, &mut []).unwrap(), None);
    assert_eq!(vm.call_native(RECEIVER, this, &mut [Object(Some(other))]).unwrap(), None);
    assert_eq!(vm.projector_actors(), Some([receiver].into_iter().collect()));
    let events: Vec<_> = vm.host.commands.iter().filter_map(|command| match command {
        HostCommand::Projector(event) => Some(*event),
        _ => None,
    }).collect();
    use ProjectorEvent::{Abandon, Attach, Detach};
    assert_eq!(events, [Attach(projector), Detach(projector), Attach(projector), Abandon(projector, 0.0), Detach(projector)]);
}

fn pending_sound_type(p: &mut PackageBuilder) -> i32 {
    let pending = p.struct_type("PendingSound");
    for (name, ty) in [(SOUND_ARG, Ty::Object), (ACTOR, Ty::Object), (TIME, Ty::Float), (SUBTITLE_INDEX, Ty::Int), (SPEAKER_INDEX, Ty::Int)] {
        p.property(pending, name, ty, 0);
    }
    pending
}

#[test]
fn tagged_subtitles_prune_sound_filters_and_deliver_to_local_controllers_only() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let player = p.class(PLAYER, None);
    p.class(VIEWPORT, Some(player));
    let pc = p.class(CONTROLLER, Some(actor));
    p.property(pc, PLAYER, Ty::Object, 0);
    p.property(pc, MANAGER, Ty::Object, 0);
    let event = p.function(pc, CALL_SUBTITLE, FUNC_EVENT);
    let mut body = Script::new();
    for (param, field, ty) in [(SOUND_ARG, SOUND, Ty::Object), (SUBTITLE_INDEX, INDEX, Ty::Int), (SPEAKER_INDEX, ACTOR_INDEX, Ty::Int), (SOURCE_ARG, SOURCE, Ty::Object)] {
        let input = p.property(event, param, ty, CPF_PARM);
        let seen = p.property(pc, field, ty, 0);
        body = body.token(Token::Let).token(Token::InstanceVariable).object(seen).token(Token::LocalVariable).object(input);
    }
    p.script(event, body.return_void());
    let filter = p.struct_type("SoundFilter");
    p.property(filter, SOUND_ARG, Ty::Object, 0);
    p.property(filter, TIME, Ty::Float, 0);
    let pending = pending_sound_type(&mut p);
    let manager = p.class(MANAGER, Some(actor));
    p.array_property(manager, "SubTag", Ty::Str, 0);
    p.array_property(manager, "InvalidSounds", Ty::Struct(filter), 0);
    p.array_property(manager, PENDING_SOUNDS, Ty::Struct(pending), 0);
    let (mut vm, [manager, first, second, remote, host, local, connection]) =
        presentation_fixture(p, "presentation-tags", [MANAGER, CONTROLLER, CONTROLLER, CONTROLLER, PLAYER, VIEWPORT, PLAYER]);
    vm.host.client.viewport = Some(host);
    vm.set_player(first).unwrap();
    assert!(vm.store.set(first, PlayerController::SubtitleManager, Object(Some(manager))));
    assert!(vm.store.set(second, PlayerController::Player, Object(Some(local))));
    assert!(vm.store.set(remote, PlayerController::Player, Object(Some(connection))));
    assert!(vm.store.set(manager, SubtitleManager::SubTag, Array(vec![Str("".into()), Str("Start".into()), Str("start".into())])));
    let show = |vm: &mut Vm<Arc<Loader>>, tag: &str| {
        assert_eq!(vm.call_native(SHOW, Some(manager), &mut [Str(tag.into())]).unwrap(), None);
    };
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for pc in [first, second, remote] {
            assert!(vm.store.set(pc, INDEX, Int(17)));
            assert!(vm.store.set(pc, SOUND, Object(Some(manager))));
            assert!(vm.store.set(pc, SOURCE, Object(Some(manager))));
        }
        let expired = Struct(vec![Object(Some(first)), Float(-1.0)]);
        let boundary = Struct(vec![Object(None), Float(0.0)]);
        assert!(vm.store.set(manager, SubtitleManager::InvalidSounds, Array(vec![expired, boundary.clone()])));
        show(&mut vm, "");
        assert_eq!(vm.store.get(manager, SubtitleManager::InvalidSounds), Some(Array(vec![boundary])));
        show(&mut vm, "Start");
        assert_eq!(vm.store.get(first, INDEX), Some(Int(17)));
        assert!(vm.store.set(manager, SubtitleManager::InvalidSounds, Array(vec![])));
        show(&mut vm, "Missing");
        assert_eq!(vm.store.get(first, INDEX), Some(Int(17)));
        show(&mut vm, "START");
        for pc in [first, second] {
            assert_eq!(vm.store.get(pc, INDEX), Some(Int(1)));
            assert_eq!(vm.store.get(pc, ACTOR_INDEX), Some(Int(-1)));
            assert_eq!(vm.store.get(pc, SOUND), Some(Object(None)));
            assert_eq!(vm.store.get(pc, SOURCE), Some(Object(None)));
        }
        assert_eq!(vm.store.get(remote, INDEX), Some(Int(17)));
        let entry = Struct(vec![Object(Some(manager)), Object(Some(remote)), Float(-1.0), Int(7), Int(8)]);
        assert!(vm.store.set(manager, SubtitleManager::PendingSounds, Array(vec![entry])));
        vm.subtitle_tick().unwrap();
        for pc in [first, second] {
            assert_eq!(vm.store.get(pc, INDEX), Some(Int(7)));
            assert_eq!(vm.store.get(pc, ACTOR_INDEX), Some(Int(8)));
            assert_eq!(vm.store.get(pc, SOUND), Some(Object(Some(manager))));
            assert_eq!(vm.store.get(pc, SOURCE), Some(Object(Some(remote))));
        }
        assert_eq!(vm.store.get(remote, INDEX), Some(Int(17)));
    }
}

#[test]
fn pending_subtitles_are_visible_during_delivery_and_resume_in_the_edited_queue() {
    const REPLACEMENT: &str = "Replacement";
    const LENGTHS: &str = "Lengths";
    const INDICES: &str = "Indices";
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    p.class(PLAYER, None);
    let pending = pending_sound_type(&mut p);
    let manager = p.class(MANAGER, Some(actor));
    let queue = p.array_property(manager, PENDING_SOUNDS, Ty::Struct(pending), 0);
    let pc = p.class(CONTROLLER, Some(actor));
    p.property(pc, PLAYER, Ty::Object, 0);
    let owner = p.property(pc, MANAGER, Ty::Object, 0);
    let replacement = p.array_property(pc, REPLACEMENT, Ty::Struct(pending), 0);
    let lengths = p.array_property(pc, LENGTHS, Ty::Int, 0);
    let indices = p.array_property(pc, INDICES, Ty::Int, 0);
    let event = p.function(pc, CALL_SUBTITLE, FUNC_EVENT);
    p.property(event, SOUND_ARG, Ty::Object, CPF_PARM);
    let index = p.int_property(event, SUBTITLE_INDEX, CPF_PARM);
    p.int_property(event, SPEAKER_INDEX, CPF_PARM);
    p.property(event, SOURCE_ARG, Ty::Object, CPF_PARM);
    let append = |body: Script, field| body.token(Token::Let).token(Token::DynArrayElement)
        .token(Token::DynArrayLength).token(Token::InstanceVariable).object(field)
        .token(Token::InstanceVariable).object(field);
    let body = append(Script::new(), indices).token(Token::LocalVariable).object(index);
    let body = append(body, lengths).token(Token::DynArrayLength).context_field(owner, queue, 12);
    p.script(event, body.token(Token::Let).context_field(owner, queue, 12)
        .token(Token::InstanceVariable).object(replacement).return_void());

    let (mut vm, [manager, pc, host]) = presentation_fixture(p, "presentation-queue", [MANAGER, CONTROLLER, PLAYER]);
    vm.host.client.viewport = Some(host);
    vm.set_player(pc).unwrap();
    assert!(vm.store.set(pc, PlayerController::SubtitleManager, Object(Some(manager))));
    let entry = |index, time| Struct(vec![Object(None), Object(Some(pc)), Float(time), Int(index), Int(-1)]);
    let due = |index| entry(index, -1.0);
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        let boundary = entry(4, 0.0);
        for (initial, edited, seen, sizes, remaining) in [
            (vec![due(7)], vec![due(8), due(9), due(10)], vec![Int(7), Int(10)], vec![Int(1), Int(2)], vec![due(8), due(10)]),
            (vec![due(1), due(2), due(3)], vec![], vec![Int(1)], vec![Int(3)], vec![]),
            (vec![boundary.clone()], vec![], vec![], vec![], vec![boundary]),
        ] {
            assert!(vm.store.set(manager, SubtitleManager::PendingSounds, Array(initial)));
            assert!(vm.store.set(pc, REPLACEMENT, Array(edited)));
            assert!(vm.store.set(pc, INDICES, Array(vec![])));
            assert!(vm.store.set(pc, LENGTHS, Array(vec![])));
            vm.subtitle_tick().unwrap();
            assert_eq!(vm.store.get(pc, LENGTHS), Some(Array(sizes)));
            assert_eq!(vm.store.get(pc, INDICES), Some(Array(seen)));
            assert_eq!(vm.store.get(manager, SubtitleManager::PendingSounds), Some(Array(remaining)));
        }
    }
}
