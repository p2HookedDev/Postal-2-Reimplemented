use super::EPhysics;
use crate::classes::{Actor, Controller, FPSController, FPSPawn, LevelInfo, Pawn};
use crate::enums::ENetMode;
use crate::{ObjectId, Value::{Bool, Byte, Float, Int, Object}, Vm};
use p2_script::flags::{CPF_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script};

const CONTROLLER: &str = "FPSController";
const PAWN: &str = "FPSPawn";
const PACKAGE: &str = "Fixture";

fn stasis_pair(tag: &str) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId, ObjectId) {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class("Actor", None);
    p.property(actor, Actor::LastRenderTime.declared().name, Ty::Float, 0);
    p.property(actor, Actor::Physics.declared().name, Ty::Byte, 0);
    p.property(actor, Actor::bStasis.declared().name, Ty::Bool, 0);
    let level = p.class("LevelInfo", Some(actor));
    p.object(level, "MapLevel");
    p.property(level, LevelInfo::NetMode.declared().name, Ty::Byte, 0);
    p.property(level, LevelInfo::TimeSeconds.declared().name, Ty::Float, 0);
    let pawn = p.class("Pawn", Some(actor));
    p.property(pawn, Pawn::Controller.declared().name, Ty::Object, 0);
    let fps = p.class(PAWN, Some(pawn));
    p.property(fps, FPSPawn::TimeTillStasis.declared().name, Ty::Float, 0);
    for field in [FPSPawn::bAllowStasis, FPSPawn::bSliderStasis] {
        p.property(fps, field.declared().name, Ty::Bool, 0);
    }
    let base = p.class("Controller", Some(actor));
    p.property(base, Controller::Pawn.declared().name, Ty::Object, 0);
    let controller = p.class(CONTROLLER, Some(base));
    p.property(controller, FPSController::bPendingStasis.declared().name, Ty::Bool, 0);
    let wake = p.int_property(controller, "Woken", 0);
    let event = p.function(controller, "ComeOutOfStasis", FUNC_EVENT);
    p.property(event, "bDontRenew", Ty::Bool, CPF_PARM);
    p.script(event, Script::new().set_instance_int(wake, 1).return_void());

    let mut vm = crate::save::callbacks::save_fixture(p, tag);
    let [id, pawn] = [CONTROLLER, PAWN].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    assert!(vm.store.set(id, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(id))));
    (vm, id, pawn)
}

#[test]
fn only_standalone_skips_the_controller_of_an_unseen_still_pawn() {
    let (mut vm, id, pawn) = stasis_pair("controller-stasis");
    assert!(vm.store.set(pawn, Actor::bStasis, Bool(true)));
    vm.advance_level_time(5.0);
    assert!(!vm.frozen(id));
    vm.advance_level_time(f32::EPSILON);
    assert_eq!(vm.level_seconds(), 5.0);
    for (physics, frozen) in [(EPhysics::Walking, false), (EPhysics::Rotating, true), (EPhysics::None, true)] {
        assert!(vm.store.set(pawn, Actor::Physics, Byte(physics as u8)));
        assert_eq!(vm.frozen(id), frozen);
    }
    for mode in [ENetMode::Client, ENetMode::DedicatedServer, ENetMode::ListenServer] {
        assert!(vm.store.set(vm.level().unwrap(), LevelInfo::NetMode, Byte(mode as u8)));
        assert!(!vm.frozen(id));
        assert!(vm.store.set(id, Actor::bStasis, Bool(true)));
        assert!(vm.frozen(id));
        assert!(vm.store.set(id, Actor::bStasis, Bool(false)));
    }
}

#[test]
fn fps_stasis_compares_rounded_deadlines_to_the_native_clock() {
    let (mut vm, id, pawn) = stasis_pair("fps-stasis");
    assert!(vm.store.set(pawn, FPSPawn::bAllowStasis, Bool(true)));
    assert!(vm.store.set(pawn, FPSPawn::TimeTillStasis, Float(0.25)));
    assert!(vm.store.set(pawn, Actor::LastRenderTime, Float(4.75)));
    vm.advance_level_time(5.0);
    assert!(vm.fps_pawn_tick(pawn, 0.25).unwrap());
    assert_eq!(vm.store.get(id, FPSController::bPendingStasis), Some(Bool(false)));
    vm.advance_level_time(f32::EPSILON);
    assert!(vm.fps_pawn_tick(pawn, 0.25).unwrap());
    assert_eq!(vm.store.get(id, FPSController::bPendingStasis), Some(Bool(true)));
    assert!(vm.store.set(id, Actor::bStasis, Bool(true)));
    assert!(!vm.fps_pawn_tick(pawn, 0.25).unwrap());
    assert_eq!(vm.store.get(id, "Woken"), Some(Int(0)));
    assert!(vm.store.set(pawn, Actor::LastRenderTime, Float(5.0)));
    for slider in [true, false] {
        assert!(vm.store.set(pawn, FPSPawn::bSliderStasis, Bool(slider)));
        assert!(!vm.fps_pawn_tick(pawn, 0.25).unwrap());
        assert_eq!(vm.store.get(id, "Woken"), Some(Int(i32::from(!slider))));
    }
}
