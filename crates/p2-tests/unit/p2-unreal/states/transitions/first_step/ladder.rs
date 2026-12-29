use super::{Actor, CONTROLLER, CPF_PARM, Controller, MOVES, NavigationPoint, PACKAGE, PAWN, POINT, PackageBuilder, Pawn, Script, TRACE, Token, Ty, Vector, started_move};
use crate::Value::{Bool, Float, Int, Object};

const LADDER: &str = "Ladder";
const END: &str = "EndClimbLadder";

pub(super) fn declare_ladder_exit(p: &mut PackageBuilder, base: i32, pawn: i32, point: i32, owner: i32, controller: i32) {
    let ladder = p.class(LADDER, Some(point));
    for field in [Actor::CollisionRadius, Actor::CollisionHeight] {
        p.property(base, field.declared().name, Ty::Float, 0);
    }
    p.property(base, Actor::bBlockNonZeroExtentTraces.declared().name, Ty::Bool, 0);
    p.property(pawn, Pawn::Anchor.declared().name, Ty::Object, 0);
    p.native_function(owner, END, 0);
    let exit = p.function(pawn, END, 0);
    let name = p.name(END);
    let forward = |kind, receiver| Script::new().token(Token::Context).token(kind).object(receiver).word(6).byte(0)
        .token(Token::VirtualFunction).object(name as i32).token(Token::EndFunctionParms);
    p.script(exit, forward(Token::InstanceVariable, controller).return_void());
    let prepare = p.function(ladder, "SuggestMovePreparation", 0);
    let other = p.property(prepare, "Other", Ty::Object, CPF_PARM);
    p.script(prepare, forward(Token::LocalVariable, other).token(Token::Return).token(Token::True));
}

fn place_ladder(vm: &mut crate::Vm<std::sync::Arc<p2_package::Loader>>, pawn: crate::ObjectId, x: f32) -> crate::ObjectId {
    let class = vm.find_class(PACKAGE, LADDER).unwrap();
    let ladder = vm.new_object(class, None);
    for actor in [pawn, ladder] {
        assert!(vm.store.set(actor, Actor::CollisionRadius, Float(4.0)));
        assert!(vm.store.set(actor, Actor::CollisionHeight, Float(8.0)));
        assert!(vm.store.set(actor, Actor::bBlockNonZeroExtentTraces, Bool(true)));
    }
    vm.store.set_vector(ladder, Actor::Location, Vector::new(x, 0.0, 0.0));
    ladder
}

#[test]
fn ladder_exit_cancels_only_move_toward_and_anchors_only_on_overlap() {
    for (name, index, state) in MOVES {
        for (x, blocks, overlaps) in [(7.0, true, true), (8.0, true, false), (7.0, false, false)] {
            let (mut vm, id, _) = started_move(index, state, "ladder");
            let Some(Object(Some(pawn))) = vm.store.get(id, Controller::Pawn) else { panic!() };
            let [body, point] = [PAWN, POINT].map(|key| vm.find_class(PACKAGE, key).unwrap());
            let ladder = place_ladder(&mut vm, pawn, x);
            assert!(vm.store.set(ladder, Actor::bBlockNonZeroExtentTraces, Bool(blocks)));
            let old = vm.new_object(point, None);
            let exit = vm.find_function(body, END).unwrap().unwrap();
            assert!(vm.store.set(pawn, Pawn::Anchor, Object(Some(old))));
            let action = i32::from(index) + 1;
            for (body_ref, goal) in [(Some(pawn), None), (Some(pawn), Some(old)), (None, Some(ladder)), (Some(pawn), Some(ladder))] {
                assert!(vm.store.set(id, Controller::Pawn, Object(body_ref)));
                assert!(vm.store.set(id, Controller::MoveTarget, Object(goal)));
                assert_eq!(vm.call(&exit, Some(pawn), body, []).unwrap(), None);
                let ended = action == 503 && body_ref.is_some() && goal == Some(ladder);
                let remaining = if ended { 0 } else { action };
                assert_eq!(vm.call_native(super::super::IN_LATENT, Some(id), &mut [Int(remaining)]).unwrap(), Some(Bool(true)), "{name}");
                let anchor = if ended && overlaps { ladder } else { old };
                assert_eq!(vm.store.get(pawn, Pawn::Anchor), Some(Object(Some(anchor))), "{name}");
                assert_eq!(vm.store.get(id, TRACE), Some(Int(0)));
            }
            if action == 503 {
                vm.tick(id, 0.125).unwrap();
                assert_eq!(vm.store.get(id, TRACE), Some(Int(2)));
            }
            assert!(vm.diagnostics.missing_natives.is_empty());
        }
    }
}

#[test]
fn ladder_exit_during_preparation_keeps_the_cleared_action_and_resumes_immediately() {
    let mut vm = crate::save::callbacks::save_fixture(super::movement_package(), "ladder-prepare");
    let [bot, body] = [CONTROLLER, PAWN].map(|key| vm.find_class(PACKAGE, key).unwrap());
    let [id, pawn] = [bot, body].map(|class| vm.new_object(class, None));
    let ladder = place_ladder(&mut vm, pawn, 7.0);
    assert!(vm.store.set(ladder, NavigationPoint::bSpecialMove, Bool(true)));
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(id))));
    assert!(vm.store.set(id, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(id, Controller::MoveTarget, Object(Some(ladder))));
    vm.init_execution(id);
    let state = vm.intern(MOVES.iter().find(|(_, index, _)| *index == 502).unwrap().2);
    vm.goto_state(id, state, crate::NameId::NONE).unwrap();
    vm.tick(id, 0.125).unwrap();
    assert_eq!(vm.store.get(pawn, Pawn::Anchor), Some(Object(Some(ladder))));
    assert_eq!(vm.store.get(id, TRACE), Some(Int(2)));
    assert_eq!(vm.call_native(super::super::IN_LATENT, Some(id), &mut [Int(0)]).unwrap(), Some(Bool(true)));
}
