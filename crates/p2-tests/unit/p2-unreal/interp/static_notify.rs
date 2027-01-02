use super::*;
use super::engine::{trace_package, trace_target};
use crate::FunctionProfiling::{Off, On};
use crate::classes::Actor;
use PropertyType as Ty;
use p2_test_package::DefaultValue;

const PACKAGE: &str = "Fixture";
const PAWN: &str = "Pawn";
const LISTENER: &str = "Listener";
const STRANGER: &str = "Stranger";
const SIGNAL: &str = "Signal";
const LOUD: &str = "LoudSignal";
const CONTROLLER: &str = "Controller";
const HEAR: &str = "Hear";
const LISTS: [&str; 2] = ["Heard", "Alarmed"];
const SHOOT: &str = "Shoot";
const ANNOUNCE: &str = "Announce";
const REACH: &str = "Reach";
const KIND: &str = "Kind";
const WORLD: &str = "World";
const SHOOTER: &str = "Shooter";
const SOURCE: &str = "Source";
const IMPACT: &str = "Impact";
const INCREMENT: u16 = 165;
const NOT_EQUAL: u16 = 119;
const COLLIDING: u16 = 321;
const QUIET_REACH: f32 = 8.0;
const LOUD_REACH: f32 = 64.0;
const CENTRE: f32 = 1000.0;

const CALM: (&str, [usize; 2]) = ("None", [1, 0]);
const ALERT: (&str, [usize; 2]) = ("Alert", [0, 1]);
const DEAF: (&str, [usize; 2]) = ("Deaf", [0, 0]);

fn local(code: Script, id: i32) -> Script {
    code.token(Token::LocalVariable).object(id)
}

fn field(code: Script, id: i32) -> Script {
    code.token(Token::InstanceVariable).object(id)
}

fn context(code: Script, token: Token, receiver: impl Fn(Script) -> Script, width: u8, member: impl Fn(Script) -> Script) -> Script {
    let skip = member(Script::new()).offset() as u16;
    member(receiver(code.token(token)).word(skip).byte(width))
}

fn declare_natives(p: &mut PackageBuilder, actor: i32, vector: Ty) {
    p.post_increment(actor);
    let differs = p.native_function(actor, "NotEqual_ObjectObject", NOT_EQUAL);
    for name in ["A", "B"] {
        p.property(differs, name, Ty::Object, CPF_PARM);
    }
    p.property(differs, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    let walk = p.native_function(actor, "CollidingActors", COLLIDING);
    p.property(walk, "BaseClass", Ty::Object, CPF_PARM);
    p.property(walk, "Actor", Ty::Object, CPF_PARM | CPF_OUT_PARM);
    p.property(walk, "Radius", Ty::Float, CPF_PARM);
    p.property(walk, "Loc", vector, CPF_PARM | CPF_OPTIONAL_PARM);
}

fn declare_listener(p: &mut PackageBuilder, actor: i32, name: &str) -> i32 {
    let listener = p.class(name, Some(actor));
    let [heard, alarmed] = LISTS.map(|name| p.array_property(listener, name, Ty::Object, 0));
    let [alert, deaf] = [ALERT, DEAF].map(|(state, _)| p.state(listener, state));
    for (owner, list) in [(listener, Some(heard)), (alert, Some(alarmed)), (deaf, None)] {
        let hear = p.function(owner, HEAR, 0);
        let by = p.property(hear, "By", Ty::Object, CPF_PARM);
        let code = list.map_or_else(Script::new, |list| {
            let end = field(Script::new().token(Token::Let).token(Token::DynArrayElement).token(Token::DynArrayLength), list);
            local(field(end, list), by)
        });
        p.script(hear, code.return_void());
    }
    listener
}

fn notify_package() -> PackageBuilder {
    let (mut p, actor, class, vector) = trace_package();
    declare_natives(&mut p, actor, vector);
    let [listener, _] = [LISTENER, STRANGER].map(|name| declare_listener(&mut p, actor, name));
    let pawn = p.class(PAWN, Some(actor));
    let controller = p.property(pawn, CONTROLLER, Ty::Object, 0);
    let [hear, announce] = [HEAR, ANNOUNCE].map(|name| p.name(name) as i32);

    let signal = p.class(SIGNAL, None);
    let reach = p.property(signal, REACH, Ty::Float, 0);
    let loud = p.class(LOUD, Some(signal));
    for (class, value) in [(signal, QUIET_REACH), (loud, LOUD_REACH)] {
        p.default_value(class, REACH, DefaultValue::Float(value));
    }
    let f = p.function(signal, ANNOUNCE, 0);
    let [level, creator, origin] = ["UseLevel", "Creator", "Origin"].map(|name| p.property(f, name, Ty::Object, CPF_PARM));
    let range = p.property(f, "Range", Ty::Float, CPF_PARM);
    let at = p.property(f, "At", vector, CPF_PARM);
    let current = p.property(f, "Current", Ty::Object, 0);
    let recipient = p.property(f, "Recipient", Ty::Object, 0);
    let count = p.int_property(f, "Count", 0);

    let walk = |code: Script| {
        let code = code.native(COLLIDING).token(Token::ObjectConst).object(pawn);
        [current, range, at].into_iter().fold(code, local).token(Token::EndFunctionParms)
    };
    let notify = |code: Script| local(code.token(Token::VirtualFunction).object(hear), creator).token(Token::EndFunctionParms);
    let body = |code: Script, next: u16| {
        let code = local(code.token(Token::Let), recipient).token(Token::DynamicCast).object(listener);
        let code = context(code, Token::Context, |code| local(code, current), 4, |code| field(code, controller));
        let code = local(code.token(Token::JumpIfNot).word(next).native(NOT_EQUAL), recipient)
            .token(Token::NoObject).token(Token::EndFunctionParms);
        let code = [creator, origin].into_iter().fold(code, |code, spared| {
            let code = local(code.token(Token::JumpIfNot).word(next).native(NOT_EQUAL), current);
            local(code, spared).token(Token::EndFunctionParms)
        });
        let code = local(code.native(INCREMENT), count).token(Token::EndFunctionParms);
        context(code, Token::Context, |code| local(code, recipient), 0, notify)
    };
    let head = context(Script::new().token(Token::Iterator), Token::Context, |code| local(code, level), 0, walk);
    let next = (head.offset() + 2 + body(Script::new(), 0).offset()) as u16;
    let code = body(head.word(next + 1), next).token(Token::IteratorNext).token(Token::IteratorPop);
    p.script(f, local(code.token(Token::Return), count));

    let [kind, world, shooter, source] = [KIND, WORLD, SHOOTER, SOURCE].map(|name| p.property(class, name, Ty::Object, 0));
    let impact = p.property(class, IMPACT, vector, 0);
    let shoot = p.function(class, SHOOT, 0);
    let selected = |code: Script| field(code, kind);
    let call = |code: Script| {
        let code = [world, shooter, source].into_iter().fold(code.token(Token::VirtualFunction).object(announce), field);
        let code = context(code, Token::ClassContext, selected, 4, |code| code.token(Token::DefaultVariable).object(reach));
        field(code, impact).token(Token::EndFunctionParms)
    };
    p.script(shoot, context(Script::new().token(Token::Return), Token::ClassContext, selected, 4, call));
    p
}

#[test]
fn a_class_call_notifies_each_other_pawns_listener_strictly_inside_the_default_reach() {
    let (mut vm, class, caller) = fixture(notify_package(), "static-notify");
    let [pawn, listener, stranger, loud] = [PAWN, LISTENER, STRANGER, LOUD].map(|name| vm.find_class(PACKAGE, name).unwrap());
    let placed = [
        (0.0, listener), (10.0, listener), (20.0, listener), (30.0, listener), (-40.0, listener), (LOUD_REACH - 1.0, listener),
        (LOUD_REACH, listener), (-CENTRE, listener), (-2.0 * CENTRE, listener), (50.0, stranger), (-20.0, listener),
    ].map(|(offset, controller)| {
        let actor = trace_target(&mut vm, pawn);
        let brain = vm.new_object(controller, None);
        assert!(vm.store.set(actor, Actor::Location, vector(CENTRE + offset, 0.0, 0.0)));
        assert!(vm.store.set(actor, CONTROLLER, Object(Some(brain))));
        (actor, brain)
    });
    let brains = placed.map(|(_, brain)| brain);
    let [shooter, source, .., edge, _, _, unrelated, uncontrolled] = placed.map(|(actor, _)| actor);
    assert!(vm.store.set(uncontrolled, CONTROLLER, Object(None)));
    let level = vm.new_object(class, None);
    assert!(vm.store.set(level, Actor::Location, vector(-CENTRE, 0.0, 0.0)));
    let prop = trace_target(&mut vm, class);
    assert!(vm.store.set(prop, Actor::Location, vector(CENTRE, 0.0, 0.0)));
    let kind = vm.class_object(loud);
    for (name, object) in [(KIND, kind), (WORLD, level), (SHOOTER, shooter)] {
        assert!(vm.store.set(caller, name, Object(Some(object))));
    }
    assert!(vm.store.set(caller, IMPACT, vector(CENTRE, 0.0, 0.0)));
    let near = vm.radius_actors(Vector::new(CENTRE, 0.0, 0.0), LOUD_REACH + 1.0, |_, actor| Some(actor));
    assert!([shooter, source, prop, edge, unrelated, uncontrolled].iter().all(|actor| near.contains(actor)));

    let shoot = vm.find_function(class, SHOOT).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (origin, source_calls) in [(Some(source), [0, 0]), (Some(shooter), CALM.1), (None, CALM.1)] {
            assert!(vm.store.set(caller, SOURCE, Object(origin)));
            for moods in [[CALM, ALERT, DEAF, CALM], [ALERT, DEAF, CALM, ALERT], [DEAF, CALM, ALERT, DEAF]] {
                for brain in brains {
                    for list in LISTS {
                        assert!(vm.store.set(brain, list, Value::Array(Vec::new())));
                    }
                }
                let mut expected = brains.map(|_| [0; 2]);
                expected[1] = source_calls;
                for ((brain, calls), (state, reaction)) in brains.into_iter().zip(&mut expected).skip(2).zip(moods) {
                    let state = vm.intern(state);
                    vm.goto_state(brain, state, NameId::NONE).unwrap();
                    *calls = reaction;
                }
                let reached = moods.len() as i32 + i32::from(origin != Some(source));
                assert_eq!(vm.call(&shoot, Some(caller), class, []).unwrap(), Some(Int(reached)), "{origin:?}");
                let received = brains.map(|brain| LISTS.map(|list| vm.store.object_list(brain, list)));
                assert_eq!(received, expected.map(|calls| calls.map(|count| vec![shooter; count])), "{origin:?} {moods:?}");
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
