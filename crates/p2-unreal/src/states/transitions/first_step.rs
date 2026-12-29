use p2_math::Vector;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM, FUNC_NATIVE};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::{BEGIN, CONTROLLER, PACKAGE, PAWN, TRACE, load, package, record};
use crate::classes::{Actor, Controller, FPSPawn, NavigationPoint, Pawn};
use crate::{FunctionProfiling, NameId, Value};

const POINT: &str = "NavigationPoint";
const MARKER: &str = "Marker";
const REPLACEMENT: &str = "Replacement";
const NEW_GOAL: &str = "NewGoal";
const HIT_GOAL: &str = "HitGoal";
const HIT_DEST: &str = "HitDest";
const SEEN: &str = "Seen";
const ACTION: &str = "Action";
const MOVES: [(&str, u16, &str); 4] = [
    ("MoveTo", 500, "To"), ("MoveToWithRadius", 1275, "ToRadius"),
    ("MoveToward", 502, "Toward"), ("MoveTowardWithRadius", 1277, "TowardRadius"),
];

fn movement_package() -> PackageBuilder {
    let (mut p, base, history) = package();
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let vector = Ty::Struct(vector);
    let pawn = p.class(PAWN, None);
    let point = p.class(POINT, None);
    p.class(MARKER, None);
    for class in [pawn, point] {
        p.property(class, "Location", vector, 0);
    }
    p.property(pawn, "Acceleration", vector, 0);
    p.property(pawn, "bIsWalking", Ty::Bool, 0);
    for field in ["CollisionRadius", "AccelRate", "NextPathRadius", "PathCheckTimeActor", "PathCheckTimePoint"] {
        p.property(pawn, field, Ty::Float, 0);
    }
    p.property(point, "bSpecialMove", Ty::Bool, 0);
    let owner = p.class(CONTROLLER, Some(base));
    let body = p.property(owner, PAWN, Ty::Object, 0);
    let target = p.property(owner, "MoveTarget", Ty::Object, 0);
    let destination = p.property(owner, "Destination", vector, 0);
    let radius = p.property(owner, "TargetRadius", Ty::Float, 0);
    p.property(owner, "MoveTimer", Ty::Float, 0);
    let goal = p.property(point, NEW_GOAL, Ty::Object, 0);
    for class in [pawn, point] {
        let controller = p.property(class, CONTROLLER, Ty::Object, 0);
        let replacement = p.property(class, REPLACEMENT, Ty::Object, 0);
        let code = Script::new().token(Token::Let).context_field(controller, body, 4).token(Token::InstanceVariable).object(replacement);
        if class == pawn {
            let walk = p.function(pawn, "SetWalking", 0);
            p.property(walk, "Walking", Ty::Bool, CPF_PARM);
            p.script(walk, code.token(Token::Return).token(Token::Nothing));
        } else {
            let prepare = p.function(point, "SuggestMovePreparation", 0);
            p.property(prepare, "Other", Ty::Object, CPF_PARM);
            let code = code.token(Token::Let).context_field(controller, target, 4).token(Token::InstanceVariable).object(goal);
            let code = code.token(Token::Let).context_field(controller, destination, 12).token(Token::VectorConst).int(64.0_f32.to_bits() as i32).int(0).int(0);
            let code = code.token(Token::Let).context_field(controller, radius, 4).token(Token::FloatConst).int(80.0_f32.to_bits() as i32);
            p.script(prepare, code.token(Token::Return).token(Token::True));
        }
    }
    let hit_goal = p.property(owner, HIT_GOAL, Ty::Object, 0);
    let hit_dest = p.property(owner, HIT_DEST, vector, 0);
    let seen = p.property(owner, SEEN, Ty::Bool, 0);
    let action = p.int_property(owner, ACTION, 0);
    let check = p.function(owner, "InLatentExecution", FUNC_NATIVE);
    p.int_property(check, "Number", CPF_PARM);
    p.property(check, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    let hit = p.function(owner, "HitPathGoal", 0);
    let goal = p.property(hit, "Goal", Ty::Object, CPF_PARM);
    let dest = p.property(hit, "Dest", vector, CPF_PARM);
    let code = Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(seen)
        .token(Token::FinalFunction).object(check).token(Token::InstanceVariable).object(action).token(Token::EndFunctionParms)
        .token(Token::Let).token(Token::InstanceVariable).object(hit_goal).token(Token::LocalVariable).object(goal)
        .token(Token::Let).token(Token::InstanceVariable).object(hit_dest).token(Token::LocalVariable).object(dest);
    p.script(hit, record(code, history, 1).token(Token::Return).token(Token::Nothing));
    let begin = p.name(BEGIN);
    for (name, index, state) in MOVES {
        let movement = p.native_function(owner, name, index);
        let active = p.state(owner, state);
        let code = Script::new().token(Token::FinalFunction).object(movement);
        let code = if matches!(index, 502 | 1277) {
            p.property(movement, "NewTarget", Ty::Object, CPF_PARM);
            code.token(Token::InstanceVariable).object(target)
        } else {
            p.property(movement, "NewDestination", vector, CPF_PARM);
            code.token(Token::VectorConst).int(0).int(128.0_f32.to_bits() as i32).int(0)
        };
        p.script(active, record(code.token(Token::EndFunctionParms), history, 2).token(Token::Stop).label_table(&[(begin, 0)]));
    }
    p
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change { Walking, Arrival, Detach }

#[test]
fn first_step_follows_walking_and_preparation_callbacks() {
    let mut vm = load(&movement_package(), "movement-first-step");
    let [bot, body, node, marker] = [CONTROLLER, PAWN, POINT, MARKER].map(|name| vm.find_class(PACKAGE, name).unwrap());
    for mode in [FunctionProfiling::Off, FunctionProfiling::On] {
        vm.profile_functions(mode);
        for (name, index, state) in MOVES {
            let state = vm.intern(state);
            let targeted = matches!(index, 502 | 1277);
            let radius = matches!(index, 1275 | 1277);
            for change in [Change::Walking, Change::Arrival, Change::Detach] {
                let [owner, old, new, point, goal] = [bot, body, body, node, marker].map(|class| vm.new_object(class, None));
                let walking = change == Change::Walking || !targeted;
                let arrival = change == Change::Arrival;
                let detached = change == Change::Detach;
                let replacement = (!detached).then_some(new);
                let (moving, still) = if radius { (old, new) } else { (new, old) };
                for pawn in [old, new] {
                    assert!(vm.store.set(pawn, Pawn::Controller, Value::Object(Some(owner))));
                    assert!(vm.store.set(pawn, Pawn::AccelRate, Value::Float(96.0)));
                    assert!(vm.store.set(pawn, Pawn::NextPathRadius, Value::Float(42.0)));
                }
                if arrival {
                    vm.store.set_vector(still, Actor::Location, Vector::new(-512.0, 0.0, 0.0));
                    assert!(vm.store.set(moving, Actor::CollisionRadius, Value::Float(68.0)));
                    if !targeted {
                        vm.store.set_vector(moving, Actor::Location, Vector::new(0.0, 112.0, 0.0));
                    }
                }
                assert!(vm.store.set(old, FPSPawn::PathCheckTimeActor, Value::Float(7.0)));
                assert!(vm.store.set(old, FPSPawn::PathCheckTimePoint, Value::Float(8.0)));
                assert!(vm.store.set(old, Pawn::bIsWalking, Value::Bool(walking)));
                assert!(vm.store.set(if walking { old } else { point }, REPLACEMENT, Value::Object(replacement)));
                assert!(vm.store.set(point, NavigationPoint::bSpecialMove, Value::Bool(!walking)));
                assert!(vm.store.set(point, CONTROLLER, Value::Object(Some(owner))));
                assert!(vm.store.set(point, NEW_GOAL, Value::Object(Some(goal))));
                vm.store.set_vector(point, Actor::Location, Vector::new(0.0, 128.0, 0.0));
                assert!(vm.store.set(owner, Controller::Pawn, Value::Object(Some(old))));
                assert!(vm.store.set(owner, Controller::MoveTarget, Value::Object(Some(point))));
                assert!(vm.store.set(owner, ACTION, Value::Int(i32::from(index) + 1)));
                vm.init_execution(owner);
                vm.goto_state(owner, state, NameId::NONE).unwrap();
                vm.tick(owner, 0.125).unwrap();
                assert_eq!(vm.store.get(owner, Controller::Pawn), Some(Value::Object(replacement)), "{name}");
                assert_eq!(vm.store.get(old, Pawn::NextPathRadius), Some(Value::Float(42.0)), "{name}");
                if detached {
                    assert_eq!(vm.store.vector(old, Actor::Acceleration), Vector::ZERO);
                    assert_eq!(vm.store.get(owner, SEEN), Some(Value::Bool(false)));
                    assert_eq!(vm.script.states.of(owner).unwrap().latent_move.is_some(), targeted);
                    vm.tick(owner, 0.125).unwrap();
                    assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(2)));
                    continue;
                }
                assert_eq!(vm.store.get(new, Pawn::NextPathRadius), Some(Value::Float(0.0)), "{name}");
                if radius {
                    assert_eq!(vm.store.get(owner, Controller::MoveTimer), Some(Value::Float(if targeted { 7.0 } else { 8.0 })));
                }
                assert_eq!(vm.store.get(owner, TRACE), Some(Value::Int(i32::from(arrival))), "{name}");
                assert_eq!(vm.store.get(owner, SEEN), Some(Value::Bool(arrival)), "{name}");
                if arrival {
                    let dest = if targeted { Vector::new(64.0, 0.0, 0.0) } else { Vector::new(0.0, 128.0, 0.0) };
                    assert_eq!(vm.store.vector(owner, HIT_DEST), dest, "{name}");
                    assert_eq!(vm.store.get(owner, HIT_GOAL), Some(Value::Object(targeted.then_some(goal))), "{name}");
                } else {
                    assert_eq!(vm.store.vector(moving, Actor::Acceleration), Vector::new(0.0, 96.0, 0.0), "{name}");
                    assert_eq!(vm.store.vector(still, Actor::Acceleration), Vector::ZERO, "{name}");
                }
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
