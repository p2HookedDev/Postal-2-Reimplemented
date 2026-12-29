use std::sync::Arc;

use p2_assets::read_karma_assets;
use p2_math::Vector;
use p2_physics::{BodyId, World};
use p2_script::flags::CPF_PARM;
use p2_test_package::{PropertyType as Ty, Script, token::Token};

use crate::bones::controls::{PACKAGE, Rig};
use crate::classes::{Actor, KarmaParamsSkel};
use crate::enums::EPhysics;
use crate::native::Field;
use crate::ObjectId;
use crate::Value::{self, Name, Object};

const TRACE_FLAGS: [Field<bool>; 3] = [Actor::bCollideActors, Actor::bProjTarget, Actor::bBlockZeroExtentTraces];
const VELOCITY: &str = "KSetSkelVel";
const FREEZE: &str = "KFreezeRagdoll";
const PARAMS: &str = "KarmaParamsSkel";
const DISABLE: &str = "KDisableKarma";
const WAKE: &str = "KWake";
const FRAME: f32 = 1.0 / 60.0;
const SET: &str = "Launch";
const STOP: &str = "Freeze";
const SPEED: Vector = Vector::new(25.0, -50.0, 100.0);

fn two_part_rig(tag: &str) -> Rig {
    let mut rig = Rig::with_fields(tag, |p, actor, vector| {
        p.property(actor, "Physics", Ty::Byte, 0);
        for flag in TRACE_FLAGS {
            p.property(actor, flag.declared().name, Ty::Bool, 0);
        }
        p.property(actor, "KParams", Ty::Object, 0);
        let params = p.class(PARAMS, None);
        p.property(params, "KSkeleton", Ty::Name, 0);
        for (native, wrapper) in [(VELOCITY, SET), (FREEZE, STOP)] {
            let f = p.native_function(actor, native, 0);
            let call = p.function(actor, wrapper, 0);
            let mut script = Script::new().token(Token::FinalFunction).object(f);
            if native == VELOCITY {
                let arg = |p: &mut p2_test_package::PackageBuilder, owner| p.property(owner, "Velocity", Ty::Struct(vector), CPF_PARM);
                arg(p, f);
                script = script.token(Token::LocalVariable).object(arg(p, call));
            }
            p.script(call, script.token(Token::EndFunctionParms).return_void());
        }
    });
    let vm = &mut rig.vm;
    let xml = r#"<KARMA><ASSET id="probe" scale="1">
        <GEOMETRY id="box"><PRIMITIVE type="box"><DIMS>1,1,1</DIMS>
        <TM>1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1</TM></PRIMITIVE></GEOMETRY>
        <MODEL id="m" geometry="box" type="dynamics_and_geometry"></MODEL>
        <PART id="root" model="m"><TM>1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1</TM></PART>
        <PART id="tip" model="m"><TM>1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1</TM></PART>
    </ASSET></KARMA>"#;
    let asset = read_karma_assets(xml).unwrap().pop().unwrap();
    let skeleton = vm.intern(&asset.id);
    vm.karma.ragdolls.assets = Some([(asset.id.clone(), Arc::new(asset))].into_iter().collect());
    vm.karma.world = Some(World::with_threads(Vector::ZERO, 1));
    let class = vm.find_class(PACKAGE, PARAMS).unwrap();
    let params = vm.new_object(class, None);
    assert!(vm.store.set(params, KarmaParamsSkel::KSkeleton, Name(skeleton)));
    assert!(vm.store.set(rig.actor, Actor::KParams, Object(Some(params))));
    rig
}

fn run_command(rig: &mut Rig, command: &str) {
    let vm = &mut rig.vm;
    let class = vm.store.object(rig.actor).class.unwrap();
    let f = vm.find_function(class, command).unwrap().unwrap();
    let args = (command == SET).then_some(Value::Vector(SPEED));
    assert_eq!(vm.call(&f, Some(rig.actor), class, args).unwrap(), None);
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn skeletal_commands_require_an_initialized_ragdoll() {
    let mut rig = two_part_rig("skel-refusal");
    for (mesh, reason) in [(None, "No skeletal mesh."), (Some(rig.mesh), "Ragdoll not initialised.")] {
        assert!(rig.vm.store.set(rig.actor, Actor::Mesh, Object(mesh)));
        for (command, native) in [(SET, "KSetSkelVelocity"), (STOP, FREEZE)] {
            run_command(&mut rig, command);
            assert_eq!(rig.vm.diagnostics.log.pop(), Some(format!("(Karma:) {native}: {reason}")));
            assert!(rig.vm.karma.ragdolls.is_empty());
            assert!(rig.vm.ragdoll_box(rig.actor).is_none());
        }
    }
}

#[test]
fn skeletal_velocity_updates_every_part_without_waking_disabled_bodies() {
    let mut rig = two_part_rig("skel-speed");
    let actor = rig.actor;
    rig.vm.set_physics(actor, EPhysics::KarmaRagDoll, None).unwrap();
    let parts = rig.vm.karma.ragdolls.parts(actor).unwrap().to_vec();
    assert_eq!(parts.len(), 2);
    for action in [DISABLE, WAKE] {
        rig.call(action, &mut []);
        if action == WAKE {
            let world = rig.vm.karma.world.as_mut().unwrap();
            for &id in &parts {
                assert_eq!(world.velocity(id), Some(SPEED));
                world.set_velocity(id, Vector::ZERO);
            }
        }
        run_command(&mut rig, SET);
        let world = rig.vm.karma.world.as_ref().unwrap();
        for &id in &parts {
            assert_eq!(world.is_sleeping(id), action != WAKE);
            assert_eq!(world.part_motion(id), Some((SPEED, Vector::ZERO)));
        }
    }
}

#[test]
fn freezing_keeps_pose_and_bounds_until_reactivation() {
    let mut rig = two_part_rig("skel-freeze");
    let actor = rig.actor;
    rig.vm.set_physics(actor, EPhysics::KarmaRagDoll, None).unwrap();
    let parts = rig.vm.karma.ragdolls.parts(actor).unwrap().to_vec();
    let bounds = rig.vm.ragdoll_box(actor).unwrap();
    let pose = rig.vm.ragdoll_world_frames(actor).unwrap();
    run_command(&mut rig, STOP);
    assert_eq!(rig.vm.store.physics_of(actor), Some(EPhysics::KarmaRagDoll));
    rig.vm.ragdolls_before_step(vec![actor]);
    assert!(rig.vm.karma.ragdolls.parts(actor).is_none());
    for id in parts {
        assert!(!rig.vm.karma.actors.contains_key(&id));
        assert!(rig.vm.karma.world.as_ref().unwrap().pose(id).is_none());
    }
    assert_eq!(rig.vm.ragdoll_box(actor), Some(bounds));
    assert!(Arc::ptr_eq(&pose, &rig.vm.ragdoll_world_frames(actor).unwrap()));
    run_command(&mut rig, SET);
    assert!(rig.vm.diagnostics.log.last().unwrap().ends_with("Ragdoll not initialised."));
    rig.vm.set_physics(actor, EPhysics::None, None).unwrap();
    assert_eq!(rig.vm.ragdoll_box(actor), Some(bounds));
    rig.vm.set_physics(actor, EPhysics::KarmaRagDoll, None).unwrap();
    assert_eq!(rig.vm.karma.ragdolls.parts(actor).unwrap().len(), 2);
    assert!(!rig.vm.karma.ragdolls.frozen.contains_key(&actor));
}

fn traceable_ragdoll(tag: &str) -> (Rig, [BodyId; 2]) {
    let mut rig = two_part_rig(tag);
    for flag in TRACE_FLAGS {
        assert!(rig.vm.store.set(rig.actor, flag, Value::Bool(true)));
    }
    rig.vm.set_physics(rig.actor, EPhysics::KarmaRagDoll, None).unwrap();
    let parts = rig.vm.karma.ragdolls.parts(rig.actor).unwrap().try_into().unwrap();
    (rig, parts)
}

fn trace_along_x(rig: &mut Rig, y: f32) -> (Option<ObjectId>, Vector) {
    let [start, end] = [0.0, 20.0].map(|x| Value::Vector(Vector::new(x, y, 0.0)));
    let unset = Value::Vector(Vector::ZERO);
    let mut args = [unset.clone(), unset, end, start, Value::Bool(true)];
    let Some(Object(hit)) = rig.vm.call_native("Trace", None, &mut args).unwrap() else { panic!() };
    let Value::Vector(location) = args[0] else { panic!() };
    (hit, location)
}

#[test]
fn a_traced_impulse_wakes_a_still_ragdoll_and_moves_the_struck_bone() {
    for (tag, disabled) in [("skel-shot-asleep", false), ("skel-shot-disabled", true)] {
        let (mut rig, [root, tip]) = traceable_ragdoll(tag);
        if disabled {
            rig.call(DISABLE, &mut []);
        } else {
            let world = rig.vm.karma.world.as_mut().unwrap();
            for id in [root, tip] {
                world.sleep(id);
            }
        }
        let mut struck = Vector::ZERO;
        for (y, bone) in [(0.0, root), (6.0, tip)] {
            let (hit, location) = trace_along_x(&mut rig, y);
            assert_eq!(hit, Some(rig.actor), "{tag}");
            assert!((location - Vector::new(9.5, y, 0.0)).size() < 0.01, "{tag}: {location:?}");
            assert_eq!(rig.vm.karma.ragdolls.live[&rig.actor].last_hit, Some((bone, location)));
            struck = location;
        }
        let before = [root, tip].map(|id| rig.vm.karma.world.as_ref().unwrap().pose(id).unwrap());
        assert!(rig.vm.karma_tick(FRAME / 4.0).is_empty());
        assert!([root, tip].iter().all(|&id| rig.vm.karma.world.as_ref().unwrap().is_sleeping(id)));
        rig.call("KAddImpulse", &mut [Value::Vector(Vector::new(6000.0, 0.0, 0.0)), Value::Vector(struck)]);
        assert!(rig.vm.karma.ragdolls.live[&rig.actor].last_hit.is_none());
        assert!(rig.vm.karma_tick(FRAME / 4.0).is_empty());
        let world = rig.vm.karma.world.as_ref().unwrap();
        assert!(!world.is_sleeping(tip), "{tag}");
        assert_eq!([root, tip].map(|id| world.pose(id).unwrap()), before);
        assert!(rig.vm.karma_tick(FRAME).is_empty());
        let world = rig.vm.karma.world.as_ref().unwrap();
        assert!((world.pose(root).unwrap().0 - before[0].0).size() < 0.01, "{tag}");
        assert!(world.pose(tip).unwrap().0.x > before[1].0.x + 0.1, "{tag}");
    }
}

#[test]
fn a_rig_finishes_its_last_moving_step_before_caching_the_pose() {
    let (mut rig, parts) = traceable_ragdoll("skel-settle");
    let positions = |rig: &Rig| parts.map(|id| rig.vm.karma.world.as_ref().unwrap().pose(id).unwrap().0);
    rig.call(WAKE, &mut []);
    rig.call(VELOCITY, &mut [Value::Vector(Vector::new(0.0, 0.0, 5.0))]);
    assert!(rig.vm.karma_tick(FRAME / 4.0).is_empty());
    let settled = (0..40).any(|_| {
        rig.call(WAKE, &mut []);
        assert!(rig.vm.karma_tick(FRAME).is_empty());
        parts.iter().all(|&id| rig.vm.karma.world.as_ref().unwrap().is_sleeping(id))
    });
    assert!(settled);
    let first = positions(&rig);
    assert!(rig.vm.karma_tick(FRAME / 4.0).is_empty());
    let middle = rig.vm.ragdoll_world_frames(rig.actor).unwrap();
    assert!(rig.vm.karma_tick(FRAME).is_empty());
    let last = positions(&rig);
    let drawn = rig.vm.ragdoll_world_frames(rig.actor).unwrap();
    for i in 0..parts.len() {
        assert!(last[i].z - first[i].z > 0.05, "part {i} stopped without moving");
        assert!((Vector::from(drawn[i].origin) - last[i]).size() < 0.001, "part {i} drawn at {:?}, stopped at {:?}", drawn[i].origin, last[i]);
        let halfway = middle[i].origin[2];
        assert!(first[i].z < halfway && halfway < last[i].z);
    }
    assert!(rig.vm.karma_tick(FRAME).is_empty());
    assert!(Arc::ptr_eq(&drawn, &rig.vm.ragdoll_world_frames(rig.actor).unwrap()));
}

#[test]
fn a_missed_or_obstructed_trace_does_not_report_a_sleeping_ragdoll() {
    let (mut rig, parts) = traceable_ragdoll("skel-shot-miss");
    let actor = rig.actor;
    for id in parts {
        rig.vm.karma.world.as_mut().unwrap().sleep(id);
    }
    assert_eq!(trace_along_x(&mut rig, 6.0).0, Some(actor));
    assert_eq!(trace_along_x(&mut rig, 3.0), (None, Vector::ZERO));
    assert!(rig.vm.karma.ragdolls.live[&actor].last_hit.is_none());
    let class = rig.vm.store.object(actor).class.unwrap();
    let obstacle = rig.vm.new_object(class, None);
    for flag in TRACE_FLAGS {
        assert!(rig.vm.store.set(obstacle, flag, Value::Bool(true)));
    }
    for size in [Actor::CollisionRadius, Actor::CollisionHeight] {
        assert!(rig.vm.store.set(obstacle, size, Value::Float(1.0)));
    }
    rig.vm.store.set_vector(obstacle, Actor::Location, Vector::new(5.0, 6.0, 0.0));
    rig.vm.relocate(obstacle);
    assert_eq!(trace_along_x(&mut rig, 6.0).0, Some(obstacle));
    let world = rig.vm.karma.world.as_ref().unwrap();
    assert!(parts.iter().all(|&id| world.is_sleeping(id)));
}
