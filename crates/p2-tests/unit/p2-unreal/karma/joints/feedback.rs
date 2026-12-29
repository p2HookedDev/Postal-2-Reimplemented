use std::sync::Arc;

use p2_package::Loader;
use p2_physics::World;
use p2_script::flags::{CPF_OUT_PARM, CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::*;
use crate::classes::KHinge;
use crate::FunctionProfiling::{Off, On};

const FORCE: &str = "ReadForce";
const TORQUE: &str = "ReadTorque";
const UPDATE: &str = "Refresh";
const REPORTED: &str = "ReportedForce";
const SEED: Vector = Vector::new(13.0, -4.0, 27.0);
const STEP: f32 = 1.0 / 60.0;

type TestVm = Vm<Arc<Loader>>;

pub(super) fn declare_calls(p: &mut PackageBuilder, constraint: i32, hinge: i32) {
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let ty = Ty::Struct(vector);
    for (getter, entry) in [("KGetConstraintForce", FORCE), ("KGetConstraintTorque", TORQUE)] {
        let native = p.native_function(constraint, getter, 0);
        p.property(native, "Load", ty, CPF_PARM | CPF_OUT_PARM);
        let caller = p.function(hinge, entry, 0);
        let value = p.property(caller, "Seed", ty, CPF_PARM);
        p.property(caller, "ReturnValue", ty, CPF_PARM | CPF_RETURN_PARM);
        p.script(caller, Script::new().token(Token::FinalFunction).object(native)
            .token(Token::LocalVariable).object(value).token(Token::EndFunctionParms)
            .token(Token::Return).token(Token::LocalVariable).object(value));
    }
    let update = p.native_function(constraint, "KUpdateConstraintParams", 0);
    let caller = p.function(hinge, UPDATE, 0);
    p.script(caller, Script::new().token(Token::FinalFunction).object(update).token(Token::EndFunctionParms).return_void());
    p.property(constraint, "KForceThreshold", Ty::Float, 0);
    let reported = p.property(hinge, REPORTED, Ty::Float, 0);
    let event = p.function(hinge, "KForceExceed", p2_script::flags::FUNC_EVENT);
    let magnitude = p.property(event, "ForceMag", Ty::Float, CPF_PARM);
    p.script(event, Script::new().token(Token::Let).token(Token::InstanceVariable).object(reported)
        .token(Token::LocalVariable).object(magnitude).return_void());
}

fn hinge_call(vm: &mut TestVm, joint: ObjectId, entry: &str) -> Option<Value> {
    let class = vm.store.object(joint).class.unwrap();
    let f = vm.find_function(class, entry).unwrap().unwrap();
    let value = vm.call(&f, Some(joint), class, (entry != UPDATE).then_some(Value::Vector(SEED))).unwrap();
    assert!(vm.diagnostics.missing_natives.is_empty());
    value
}

fn script_load(vm: &mut TestVm, joint: ObjectId) -> [Vector; 2] {
    [FORCE, TORQUE].map(|entry| {
        let Some(Value::Vector(v)) = hinge_call(vm, joint, entry) else { panic!("missing {entry}") };
        v
    })
}

fn attach_hinge(vm: &mut TestVm, joint: ObjectId, gravity: Vector) {
    let mut world = World::with_threads(gravity, 1);
    let first = world.add_body(&test_body());
    let frame = JointFrame { anchor: Vector::ZERO, axes: [Vector::new(0.0, 1.0, 0.0), Vector::new(0.0, 0.0, 1.0)] };
    let kind = JointKind::Hinge(HingeDrive::Free);
    let id = world.add_joint(&PlacedJoint { first, second: None, frames: [frame; 2], kind, collision: JointCollision::Kept });
    vm.karma.world = Some(world);
    vm.karma.joints.insert(joint, id);
}

#[test]
fn missing_constraints_preserve_outputs_and_live_ones_report_first_body_loads() {
    let (mut vm, joint) = hinge_vm("constraint-loads");
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert_eq!(hinge_call(&mut vm, joint, UPDATE), None);
        assert_eq!(script_load(&mut vm, joint), [SEED; 2]);
        attach_hinge(&mut vm, joint, Vector::new(0.0, 0.0, -950.0));
        assert_eq!(script_load(&mut vm, joint), [Vector::ZERO; 2]);
        let id = vm.karma.joints[&joint];
        for _ in 0..15 {
            vm.karma.world.as_mut().unwrap().step(STEP);
        }
        let [force, torque] = script_load(&mut vm, joint);
        assert!((force - Vector::new(0.0, 0.0, 950.0)).size() < 1.0, "{force:?}");
        assert!(torque.size() < 0.01, "{torque:?}");
        vm.karma.world.as_mut().unwrap().remove_joint(id);
        assert_eq!(script_load(&mut vm, joint), [SEED; 2]);
        vm.karma.joints.remove(&joint);
    }
}

#[test]
fn force_event_uses_a_strict_threshold_in_karma_units() {
    let (mut vm, joint) = hinge_vm("constraint-threshold");
    attach_hinge(&mut vm, joint, Vector::new(0.0, 0.0, -950.0));
    for _ in 0..15 {
        vm.karma.world.as_mut().unwrap().step(STEP);
    }
    let magnitude = script_load(&mut vm, joint)[0].size() / 50.0;
    assert!((magnitude - 19.0).abs() < 0.02);
    for (threshold, expected) in [(magnitude, 0.0), (magnitude - 0.01, magnitude)] {
        assert!(vm.store.set(joint, classes::KConstraint::KForceThreshold, Value::Float(threshold)));
        assert!(vm.karma_joint_forces().is_empty());
        assert_eq!(vm.store.get(joint, REPORTED), Some(Value::Float(expected)));
    }
}

#[test]
fn hinge_refresh_keeps_the_motor_in_script_torque_when_the_spring_engages() {
    let (mut vm, joint) = hinge_vm("constraint-motor");
    attach_hinge(&mut vm, joint, Vector::ZERO);
    for (key, value) in [(KHinge::KDesiredAngVel, 65536.0), (KHinge::KMaxTorque, 2.0), (KHinge::KStiffness, 0.001)] {
        assert!(vm.store.set(joint, key, Value::Float(value)));
    }
    for mode in [EHingeType::Motor, EHingeType::Springy, EHingeType::Normal] {
        assert!(vm.store.set(joint, KHinge::KHingeType, Value::Byte(mode as u8)));
        assert_eq!(hinge_call(&mut vm, joint, UPDATE), None);
        vm.karma.world.as_mut().unwrap().step(STEP);
        let [force, torque] = script_load(&mut vm, joint);
        assert!(force.size() < 0.01, "{force:?}");
        assert!((torque - Vector::new(0.0, 100.0, 0.0)).size() < 0.1, "{mode:?} {torque:?}");
    }
    assert!(vm.store.set(joint, KHinge::KMaxTorque, Value::Float(0.0)));
    assert!(vm.store.set(joint, KHinge::KHingeType, Value::Byte(EHingeType::Motor as u8)));
    assert_eq!(hinge_call(&mut vm, joint, UPDATE), None);
    vm.karma.world.as_mut().unwrap().step(STEP);
    assert!(script_load(&mut vm, joint)[1].size() < 0.01);
}
