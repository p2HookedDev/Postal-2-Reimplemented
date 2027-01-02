use p2_math::Vector;
use p2_script::flags::CPF_PARM;
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::{BEGIN, CONTROLLER, PACKAGE, PAWN, TRACE, load, record, transition_package};
use crate::classes::{Actor, Controller, FPSController, FPSPawn, NavigationPoint, Pawn, PhysicsVolume};
use crate::{FunctionProfiling, NameId, Value};

mod ladder;

const POINT: &str = "NavigationPoint";
const VOLUME: &str = "PhysicsVolume";
const MARKER: &str = "Marker";
const REPLACEMENT: &str = "Replacement";
const NEW_GOAL: &str = "NewGoal";
const HIT_GOAL: &str = "HitGoal";
const HIT_DEST: &str = "HitDest";
const SEEN: &str = "Seen";
const ACTION: &str = "Action";
const RETARGET: &str = "Retarget";
const MOVES: [(&str, u16, &str); 4] = [
    ("MoveTo", 500, "To"), ("MoveToWithRadius", 1275, "ToRadius"),
    ("MoveToward", 502, "Toward"), ("MoveTowardWithRadius", 1277, "TowardRadius"),
];

fn movement_package() -> PackageBuilder {
    let (mut p, base, history) = transition_package("Actor");
    let level = p.class("LevelInfo", Some(base));
    p.property(level, CONTROLLER, Ty::Object, 0);
    p.object(level, "MapLevel");
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let vector = Ty::Struct(vector);
    let volume = p.class(VOLUME, Some(base));
    p.property(volume, PhysicsVolume::bWaterVolume.declared().name, Ty::Bool, 0);
    p.property(base, Actor::PhysicsVolume.declared().name, Ty::Object, 0);
    let pawn = p.class(PAWN, Some(base));
    p.property(pawn, Pawn::DesiredSpeed.declared().name, Ty::Float, 0);
    p.property(pawn, Pawn::bCanSwim.declared().name, Ty::Bool, 0);
    let point = p.class(POINT, Some(base));
    p.class(MARKER, Some(base));
    p.property(base, Actor::Location.declared().name, vector, 0);
    p.property(pawn, "Acceleration", vector, 0);
    p.property(pawn, "bIsWalking", Ty::Bool, 0);
    for field in ["AccelRate", "NextPathRadius", "PathCheckTimeActor", "PathCheckTimePoint"] {
        p.property(pawn, field, Ty::Float, 0);
    }
    p.property(point, "bSpecialMove", Ty::Bool, 0);
    let owner = p.class(CONTROLLER, Some(base));
    p.property(owner, Controller::bAdjusting.declared().name, Ty::Bool, 0);
    p.property(owner, Controller::AdjustLoc.declared().name, vector, 0);
    let redirect = p.property(owner, REPLACEMENT, Ty::Object, 0);
    let body = p.property(owner, PAWN, Ty::Object, 0);
    let target = p.property(owner, "MoveTarget", Ty::Object, 0);
    let destination = p.property(owner, "Destination", vector, 0);
    let radius = p.property(owner, "TargetRadius", Ty::Float, 0);
    p.property(owner, Controller::MoveTimer.declared().name, Ty::Float, 0);
    p.property(owner, Controller::bPreparingMove.declared().name, Ty::Bool, 0);
    let goal = p.property(point, NEW_GOAL, Ty::Object, 0);
    for class in [pawn, point] {
        let controller = p.property(class, CONTROLLER, Ty::Object, 0);
        let replacement = p.property(class, REPLACEMENT, Ty::Object, 0);
        let code = Script::new().token(Token::Let).context_field(controller, body, 4).token(Token::InstanceVariable).object(replacement);
        if class == pawn {
            ladder::declare_ladder_exit(&mut p, base, pawn, point, owner, controller);
            let walk = p.function(pawn, "SetWalking", 0);
            p.property(walk, "Walking", Ty::Bool, CPF_PARM);
            let change = p.property(pawn, super::REDIRECT, Ty::Bool, 0);
            let closed = p.name(super::CLOSED) as i32;
            let jump = |s: Script| s.native(113).token(Token::NameConst).object(closed).token(Token::EndFunctionParms);
            let code = super::if_field(code, change, |s| jump(s.token(Token::Context).token(Token::InstanceVariable).object(controller)
                .word(jump(Script::new()).offset() as u16).byte(0)));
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
    let check = super::declare_latent_check(&mut p, owner);
    let hit = p.function(owner, "HitPathGoal", 0);
    let goal = p.property(hit, "Goal", Ty::Object, CPF_PARM);
    let dest = p.property(hit, "Dest", vector, CPF_PARM);
    let code = Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(seen)
        .token(Token::FinalFunction).object(check).token(Token::InstanceVariable).object(action).token(Token::EndFunctionParms)
        .token(Token::Let).token(Token::InstanceVariable).object(hit_goal).token(Token::LocalVariable).object(goal)
        .token(Token::Let).token(Token::InstanceVariable).object(hit_dest).token(Token::LocalVariable).object(dest);
    let code = record(code, history, 1);
    let code = super::if_field(code, redirect, |s| s
        .token(Token::Let).token(Token::InstanceVariable).object(body).token(Token::InstanceVariable).object(redirect)
        .token(Token::Let).token(Token::InstanceVariable).object(radius).token(Token::FloatConst).int(160.0_f32.to_bits() as i32));
    let retarget = p.property(owner, RETARGET, Ty::Bool, 0);
    let next = p.property(owner, NEW_GOAL, Ty::Object, 0);
    let change = p.property(owner, super::REDIRECT, Ty::Bool, 0);
    let closed = p.state(owner, super::CLOSED);
    let name = p.name(super::CLOSED);
    let code = super::if_field(code, retarget, |s| s.token(Token::Let).token(Token::InstanceVariable).object(target)
        .token(Token::InstanceVariable).object(next));
    let code = super::if_field(code, change, |s| s.native(113).token(Token::NameConst).object(name as i32).token(Token::EndFunctionParms));
    p.script(hit, code.return_void());
    let begin = p.name(BEGIN);
    let entered = record(Script::new(), history, 3).sleep(0.0);
    p.script(closed, record(entered, history, 4).token(Token::Stop).label_table(&[(begin, 0)]));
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
                    assert_eq!(matches!(vm.script.states.of(owner).unwrap().latent, crate::states::Latent::Move(_)), targeted);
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

#[test]
fn a_state_change_from_set_walking_keeps_the_new_state_waiting_for_the_move() {
    use Value::{Bool, Float, Int, Object};

    let mut vm = load(&movement_package(), "movement-walking-redirect");
    let [owner, pawn] = [CONTROLLER, PAWN].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    assert!(vm.store.set(owner, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(owner))));
    assert!(vm.store.set(pawn, REPLACEMENT, Object(Some(pawn))));
    assert!(vm.store.set(pawn, Pawn::bIsWalking, Bool(true)));
    assert!(vm.store.set(pawn, super::REDIRECT, Bool(true)));
    let [moving, closed] = [MOVES[0].2, super::CLOSED].map(|name| vm.intern(name));
    vm.init_execution(owner);
    vm.goto_state(owner, moving, NameId::NONE).unwrap();
    for (expire, action, trace) in [(false, 501, 0), (true, 384, 3), (false, 0, 34), (false, 0, 34)] {
        if expire {
            assert!(vm.store.set(owner, Controller::MoveTimer, Float(-1.0)));
        }
        vm.tick(owner, 0.125).unwrap();
        assert_eq!(vm.state_name(owner), closed);
        assert_eq!(vm.store.get(owner, Controller::Pawn), Some(Object(Some(pawn))));
        assert_eq!(vm.store.get(owner, TRACE), Some(Int(trace)));
        assert_eq!(vm.call_native(super::IN_LATENT, Some(owner), &mut [Int(action)]).unwrap(), Some(Bool(true)), "{trace}");
    }
}

fn started_move(index: u16, state: &str, case: &str) -> (crate::Vm<std::sync::Arc<p2_package::Loader>>, crate::ObjectId, Vector) {
    use crate::save::callbacks::save_fixture;
    use Value::{Int, Object};

    let mut vm = save_fixture(movement_package(), &format!("move-{case}-{state}"));
    let [bot, body, marker] = [CONTROLLER, PAWN, MARKER].map(|key| vm.find_class(PACKAGE, key).unwrap());
    let [owner, pawn, goal] = [bot, body, marker].map(|class| vm.new_object(class, None));
    let destination = Vector::new(0.0, 128.0, 0.0);
    vm.store.set_vector(goal, Actor::Location, destination);
    assert!(vm.store.set(vm.level().unwrap(), CONTROLLER, Object(Some(owner))));
    assert!(vm.store.set(owner, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(owner, Controller::MoveTarget, Object(Some(goal))));
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(owner))));
    assert!(vm.store.set(owner, ACTION, Int(i32::from(index) + 1)));
    vm.init_execution(owner);
    let state = vm.intern(state);
    vm.goto_state(owner, state, NameId::NONE).unwrap();
    vm.tick(owner, 0.125).unwrap();
    (vm, owner, destination)
}

#[test]
fn adjustment_callback_changes_the_final_step_in_the_same_poll() {
    use Value::{Bool, Float, Int, Object};

    for (name, index, state) in MOVES {
        let (mut vm, id, destination) = started_move(index, state, "adjust");
        let class = vm.find_class(PACKAGE, PAWN).unwrap();
        let replacement = vm.new_object(class, None);
        let radius = matches!(index, 1275 | 1277);
        let at = if radius { Vector::new(0.0, -512.0, 0.0) } else { destination };
        vm.store.set_vector(replacement, Actor::Location, at);
        assert!(vm.store.set(replacement, Pawn::Controller, Object(Some(id))));
        assert!(vm.store.set(id, REPLACEMENT, Object(Some(replacement))));
        assert!(vm.store.set(id, Controller::MoveTimer, Float(1.0)));
        assert!(vm.store.set(id, Controller::bAdjusting, Bool(true)));
        vm.store.set_vector(id, Controller::AdjustLoc, Vector::new(512.0, 0.0, 0.0));
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.store.get(id, TRACE), Some(Int(0)));
        assert_eq!(vm.store.get(id, Controller::bAdjusting), Some(Bool(true)));
        vm.store.set_vector(id, Controller::AdjustLoc, Vector::ZERO);
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.store.get(id, Controller::Pawn), Some(Object(Some(replacement))));
        assert_eq!(vm.store.get(id, FPSController::TargetRadius), Some(Float(160.0)));
        assert_eq!(vm.store.get(id, Controller::bAdjusting), Some(Bool(false)));
        assert_eq!(vm.store.get(id, TRACE), Some(Int(112)), "{name}");
        assert_eq!(vm.store.vector(id, HIT_DEST), destination);
    }
}

#[test]
fn arrival_applies_speed_and_water_checks_to_the_pawn_left_by_hit_path_goal() {
    use Value::{Bool, Float, Int, Object};

    for (name, index, state) in MOVES.into_iter().filter(|(_, index, _)| matches!(index, 502 | 1277)) {
        let (mut vm, id, _) = started_move(index, state, "water");
        let Some(Object(Some(original))) = vm.store.get(id, Controller::Pawn) else { panic!() };
        let [body, volume] = [PAWN, VOLUME].map(|key| vm.find_class(PACKAGE, key).unwrap());
        let [replacement, goal, water] = [body, body, volume].map(|class| vm.new_object(class, None));
        assert!(vm.store.set(id, Controller::MoveTarget, Object(Some(goal))));
        assert!(vm.store.set(id, Controller::MoveTimer, Float(1.0)));
        assert!(vm.store.set(id, REPLACEMENT, Object(Some(replacement))));
        assert!(vm.store.set(original, Pawn::DesiredSpeed, Float(0.75)));
        assert!(vm.store.set(original, Pawn::bCanSwim, Bool(true)));
        assert!(vm.store.set(replacement, Pawn::Controller, Object(Some(id))));
        assert!(vm.store.set(goal, Actor::PhysicsVolume, Object(Some(water))));
        assert!(vm.store.set(water, PhysicsVolume::bWaterVolume, Bool(true)));
        vm.tick(id, 0.125).unwrap();
        assert_eq!(vm.store.get(id, TRACE), Some(Int(12)), "{name}");
        assert_eq!(vm.store.get(id, Controller::Pawn), Some(Object(Some(replacement))));
        assert_eq!(vm.store.get(replacement, Pawn::DesiredSpeed), Some(Float(0.75)));
        assert_eq!(vm.store.get(id, Controller::MoveTimer), Some(Float(-1.0)));
    }
}

#[test]
fn restored_moves_check_timeout_before_preparation_and_follow_the_current_goal() {
    use crate::save::callbacks::saved_copy;
    use Value::{Bool, Float, Int, Object};

    for (name, index, state) in MOVES {
        let targeted = matches!(index, 502 | 1277);
        let radius = matches!(index, 1275 | 1277);
        let (mut vm, owner, destination) = started_move(index, state, "restore");
        let action = Int(i32::from(index) + 1);
        assert!(vm.store.set(owner, Controller::bPreparingMove, Bool(true)));
        assert!(vm.store.set(owner, Controller::MoveTimer, Float(0.0)));
        if radius {
            assert!(vm.store.set(owner, FPSController::TargetRadius, Float(32.0)));
        }

        for timeout in [false, true] {
            let mut loaded = saved_copy(&mut vm, |loading| {
                let class = loading.find_class(PACKAGE, CONTROLLER).unwrap();
                loading.new_object(class, Some("Unrelated"));
            });
            assert!(loaded.finish_load().is_empty());
            let Some(Object(Some(id))) = loaded.store.get(loaded.level().unwrap(), CONTROLLER) else { panic!() };
            assert_ne!(id, owner);
            assert_eq!(loaded.call_native(super::IN_LATENT, Some(id), &mut [action.clone()]).unwrap(), Some(Bool(true)), "{name}");
            assert_eq!(loaded.store.get(id, Controller::bPreparingMove), Some(Bool(true)));
            assert_eq!(loaded.store.get(id, Controller::MoveTimer), Some(Float(0.0)));
            assert_eq!(loaded.store.vector(id, Controller::Destination), destination);
            if radius {
                assert_eq!(loaded.store.get(id, FPSController::TargetRadius), Some(Float(32.0)));
            }
            if timeout {
                assert!(loaded.store.set(id, Controller::MoveTimer, Float(-0.125)));
                loaded.tick(id, 0.125).unwrap();
                assert_eq!(loaded.store.get(id, TRACE), Some(Int(2)), "{name}");
                continue;
            }

            let [body, marker] = [PAWN, MARKER].map(|key| loaded.find_class(PACKAGE, key).unwrap());
            let replacement = loaded.new_object(body, None);
            assert!(loaded.store.set(replacement, Pawn::Controller, Object(Some(id))));
            assert!(loaded.store.set(id, Controller::Pawn, Object(Some(replacement))));
            let mut goal = None;
            let mut expected = destination;
            if targeted {
                let target = loaded.new_object(marker, None);
                expected = Vector::new(256.0, 0.0, 0.0);
                loaded.store.set_vector(target, Actor::Location, expected);
                goal = Some(target);
                assert!(loaded.store.set(id, Controller::MoveTarget, Object(goal)));
            }
            let offset = if radius { 32.0 } else { 0.0 };
            loaded.store.set_vector(replacement, Actor::Location, expected - Vector::new(offset, 0.0, 0.0));
            loaded.tick(id, 0.125).unwrap();
            if targeted {
                assert_eq!(loaded.store.get(id, TRACE), Some(Int(0)));
                assert_eq!(loaded.store.vector(id, Controller::Destination), destination);
                assert!(loaded.store.set(id, Controller::bPreparingMove, Bool(false)));
                loaded.tick(id, 0.125).unwrap();
            }
            assert_eq!(loaded.store.get(id, TRACE), Some(Int(12)), "{name}");
            assert_eq!(loaded.store.vector(id, HIT_DEST), expected);
            assert_eq!(loaded.store.get(id, HIT_GOAL), Some(Object(goal)));
            loaded.tick(id, 0.125).unwrap();
            assert_eq!(loaded.store.get(id, TRACE), Some(Int(12)));
        }
    }
}

#[test]
fn adjustment_reloads_the_goal_and_respects_the_current_state_frame() {
    use Value::{Bool, Float, Int, Object};
    for (name, index, state) in MOVES.into_iter().filter(|(_, index, _)| matches!(index, 502 | 1277)) {
        #[derive(Debug, PartialEq)]
        enum Goal { Clear, Replace, Keep }
        for (case, change, first, action, next) in [
            (Goal::Clear, false, 1, i32::from(index) + 1, 12),
            (Goal::Replace, false, 112, 0, 112),
            (Goal::Keep, true, 13, 384, 134),
            (Goal::Clear, true, 13, 384, 134),
        ] {
            let (mut vm, id, destination) = started_move(index, state, "redirect");
            let retarget = case != Goal::Keep;
            vm.store.set_vector(id, Controller::AdjustLoc, Vector::ZERO);
            let Some(Object(Some(original))) = vm.store.get(id, Controller::MoveTarget) else { panic!() };
            let goal = match case {
                Goal::Replace => {
                    let marker = vm.find_class(PACKAGE, MARKER).unwrap();
                    Some(vm.new_object(marker, None))
                }
                Goal::Clear => None,
                Goal::Keep => Some(original),
            };
            assert!(vm.store.set(id, RETARGET, Bool(retarget)));
            assert!(vm.store.set(id, NEW_GOAL, Object(goal)));
            assert!(vm.store.set(id, super::REDIRECT, Bool(change)));
            assert!(vm.store.set(id, Controller::MoveTimer, Float(1.0)));
            assert!(vm.store.set(id, Controller::bAdjusting, Bool(true)));
            vm.tick(id, 0.125).unwrap();
            assert_eq!(vm.store.get(id, TRACE), Some(Int(first)), "{name} {case:?}");
            assert_eq!(vm.store.get(id, SEEN), Some(Bool(true)));
            assert_eq!(vm.store.get(id, Controller::bAdjusting), Some(Bool(false)));
            assert_eq!(vm.store.get(id, Controller::MoveTarget), Some(Object(goal)));
            assert_eq!(vm.store.get(id, HIT_GOAL), Some(Object(goal.filter(|_| retarget))));
            assert_eq!(vm.store.vector(id, Controller::Destination), if case == Goal::Replace { Vector::ZERO } else { destination });
            assert_eq!(vm.call_native(super::IN_LATENT, Some(id), &mut [Int(action)]).unwrap(), Some(Bool(true)));
            vm.tick(id, 0.125).unwrap();
            assert_eq!(vm.store.get(id, TRACE), Some(Int(next)));
            vm.tick(id, 0.125).unwrap();
            assert_eq!(vm.store.get(id, TRACE), Some(Int(next)));
        }
    }
}
