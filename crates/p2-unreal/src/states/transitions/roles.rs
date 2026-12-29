use p2_script::flags::{STATE_AUTO, STATE_SIMULATED};
use p2_test_package::{PropertyType as Ty, Script, token::Token};

use super::{BEGIN, CLOSED, OPEN, PACKAGE, TRACE, load, record, transition_package};
use crate::classes::Actor;
use crate::enums::ENetRole;
use crate::{NameId, Value::{Byte, Float, Int}};

const ACTOR: &str = "Actor";
const LOCAL: &str = "Local";
const REMOTE: &str = "Remote";

#[test]
fn active_state_controls_proxy_execution_even_when_the_label_is_inherited() {
    let (mut p, actor, trace) = transition_package(ACTOR);
    p.property(actor, Actor::Role.declared().name, Ty::Byte, 0);
    p.property(actor, Actor::LatentFloat.declared().name, Ty::Float, 0);
    let plain = p.state(actor, OPEN);
    let simulated = p.state(actor, CLOSED);
    p.derived_state(actor, LOCAL, simulated);
    let remote = p.derived_state(actor, REMOTE, plain);
    p.state_flags(simulated, STATE_SIMULATED);
    p.state_flags(remote, STATE_AUTO | STATE_SIMULATED);
    let begin = p.name(BEGIN);
    for state in [plain, simulated] {
        let code = record(Script::new(), trace, 1).sleep(0.25);
        p.script(state, record(code, trace, 2).token(Token::Stop).label_table(&[(begin, 0)]));
    }
    let mut vm = load(&p, "state-roles");
    let class = vm.find_class(PACKAGE, ACTOR).unwrap();
    let authority = ENetRole::Authority as u8;
    for (state, runs) in [(OPEN, false), (CLOSED, true), (LOCAL, false), (REMOTE, true)] {
        let state = vm.intern(state);
        for role in [0, 1, ENetRole::SimulatedProxy as u8, ENetRole::AutonomousProxy as u8, authority, 5] {
            let id = vm.new_object(class, None);
            assert!(vm.store.set(id, Actor::Role, Byte(role)));
            vm.goto_state(id, state, NameId::NONE).unwrap();
            vm.tick(id, 0.125).unwrap();
            if !runs && role < authority {
                assert_eq!(vm.store.get(id, TRACE), Some(Int(0)));
                assert!(vm.store.set(id, Actor::Role, Byte(authority)));
                vm.tick(id, 0.125).unwrap();
            }
            assert_eq!(vm.store.get(id, TRACE), Some(Int(1)));
            assert!(vm.store.set(id, Actor::Role, Byte(ENetRole::SimulatedProxy as u8)));
            vm.tick(id, 0.125).unwrap();
            assert_eq!(vm.store.get(id, Actor::LatentFloat), Some(Float(if runs { 0.125 } else { 0.25 })));
            assert!(vm.store.set(id, Actor::Role, Byte(authority)));
            vm.tick(id, 0.25).unwrap();
            assert_eq!(vm.store.get(id, TRACE), Some(Int(12)));
        }
    }
}
