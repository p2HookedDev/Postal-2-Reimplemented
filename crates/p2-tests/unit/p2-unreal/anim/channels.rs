use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::{MAX_CHANNEL, START_LOOP, Sequence};
use crate::classes::Actor;
use crate::enums::{EDrawType, EProbe};
use crate::{FunctionProfiling, NameId, ObjectId, Value, Vm};
use Value::{Bool, Byte, Float, Int, Name, Object};

mod dual_draw;
#[path = "channels/locomotion.rs"]
mod locomotion;
#[path = "channels/strike.rs"]
mod strike;

const PACKAGE: &str = "Fixture";
const CLASS: &str = "Actor";
const AT: &str = "PlayAnimAt";
const LOOP: &str = "LoopAnim";
const TWEEN: &str = "TweenAnim";
const STOP: &str = "StopAnimating";
const FREEZE: &str = "FreezeAnimAt";
const HAS: &str = "HasAnim";
const GROUP: &str = "AnimIsInGroup";
const DEFAULT: &str = "GetDefaultAnim";
const LINK: &str = "LinkSkelAnim";
const SWAP: &str = "LinkMesh";
const ANIM_PARAMS: &str = "GetAnimParams";
const PLAYING: &str = "IsAnimating";
const TWEENING: &str = "IsTweening";
const PARAMS: &str = "AnimBlendParams";
const BLEND: &str = "AnimBlendToAlpha";
const ENABLE: &str = "EnableChannelNotify";
const NOTIFY: &str = "GetNotifyChannel";
const SEEN: &str = "Seen";
const ENDED: &str = "Ended";
const IDLE: &str = "Idle";
const STEP: &str = "Step";
const REST: &str = "Rest";
const REPLACE: &str = "Replace";

impl super::Anims {
    pub(crate) fn seed_root_sequence(&mut self, mesh: ObjectId, animation: ObjectId, name: NameId, clip: &p2_assets::AnimSequence) {
        let sequence = Sequence { name, groups: vec![], frames: clip.num_frames as f32, rate: clip.rate, has_notifies: false, notifies: vec![] };
        self.default_anims.insert(mesh, Some(animation));
        self.sequences.insert(animation, Some(Arc::from([sequence])));
    }
}

fn channel_fixture(tag: &str) -> (Vm<Arc<Loader>>, ObjectId, ObjectId, ObjectId) {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(CLASS, None);
    p.property(actor, "Mesh", Ty::Object, 0);
    p.property(actor, "DrawType", Ty::Byte, 0);
    let seen = p.int_property(actor, SEEN, 0);
    let ended = p.int_property(actor, ENDED, 0);
    let mut play = 0;
    let mut notify = 0;
    for (name, index, required, inputs, result) in [
        (AT, 0, 1, &[Ty::Name, Ty::Float, Ty::Float, Ty::Int, Ty::Float][..], None),
        (LOOP, 260, 1, &[Ty::Name, Ty::Float, Ty::Float, Ty::Int], None),
        (TWEEN, 294, 2, &[Ty::Name, Ty::Float, Ty::Int], None),
        (STOP, 0, 0, &[], None),
        (FREEZE, 0, 1, &[Ty::Float, Ty::Int], None),
        (HAS, 263, 1, &[Ty::Name], Some(Ty::Bool)),
        (GROUP, 0, 2, &[Ty::Int, Ty::Name], Some(Ty::Bool)),
        (DEFAULT, 0, 1, &[Ty::Object], Some(Ty::Object)),
        (LINK, 0, 1, &[Ty::Object, Ty::Object], None),
        (SWAP, 0, 1, &[Ty::Object, Ty::Bool], None),
        (PLAYING, 282, 0, &[Ty::Int], Some(Ty::Bool)),
        (TWEENING, 0, 1, &[Ty::Int], Some(Ty::Bool)),
        (PARAMS, 0, 1, &[Ty::Int, Ty::Float, Ty::Float, Ty::Float, Ty::Name, Ty::Bool], None),
        (BLEND, 0, 3, &[Ty::Int, Ty::Float, Ty::Float], None),
        (ENABLE, 0, 2, &[Ty::Int, Ty::Int], None),
        (NOTIFY, 0, 0, &[], Some(Ty::Int)),
    ] {
        let native = p.native_function(actor, name, index);
        match name {
            AT => play = native,
            NOTIFY => notify = native,
            _ => {}
        }
        let probe = p.function(actor, &format!("Check{name}"), 0);
        let mut code = Script::new();
        if result.is_some() {
            code = code.token(Token::Return);
        }
        code = if index == 0 { code.token(Token::FinalFunction).object(native) } else { code.native(index) };
        for (i, &ty) in inputs.iter().enumerate() {
            let arg = format!("Arg{i}");
            let flags = if i < required { CPF_PARM } else { CPF_PARM | CPF_OPTIONAL_PARM };
            p.property(native, &arg, ty, flags);
            code = code.token(Token::LocalVariable).object(p.property(probe, &arg, ty, CPF_PARM));
        }
        code = code.token(Token::EndFunctionParms);
        if let Some(ty) = result {
            for function in [native, probe] {
                p.property(function, "ReturnValue", ty, CPF_PARM | CPF_RETURN_PARM);
            }
        } else {
            code = code.return_void();
        }
        p.script(probe, code);
    }
    let replace = p.function(actor, REPLACE, 0);
    let idle = p.name(IDLE);
    p.script(replace, Script::new().token(Token::Let).token(Token::InstanceVariable).object(seen)
        .token(Token::FinalFunction).object(notify).token(Token::EndFunctionParms)
        .token(Token::FinalFunction).object(play).token(Token::NameConst).object(idle as i32)
        .token(Token::Nothing).token(Token::Nothing).token(Token::InstanceVariable).object(seen)
        .token(Token::FloatConst).int(0.25_f32.to_bits() as i32).token(Token::EndFunctionParms).return_void());
    p.probe(actor, EProbe::AnimEnd as u32);
    let end = p.function(actor, "AnimEnd", 0);
    let channel = p.int_property(end, "Channel", CPF_PARM);
    p.script(end, Script::new().token(Token::Let).token(Token::InstanceVariable).object(ended)
        .token(Token::LocalVariable).object(channel).return_void());
    let cue = add_cue(&mut p, REPLACE);
    load_animated(&p, tag, CLASS, cue)
}

fn add_cue(p: &mut PackageBuilder, function: &str) -> i32 {
    let script = p.class("AnimNotify_Script", None);
    let field = crate::classes::AnimNotify_Script::NotifyName.declared().name;
    p.property(script, field, Ty::Name, 0);
    let callback = p.name(function);
    p.default_value(script, field, DefaultValue::Name(callback));
    p.object(script, "Cue")
}

fn load_animated(p: &PackageBuilder, tag: &str, class: &str, cue: i32) -> (Vm<Arc<Loader>>, ObjectId, ObjectId, ObjectId) {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let cue = (loader.loaded_id(PACKAGE).unwrap(), cue as usize - 1);
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class(PACKAGE, class).unwrap();
    let actor = vm.new_object(class, None);
    let mesh = vm.stub("Meshes.Body", p2_assets::SKELETAL_MESH_CLASS);
    let animation = vm.stub("Moves.Default", crate::bones::MESH_ANIMATION);
    let sequences = [
        Sequence { name: vm.intern(IDLE), groups: vec![vm.intern(REST)], frames: 8.0, rate: 8.0, has_notifies: false, notifies: vec![] },
        Sequence { name: vm.intern(STEP), groups: vec![], frames: 4.0, rate: 8.0, has_notifies: true, notifies: vec![(0.5, Some(cue))] },
    ];
    vm.media.anims.default_anims.insert(mesh, Some(animation));
    vm.media.anims.sequences.insert(animation, Some(Arc::from(sequences)));
    assert!(vm.store.set(actor, Actor::Mesh, Object(Some(mesh))));
    assert!(vm.store.set(actor, Actor::DrawType, Byte(EDrawType::Mesh as u8)));
    (vm, actor, mesh, animation)
}

fn channel_call(vm: &mut Vm<Arc<Loader>>, actor: ObjectId, name: &str, args: impl IntoIterator<Item = Value>) -> Option<Value> {
    let class = vm.store.object(actor).class.unwrap();
    let probe = vm.find_function(class, &format!("Check{name}")).unwrap().unwrap();
    let result = vm.call(&probe, Some(actor), class, args).unwrap();
    assert!(vm.diagnostics.missing_natives.is_empty());
    result
}

#[test]
fn draw_actor_keeps_the_sequence_and_frame_at_each_call() {
    let (mut vm, actor, mesh, animation) = channel_fixture("canvas-pose");
    let canvas = vm.stub("Fixture.Display", "Canvas");
    let [idle, step] = [IDLE, STEP].map(|name| vm.intern(name));
    for (name, fraction) in [(idle, 0.125), (idle, 0.625), (step, 0.25)] {
        channel_call(&mut vm, actor, AT, [Name(name), Float(1.0), Float(0.0), Int(0), Float(fraction)]);
        vm.call_native("DrawActor", Some(canvas), &mut [Object(Some(actor))]).unwrap();
    }
    channel_call(&mut vm, actor, STOP, []);
    let samples = vm.take_canvas_actors();
    assert_eq!(samples.len(), 3);
    for (draw, (name, fraction)) in samples.iter().zip([(idle, 0.125), (idle, 0.625), (step, 0.25)]) {
        assert_eq!(draw.actor, actor);
        assert_eq!(draw.model.as_ref().unwrap().mesh, mesh);
        let channel = draw.pose.as_ref().unwrap().base.as_ref().unwrap();
        assert_eq!((channel.animation, channel.sequence, channel.frame), (animation, name, fraction));
    }
    assert!(vm.take_canvas_actors().is_empty());
}

#[test]
fn has_anim_without_a_mesh_warns_and_leaves_the_native_result_unwritten() {
    let (mut vm, actor, mesh, animation) = channel_fixture("channel-no-mesh");
    let idle = vm.intern(IDLE);
    assert!(vm.store.set(actor, Actor::Mesh, Object(None)));
    assert_eq!(vm.call_native(HAS, Some(actor), &mut [Name(idle)]).unwrap(), None);
    assert!(vm.diagnostics.log.last().unwrap().contains("No mesh"));
    let result = channel_call(&mut vm, actor, HAS, [Name(idle)]).unwrap();
    assert!(!crate::interp::truthy(&result));
    assert_eq!(channel_call(&mut vm, actor, DEFAULT, [Object(Some(mesh))]), Some(Object(Some(animation))));
    assert_eq!(channel_call(&mut vm, actor, NOTIFY, []), Some(Int(0)));
    assert!(vm.instance(actor).is_none());
}

#[test]
fn missing_sequences_still_position_valid_channels_without_replacing_playback() {
    let (mut vm, actor, mesh, animation) = channel_fixture("channel-lookup");
    let [idle, rest, missing] = [IDLE, REST, "Absent"].map(|s| vm.intern(s));
    assert_eq!(channel_call(&mut vm, actor, DEFAULT, [Object(Some(mesh))]), Some(Object(Some(animation))));
    assert_eq!(channel_call(&mut vm, actor, DEFAULT, [Object(None)]), Some(Object(None)));
    for index in [-1, MAX_CHANNEL + 1] {
        channel_call(&mut vm, actor, AT, [Name(missing), Float(1.0), Float(0.0), Int(index), Float(0.5)]);
        assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(index)]), Some(Bool(false)));
    }
    assert!(vm.instance(actor).is_none_or(|instance| instance.linked.is_empty() && instance.channels.is_empty()));
    channel_call(&mut vm, actor, AT, [Name(NameId::NONE), Float(1.0), Float(0.0), Int(2), Float(0.25)]);
    assert!(vm.channel(actor, 2).is_none());
    assert_eq!(channel_call(&mut vm, actor, HAS, [Name(idle)]), Some(Bool(true)));
    assert_eq!(channel_call(&mut vm, actor, HAS, [Name(missing)]), Some(Bool(false)));
    channel_call(&mut vm, actor, AT, [Name(missing), Float(1.0), Float(0.0), Int(2), Float(1.25)]);
    let blank = vm.channel(actor, 2).unwrap();
    assert_eq!((blank.sequence, blank.frame), (NameId::NONE, 1.25));
    let mut params = [Int(2), Name(idle), Float(-1.0), Float(-1.0)];
    vm.call_native(ANIM_PARAMS, Some(actor), &mut params).unwrap();
    assert_eq!(params, [Int(2), Name(NameId::NONE), Float(1.25), Float(1.0)]);
    assert_eq!(channel_call(&mut vm, actor, GROUP, [Int(2), Name(rest)]), Some(Bool(false)));
    channel_call(&mut vm, actor, AT, [Name(idle), Float(2.0), Float(0.5), Int(2), Float(0.25)]);
    channel_call(&mut vm, actor, AT, [Name(missing), Float(1.0), Float(0.0), Int(2), Float(0.5)]);
    let active = vm.channel(actor, 2).unwrap();
    assert_eq!((active.sequence, active.frame, active.rate, active.tween_rate), (idle, 0.5, 2.0, 0.0));
    assert_eq!(channel_call(&mut vm, actor, GROUP, [Int(2), Name(rest)]), Some(Bool(true)));
    vm.update_animation(actor, 0.25).unwrap();
    assert_eq!(vm.store.get(actor, ENDED), Some(Int(2)));
    assert_eq!(vm.channel(actor, 2).unwrap().frame, 0.875);
    assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(2)]), Some(Bool(false)));
}

#[test]
fn replay_keeps_loop_phase_and_stop_interrupts_every_channel() {
    let (mut vm, actor, _, _) = channel_fixture("channel-replay");
    let [idle, step] = [IDLE, STEP].map(|s| vm.intern(s));
    channel_call(&mut vm, actor, LOOP, [Name(idle), Float(1.0), Float(0.0), Int(1)]);
    vm.update_animation(actor, 0.25).unwrap();
    channel_call(&mut vm, actor, LOOP, [Name(idle), Float(2.0), Float(0.5), Int(1)]);
    let active = vm.channel(actor, 1).unwrap();
    assert_eq!((active.frame, active.rate), (START_LOOP + 0.25, 2.0));
    vm.update_animation(actor, 0.375).unwrap();
    assert_eq!(vm.store.get(actor, ENDED), Some(Int(1)));
    assert!(vm.channel(actor, 1).unwrap().frame < 0.001);
    channel_call(&mut vm, actor, FREEZE, [Float(3.0), Int(1)]);
    assert_eq!(vm.channel(actor, 1).unwrap().frame, 0.375);
    assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(1)]), Some(Bool(false)));
    channel_call(&mut vm, actor, TWEEN, [Name(step), Float(0.5), Int(2)]);
    vm.update_animation(actor, 0.25).unwrap();
    assert_eq!(vm.channel(actor, 2).unwrap().frame, -0.125);
    assert_eq!(channel_call(&mut vm, actor, TWEENING, [Int(2)]), Some(Bool(true)));
    assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(2)]), Some(Bool(true)));
    channel_call(&mut vm, actor, LOOP, [Name(idle), Float(1.0), Float(0.0), Int(1)]);
    channel_call(&mut vm, actor, STOP, []);
    vm.update_animation(actor, 1.0).unwrap();
    assert_eq!(channel_call(&mut vm, actor, TWEENING, [Int(2)]), Some(Bool(false)));
    for (index, sequence, frame) in [(1, idle, START_LOOP), (2, step, -0.125)] {
        let state = vm.channel(actor, index).unwrap();
        assert_eq!((state.sequence, state.frame, state.rate, state.tween_rate), (sequence, frame, 0.0, 0.0));
    }
    assert_eq!(vm.store.get(actor, ENDED), Some(Int(1)));
    channel_call(&mut vm, actor, TWEEN, [Name(idle), Float(0.25), Int(2)]);
    assert!(vm.store.set(actor, Actor::DrawType, Byte(EDrawType::Sprite as u8)));
    assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(2)]), Some(Bool(false)));
    assert_eq!(channel_call(&mut vm, actor, TWEENING, [Int(2)]), Some(Bool(true)));
    vm.update_animation(actor, 0.25).unwrap();
    assert_eq!(vm.channel(actor, 2).unwrap().frame, -0.125);
    assert!(vm.store.set(actor, Actor::DrawType, Byte(EDrawType::Mesh as u8)));
    vm.update_animation(actor, 0.25).unwrap();
    assert_eq!(vm.store.get(actor, ENDED), Some(Int(2)));
    assert_eq!(vm.channel(actor, 2).unwrap().frame, 0.0);
    assert_eq!(channel_call(&mut vm, actor, TWEENING, [Int(2)]), Some(Bool(false)));
}

#[test]
fn blend_parameters_validate_stages_but_alpha_only_targets_existing_channels() {
    let (mut vm, actor, _, _) = channel_fixture("channel-blend");
    let bone = vm.intern("Spine");
    for index in [-1, MAX_CHANNEL + 1] {
        channel_call(&mut vm, actor, PARAMS, [Int(index), Float(0.5), Float(0.2), Float(0.1), Name(bone), Bool(true)]);
        channel_call(&mut vm, actor, ENABLE, [Int(index), Int(0)]);
        channel_call(&mut vm, actor, BLEND, [Int(index), Float(1.0), Float(-1.0)]);
        assert_eq!(channel_call(&mut vm, actor, TWEENING, [Int(index)]), Some(Bool(false)));
    }
    channel_call(&mut vm, actor, BLEND, [Int(2), Float(1.0), Float(0.5)]);
    assert!(vm.channel(actor, 0).is_none());
    channel_call(&mut vm, actor, PARAMS, [Int(0), Float(0.5), Float(0.2), Float(0.1), Name(bone), Bool(true)]);
    assert_eq!(vm.channel(actor, 0), Some(&super::AnimChannel::default()));
    assert!(vm.diagnostics.log.iter().any(|message| message.contains("base stage")));
    channel_call(&mut vm, actor, PARAMS, [Int(2), Float(0.25), Float(1.5), Float(-0.25), Name(bone), Bool(true)]);
    let stage = vm.channel(actor, 2).unwrap();
    assert_eq!((stage.blend_bone, stage.global_pose, stage.blend_in_time, stage.blend_out_time), (bone, true, 1.0, -0.25));
    channel_call(&mut vm, actor, BLEND, [Int(2), Float(1.25), Float(0.5)]);
    for (delta, alpha, left) in [(0.0, 0.25, Some(0.5)), (0.125, 0.5, Some(0.375)), (0.5, 1.25, None)] {
        vm.update_animation(actor, delta).unwrap();
        let stage = vm.channel(actor, 2).unwrap();
        assert_eq!((stage.blend_alpha, stage.blending), (alpha, left.map(|time| (1.25, time))));
    }
    channel_call(&mut vm, actor, BLEND, [Int(2), Float(0.0), Float(0.0)]);
    assert_eq!(vm.channel(actor, 2).unwrap().blend_alpha, 1.25);
    vm.update_animation(actor, 0.125).unwrap();
    assert_eq!(vm.channel(actor, 2).unwrap().blend_alpha, 0.0);
    channel_call(&mut vm, actor, PARAMS, [Int(2), Float(0.0), Float(f32::NAN), Float(1.5), Name(NameId::NONE), Bool(false)]);
    let stage = vm.channel(actor, 2).unwrap();
    assert_eq!((stage.blend_in_time, stage.blend_out_time), (1.0, 1.0));
    channel_call(&mut vm, actor, ENABLE, [Int(MAX_CHANNEL), Int(0)]);
    assert!(vm.channel(actor, MAX_CHANNEL).unwrap().notify_disabled);
    assert!(vm.channel(actor, MAX_CHANNEL + 1).is_none());
}

#[test]
fn a_notify_replaces_its_own_channel_and_spends_only_the_remaining_time() {
    let (mut vm, actor, _, _) = channel_fixture("channel-callback");
    let [idle, step] = [IDLE, STEP].map(|s| vm.intern(s));
    assert_eq!(channel_call(&mut vm, actor, NOTIFY, []), Some(Int(0)));
    for (mode, index) in [(FunctionProfiling::Off, 2), (FunctionProfiling::On, 3)] {
        vm.profile_functions(mode);
        for field in [SEEN, ENDED] {
            assert!(vm.store.set(actor, field, Int(-1)));
        }
        let previous = channel_call(&mut vm, actor, NOTIFY, []);
        channel_call(&mut vm, actor, ENABLE, [Int(index), Int(0)]);
        let start = || [Name(step), Float(1.0), Float(0.0), Int(index), Float(0.25)];
        channel_call(&mut vm, actor, AT, start());
        vm.update_animation(actor, 0.375).unwrap();
        assert_eq!(vm.store.get(actor, SEEN), Some(Int(-1)));
        assert_eq!(vm.store.get(actor, ENDED), Some(Int(-1)));
        assert_eq!(channel_call(&mut vm, actor, NOTIFY, []), previous);
        assert_eq!(vm.channel(actor, index).unwrap().frame, 0.75);
        channel_call(&mut vm, actor, ENABLE, [Int(index), Int(-1)]);
        channel_call(&mut vm, actor, AT, start());
        vm.update_animation(actor, 0.375).unwrap();
        assert_eq!(vm.store.get(actor, SEEN), Some(Int(index)));
        let active = vm.channel(actor, index).unwrap();
        assert_eq!((active.sequence, active.rate, active.frame), (idle, 1.0, 0.5));
        assert_eq!(vm.store.get(actor, ENDED), Some(Int(-1)));
        vm.update_animation(actor, 0.375).unwrap();
        assert_eq!(vm.store.get(actor, ENDED), Some(Int(index)));
        assert_eq!(channel_call(&mut vm, actor, NOTIFY, []), Some(Int(index)));
    }
}

fn alternate_body(vm: &mut Vm<Arc<Loader>>) -> (ObjectId, ObjectId) {
    let mesh = vm.stub("Meshes.Other", p2_assets::SKELETAL_MESH_CLASS);
    let animation = vm.stub("Moves.Other", crate::bones::MESH_ANIMATION);
    let idle = Sequence { name: vm.intern(IDLE), groups: vec![], frames: 4.0, rate: 12.0, has_notifies: false, notifies: vec![] };
    vm.media.anims.default_anims.insert(mesh, Some(animation));
    vm.media.anims.sequences.insert(animation, Some(Arc::from([idle])));
    (mesh, animation)
}

#[test]
fn explicit_and_lazy_links_use_the_first_sequence_and_ignore_duplicates() {
    let (mut vm, actor, mesh, default) = channel_fixture("channel-link-order");
    let (other, extra) = alternate_body(&mut vm);
    let [idle, step, rest] = [IDLE, STEP, REST].map(|s| vm.intern(s));
    for (mode, first, second, rate) in [
        (FunctionProfiling::Off, extra, default, 3.0),
        (FunctionProfiling::On, default, extra, 1.0),
    ] {
        vm.profile_functions(mode);
        if first == default {
            assert_eq!(channel_call(&mut vm, actor, HAS, [Name(step)]), Some(Bool(true)));
        } else {
            channel_call(&mut vm, actor, LINK, [Object(Some(first)), Object(Some(other))]);
            assert_eq!(channel_call(&mut vm, actor, HAS, [Name(step)]), Some(Bool(false)));
        }
        assert_eq!(vm.store.get(actor, Actor::Mesh), Some(Object(Some(mesh))));
        assert_eq!(channel_call(&mut vm, actor, DEFAULT, [Object(Some(mesh))]), Some(Object(Some(default))));
        for link in [Some(second), Some(first), None, Some(second)] {
            channel_call(&mut vm, actor, LINK, [Object(link), Object(None)]);
        }
        assert_eq!(vm.instance(actor).unwrap().linked, [first, second]);
        assert_eq!(channel_call(&mut vm, actor, HAS, [Name(step)]), Some(Bool(true)));
        channel_call(&mut vm, actor, LOOP, [Name(idle), Float(1.0), Float(0.0), Int(1)]);
        let (channel, source) = vm.anim_channel(actor, 1).unwrap();
        assert_eq!((source, channel.rate), (Some(first), rate));
        assert_eq!(channel_call(&mut vm, actor, GROUP, [Int(1), Name(rest)]), Some(Bool(first == default)));
        channel_call(&mut vm, actor, SWAP, [Object(Some(other)), Bool(false)]);
        channel_call(&mut vm, actor, STOP, []);
        channel_call(&mut vm, actor, SWAP, [Object(Some(mesh)), Bool(false)]);
    }
}

#[test]
fn a_different_skeletal_mesh_selects_its_own_instance_before_setting_the_mesh() {
    let (mut vm, actor, mesh, default) = channel_fixture("channel-skeletal-swap");
    let (other, extra) = alternate_body(&mut vm);
    let [idle, step] = [IDLE, STEP].map(|s| vm.intern(s));
    for keep in [false, true] {
        channel_call(&mut vm, actor, AT, [Name(idle), Float(1.0), Float(0.0), Int(2), Float(0.375)]);
        channel_call(&mut vm, actor, SWAP, [Object(Some(mesh)), Bool(keep)]);
        let (channel, source) = vm.anim_channel(actor, 2).unwrap();
        assert_eq!((source, channel.frame), (Some(default), 0.375));
        channel_call(&mut vm, actor, SWAP, [Object(Some(other)), Bool(keep)]);
        assert_eq!(vm.store.get(actor, Actor::Mesh), Some(Object(Some(other))));
        assert_eq!(vm.instance(actor).is_some(), keep);
        assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(2)]), Some(Bool(false)));
        assert_eq!(channel_call(&mut vm, actor, HAS, [Name(step)]), Some(Bool(false)));
        channel_call(&mut vm, actor, LOOP, [Name(idle), Float(1.0), Float(0.0), Int(2)]);
        let (channel, source) = vm.anim_channel(actor, 2).unwrap();
        assert_eq!((source, channel.rate), (Some(extra), 3.0));
        channel_call(&mut vm, actor, SWAP, [Object(Some(mesh)), Bool(keep)]);
    }
}

#[test]
fn switching_back_reuses_a_cached_channel_only_until_the_other_mesh_is_queried() {
    let (mut vm, actor, mesh, _) = channel_fixture("channel-lazy-swap");
    let (other, _) = alternate_body(&mut vm);
    let idle = vm.intern(IDLE);
    for query in [PLAYING, TWEENING, GROUP, ANIM_PARAMS, NOTIFY, LINK, LOOP, BLEND, FREEZE] {
        channel_call(&mut vm, actor, LOOP, [Name(idle), Float(1.0), Float(0.0), Int(1)]);
        for temporary in [None, Some(other)] {
            channel_call(&mut vm, actor, SWAP, [Object(temporary), Bool(false)]);
            channel_call(&mut vm, actor, SWAP, [Object(Some(mesh)), Bool(true)]);
            assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(1)]), Some(Bool(true)));
        }
        channel_call(&mut vm, actor, SWAP, [Object(Some(other)), Bool(false)]);
        match query {
            ANIM_PARAMS => {
                let mut params = [Int(1), Name(idle), Float(1.0), Float(1.0)];
                vm.call_native(query, Some(actor), &mut params).unwrap();
                assert_eq!(params, [Int(1), Name(NameId::NONE), Float(0.0), Float(0.0)]);
            }
            NOTIFY => assert_eq!(channel_call(&mut vm, actor, query, []), Some(Int(0))),
            LINK => assert_eq!(channel_call(&mut vm, actor, query, [Object(None), Object(None)]), None),
            LOOP => assert_eq!(channel_call(&mut vm, actor, query, [Name(NameId::NONE), Float(1.0), Float(0.0), Int(1)]), None),
            BLEND => assert_eq!(channel_call(&mut vm, actor, query, [Int(1), Float(0.0), Float(0.5)]), None),
            FREEZE => assert_eq!(channel_call(&mut vm, actor, query, [Float(1.0), Int(1)]), None),
            GROUP => assert_eq!(channel_call(&mut vm, actor, query, [Int(1), Name(idle)]), Some(Bool(false))),
            _ => assert_eq!(channel_call(&mut vm, actor, query, [Int(1)]), Some(Bool(false))),
        }
        channel_call(&mut vm, actor, SWAP, [Object(Some(mesh)), Bool(false)]);
        assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(1)]), Some(Bool(false)), "{query}");
    }
}

#[test]
fn a_mesh_draw_or_a_tick_on_another_mesh_ends_cached_playback() {
    #[derive(Debug)]
    enum Seen { Never, HostRead, Draw(EDrawType), Tick }
    use Seen::{Draw, HostRead, Never, Tick};
    const DRAW: &str = "DrawActor";
    const DELTA: f32 = 0.125;
    const FRAME: f32 = 0.25;

    let (mut vm, actor, mesh, _) = channel_fixture("channel-seen-swap");
    let (other, _) = alternate_body(&mut vm);
    let vertex = vm.stub("Meshes.One", p2_assets::VERT_MESH_CLASS);
    let canvas = vm.stub("Fixture.Display", "Canvas");
    let idle = vm.intern(IDLE);
    vm.call_native(DRAW, Some(canvas), &mut [Object(Some(actor))]).unwrap();
    vm.update_animation(actor, DELTA).unwrap();
    assert!(!vm.has_animation(actor));
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for detour in [None, Some(other), Some(vertex)] {
            for seen in [Never, HostRead, Tick, Draw(EDrawType::Sprite), Draw(EDrawType::Mesh)] {
                channel_call(&mut vm, actor, AT, [Name(idle), Float(1.0), Float(0.0), Int(0), Float(FRAME)]);
                channel_call(&mut vm, actor, SWAP, [Object(detour), Bool(false)]);
                match seen {
                    Never => {}
                    HostRead => assert!(vm.pose_sample(actor).is_none()),
                    Draw(shown) => {
                        assert!(vm.store.set(actor, Actor::DrawType, Byte(shown as u8)));
                        vm.call_native(DRAW, Some(canvas), &mut [Object(Some(actor))]).unwrap();
                        assert!(vm.store.set(actor, Actor::DrawType, Byte(EDrawType::Mesh as u8)));
                        let sample = vm.take_canvas_actors().pop().unwrap();
                        let drawn = detour.filter(|_| shown == EDrawType::Mesh);
                        assert_eq!(sample.model.map(|model| model.mesh), drawn);
                        assert_eq!(sample.pose.is_some(), drawn.is_some());
                    }
                    Tick => vm.update_animation(actor, DELTA).unwrap(),
                }
                channel_call(&mut vm, actor, SWAP, [Object(Some(mesh)), Bool(false)]);
                let kept = detour.is_none() || matches!(seen, Never | HostRead | Draw(EDrawType::Sprite));
                let playback = vm.channel(actor, 0).map(|channel| (channel.sequence, channel.frame));
                assert_eq!(playback, kept.then_some((idle, FRAME)), "{seen:?} on {detour:?}");
                assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(0)]), Some(Bool(kept)));
            }
        }
    }
}

#[test]
fn vertex_meshes_ignore_skeletal_links_and_start_their_own_playback() {
    let (mut vm, actor, mesh, default) = channel_fixture("channel-vertex-swap");
    let vertices = ["Meshes.One", "Meshes.Two"].map(|path| vm.stub(path, p2_assets::VERT_MESH_CLASS));
    let idle = vm.intern(IDLE);
    let sequences = vm.media.anims.sequences[&default].clone();
    for vertex in vertices {
        vm.media.anims.sequences.insert(vertex, sequences.clone());
        channel_call(&mut vm, actor, SWAP, [Object(Some(vertex)), Bool(true)]);
        channel_call(&mut vm, actor, LINK, [Object(Some(default)), Object(Some(mesh))]);
        assert!(vm.instance(actor).is_none());
        assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(0)]), Some(Bool(false)));
        channel_call(&mut vm, actor, LOOP, [Name(idle), Float(1.0), Float(0.0), Int(0)]);
        assert_eq!(vm.anim_channel(actor, 0).unwrap().1, Some(vertex));
    }
}
