use super::*;
use crate::FunctionProfiling::{Off, On};
use crate::classes::{Actor, Controller, LevelInfo, Pawn};
use PropertyType as Ty;

const PACKAGE: &str = "Fixture";
const PAWN: &str = "Pawn";
const CONTROLLER: &str = "Controller";
const LEVEL: &str = "LevelInfo";
const HEALTH: &str = "Health";
const AIM: &str = "Aim";
const ENTRY: &str = "PickIntoHeight";
const PICK: u16 = 531;
const ANY: u16 = 534;

fn sight_package(index: u16) -> PackageBuilder {
    let (mut p, actor, _, v) = engine::trace_package();
    p.property(actor, "bWorldGeometry", Ty::Bool, 0);
    let body = p.class(PAWN, Some(actor));
    p.property(body, HEALTH, Ty::Int, 0);
    let eye = p.property(body, "EyeHeight", Ty::Float, 0);
    let base = p.property(body, "BaseEyeHeight", Ty::Float, 0);
    let info = p.class(LEVEL, Some(actor));
    p.property(info, "ControllerList", Ty::Object, 0);
    let controller = p.class(CONTROLLER, Some(actor));
    p.property(controller, PAWN, Ty::Object, 0);
    p.property(controller, "nextController", Ty::Object, 0);
    let aim = p.property(controller, AIM, Ty::Float, 0);
    let (native, height) = if index == PICK { ("PickTarget", eye) } else { ("PickAnyTarget", base) };
    let pick = p.native_function(controller, native, index);
    for field in ["BestAim", "BestDist"] {
        p.property(pick, field, Ty::Float, CPF_PARM | CPF_OUT_PARM);
    }
    for field in ["FireDir", "ProjStart"] {
        p.property(pick, field, v, CPF_PARM);
    }
    p.property(pick, "ReturnValue", Ty::Object, CPF_PARM | CPF_RETURN_PARM);
    let f = p.function(controller, ENTRY, 0);
    let dest = p.property(f, "Destination", Ty::Object, CPF_PARM);
    p.script(f, Script::new().token(Token::Return).byte(0x62).byte(index as u8)
        .token(Token::InstanceVariable).object(aim)
        .token(Token::Context).token(Token::LocalVariable).object(dest)
        .word(5).byte(4).token(Token::InstanceVariable).object(height)
        .token(Token::VectorConst).int(1.0_f32.to_bits() as i32).int(0).int(0)
        .token(Token::VectorConst).int(0).int(0).int(0).token(Token::EndFunctionParms));
    p
}

#[test]
fn earlier_distance_writes_can_change_later_sight_lines() {
    for index in [PICK, ANY] {
        let (mut vm, object, blocker) = fixture(sight_package(index), &format!("sight-{index}"));
        let controller = vm.find_class(PACKAGE, CONTROLLER).unwrap();
        let body = vm.find_class(PACKAGE, PAWN).unwrap();
        let level = vm.find_class(PACKAGE, LEVEL).unwrap();
        let info = vm.new_object(level, None);
        vm.level = Some(info);
        let this = vm.new_object(controller, None);
        let [mine, separate] = [(); 2].map(|()| vm.new_object(body, None));
        assert!(vm.store.set(this, Controller::Pawn, Object(Some(mine))));
        for flag in [Actor::bWorldGeometry, Actor::bCollideActors, Actor::bBlockZeroExtentTraces] {
            assert!(vm.store.set(blocker, flag, Bool(true)));
        }
        assert!(vm.store.set(blocker, Actor::Location, vector(100.0, 0.0, 0.0)));
        assert!(vm.store.set(blocker, Actor::CollisionRadius, Float(10.0)));
        assert!(vm.store.set(blocker, Actor::CollisionHeight, Float(10.0)));
        let [first, second] = [vector(80.0, 60.0, 0.0), vector(200.0, 0.0, 0.0)].map(|at| {
            let target = vm.new_object(if index == PICK { body } else { object }, None);
            assert!(vm.store.set(target, Actor::Location, at));
            assert!(vm.store.set(target, Actor::bProjTarget, Bool(true)));
            if index == PICK {
                assert!(vm.store.set(target, HEALTH, Int(100)));
            }
            target
        });
        let [a, b] = [first, second].map(|target| {
            let c = vm.new_object(controller, None);
            assert!(vm.store.set(c, Controller::Pawn, Object(Some(target))));
            c
        });
        assert!(vm.store.set(info, LevelInfo::ControllerList, Object(Some(a))));
        assert!(vm.store.set(a, Controller::nextController, Object(Some(b))));
        let f = vm.find_function(controller, ENTRY).unwrap().unwrap();
        let height = if index == PICK { Pawn::EyeHeight } else { Pawn::BaseEyeHeight };
        vm.diagnostics.count_work = true;
        for mode in [Off, On] {
            vm.profile_functions(mode);
            for dest in [separate, mine].into_iter().chain((index == PICK).then_some(second)) {
                assert!(vm.store.set(this, AIM, Float(0.5)));
                assert!(vm.store.set(mine, height, Float(0.0)));
                if index == PICK {
                    assert!(vm.store.set(second, height, Float(0.0)));
                }
                let result = vm.call(&f, Some(this), controller, [Object(Some(dest))]).unwrap();
                let (winner, aim, distance) = if dest == separate { (first, 0.8, 100.0) } else { (second, 1.0, 200.0) };
                assert_eq!(result, Some(Object(Some(winner))), "index {index} destination {dest:?}");
                assert_eq!(vm.store.get(this, AIM), Some(Float(aim)));
                assert_eq!(vm.store.get(dest, height), Some(Float(distance)));
                let traces = if dest == mine { 2 } else { 3 };
                assert!(vm.take_work_counts().contains(&("trace", traces)));
            }
        }
        assert!(vm.diagnostics.missing_natives.is_empty());
    }
}
