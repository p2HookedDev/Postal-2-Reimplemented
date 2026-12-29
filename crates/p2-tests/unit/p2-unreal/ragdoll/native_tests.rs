use std::sync::Arc;

use p2_assets::read_karma_assets;
use p2_math::Vector;
use p2_physics::World;
use p2_script::flags::CPF_PARM;
use p2_test_package::{PropertyType as Ty, Script, token::Token};

use crate::bones::controls::{PACKAGE, Rig};
use crate::classes::{Actor, KarmaParamsSkel};
use crate::enums::EPhysics;
use crate::Value::{self, Name, Object};

const VELOCITY: &str = "KSetSkelVel";
const FREEZE: &str = "KFreezeRagdoll";
const PARAMS: &str = "KarmaParamsSkel";
const SET: &str = "Launch";
const STOP: &str = "Freeze";
const SPEED: Vector = Vector::new(25.0, -50.0, 100.0);

fn two_part_rig(tag: &str) -> Rig {
    let mut rig = Rig::with_fields(tag, |p, actor, vector| {
        p.property(actor, "Physics", Ty::Byte, 0);
        p.property(actor, "bCollideActors", Ty::Bool, 0);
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
    const WAKE: &str = "KWake";
    for action in ["KDisableKarma", WAKE] {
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
