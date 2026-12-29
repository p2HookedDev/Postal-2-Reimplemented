use super::*;
use crate::states::probe_bit;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{Script, token::Token};

const NOTIFY: &str = "NotifyLanded";
const LANDED: &str = "Landed";
const HANDLED: &str = "Handled";
const NOTICES: &str = "Notices";
const NOTICED: &str = "NoticedNormal";
const SEEN_BASE: &str = "SeenBase";
const SEEN_PHYSICS: &str = "SeenPhysics";
const LANDINGS: &str = "Landings";
const CONTACT: &str = "Contact";
const PRIOR_NOTICES: &str = "PriorNotices";

fn contact_event(p: &mut PackageBuilder, class: i32, name: &str, vector: i32, [count, seen]: [i32; 2]) -> (i32, i32, Script) {
    p.probe(class, probe_bit(name).unwrap());
    let event = p.function(class, name, FUNC_EVENT);
    let normal = p.property(event, "HitNormal", Ty::Struct(vector), CPF_PARM);
    let code = Script::new().native(165).token(Token::InstanceVariable).object(count).token(Token::EndFunctionParms)
        .token(Token::Let).token(Token::InstanceVariable).object(seen).token(Token::LocalVariable).object(normal);
    (event, normal, code)
}

fn listening_loader() -> Loader {
    let PawnPackage { package: mut p, vector, actor, physics, base, pawn, fps_pawn, owner, controller } = pawn_package();
    p.post_increment(actor);
    let landing = [p.int_property(actor, LANDINGS, 0), p.property(actor, CONTACT, Ty::Struct(vector), 0)];
    let notice = [p.int_property(controller, NOTICES, 0), p.property(controller, NOTICED, Ty::Struct(vector), 0)];
    let prior = p.int_property(pawn, PRIOR_NOTICES, 0);
    let body = p.property(controller, PAWN, Ty::Object, 0);
    let handled = p.property(controller, HANDLED, Ty::Bool, 0);
    let seen_base = p.property(controller, SEEN_BASE, Ty::Object, 0);
    let seen_physics = p.property(controller, SEEN_PHYSICS, Ty::Byte, 0);

    let (notify, _, code) = contact_event(&mut p, controller, NOTIFY, vector, notice);
    p.property(notify, "ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    p.script(notify, code
        .token(Token::Let).token(Token::InstanceVariable).object(seen_base).context_field(body, base, 4)
        .token(Token::Let).token(Token::InstanceVariable).object(seen_physics).context_field(body, physics, 1)
        .token(Token::Return).token(Token::InstanceVariable).object(handled));

    let (landed, _, code) = contact_event(&mut p, controller, LANDED, vector, landing);
    p.script(landed, code.return_void());
    let (landed, normal, code) = contact_event(&mut p, pawn, LANDED, vector, landing);
    p.probe(fps_pawn, probe_bit(LANDED).unwrap());
    let forwarded = p.name(LANDED) as i32;
    p.script(landed, code
        .token(Token::Let).token(Token::InstanceVariable).object(prior).context_field(owner, notice[0], 4)
        .token(Token::Context).token(Token::InstanceVariable).object(owner).word(11).byte(0)
        .token(Token::VirtualFunction).object(forwarded).token(Token::LocalVariable).object(normal)
        .token(Token::EndFunctionParms).return_void());
    load(&p, "released-landing")
}

fn place(vm: &mut Vm<&Loader>, actor: ObjectId, at: Vector) {
    assert_eq!(vm.call_native("SetLocation", Some(actor), &mut [Value::Vector(at)]).unwrap(), Some(Value::Bool(true)));
}

fn set_physics(vm: &mut Vm<&Loader>, actor: ObjectId, physics: EPhysics) {
    vm.call_native("SetPhysics", Some(actor), &mut [Value::Byte(physics as u8)]).unwrap();
    assert_eq!(vm.store.physics_of(actor), Some(physics));
}

#[test]
fn a_pawn_released_by_a_script_follower_lands_and_reports_once() {
    let loader = listening_loader();
    let up = Vector::new(0.0, 0.0, 1.0);
    let [first, buried, last, release] = [[80.0, -60.0, 120.0], [200.0, -150.0, 40.0], [320.0, -240.0, 160.0], [352.0, -216.0, 200.0]]
        .map(|[x, y, z]| Vector::new(x, y, GROUND + z));
    let runs = [(60, false), (60, true), (240, false), (240, true)];
    for (kind, (hz, handled)) in [PAWN, FPS_PAWN].into_iter().flat_map(|kind| runs.map(|run| (kind, run))) {
        let case = format!("{kind}, {hz} Hz, handled {handled}");
        let (mut vm, pawn, level, controller) = landing_pawn(&loader, kind);
        vm.cache_world_shapes(p2_collision::StaticWorld::new(Some(floor()), Vec::new(), Some(level.0)));
        assert!(vm.store.set(controller, PAWN, Value::Object(Some(pawn))));
        assert!(vm.store.set(controller, HANDLED, Value::Bool(handled)));
        assert!(vm.store.set(pawn, PRIOR_NOTICES, Value::Int(-1)));
        assert!(vm.store.set(controller, Actor::bMovable, Value::Bool(true)));
        vm.store.set_vector(pawn, Actor::Velocity, Vector::new(320.0, -160.0, 0.0));
        let counts = |vm: &Vm<&Loader>| {
            [(controller, NOTICES), (pawn, LANDINGS), (controller, LANDINGS)].map(|(actor, count)| vm.store.read_or(actor, count, -1))
        };
        let places = |vm: &Vm<&Loader>| [pawn, controller].map(|actor| vm.store.location(actor));
        let dt = 1.0 / hz as f32;

        for field in [Actor::Velocity, Actor::Acceleration] {
            vm.store.set_vector(pawn, field, Vector::ZERO);
        }
        set_physics(&mut vm, pawn, EPhysics::None);
        assert!(vm.store.set(pawn, Actor::bCollideWorld, Value::Bool(false)));
        for target in [first, buried, last] {
            for actor in [pawn, controller] {
                place(&mut vm, actor, target);
            }
            vm.tick_actor(pawn, dt).unwrap();
            assert_eq!(places(&vm), [target; 2], "{case}");
            assert_eq!(vm.store.get(pawn, Actor::Base), Some(Value::Object(None)), "{case}");
        }
        place(&mut vm, pawn, release);
        assert_eq!(places(&vm), [release, last], "{case}");
        set_physics(&mut vm, pawn, EPhysics::Falling);
        assert!(vm.store.set(pawn, Actor::bCollideWorld, Value::Bool(true)));
        assert_eq!(counts(&vm), [0; 3], "{case}");

        for _ in 0..hz {
            vm.tick_actor(pawn, dt).unwrap();
            if vm.store.physics_of(pawn) == Some(EPhysics::Walking) {
                break;
            }
        }
        let landings = i32::from(!handled);
        let contact = if handled { Vector::ZERO } else { up };
        assert_eq!(counts(&vm), [1, landings, landings], "{case}");
        assert_eq!(vm.store.get(pawn, PRIOR_NOTICES), Some(Value::Int(if handled { -1 } else { 1 })), "{case}");
        assert_eq!(vm.store.get(controller, SEEN_BASE), Some(Value::Object(Some(level))), "{case}");
        assert_eq!(vm.store.get(controller, SEEN_PHYSICS), Some(Value::Byte(EPhysics::Walking as u8)), "{case}");
        assert_eq!(vm.store.vector(controller, NOTICED), up, "{case}");
        assert_eq!([pawn, controller].map(|actor| vm.store.vector(actor, CONTACT)), [contact; 2], "{case}");

        for _ in 0..hz {
            vm.tick_actor(pawn, dt).unwrap();
            assert_eq!(counts(&vm), [1, landings, landings], "{case}");
            assert_eq!(vm.store.physics_of(pawn), Some(EPhysics::Walking), "{case}");
            assert_eq!(vm.store.get(pawn, Actor::Base), Some(Value::Object(Some(level))), "{case}");
        }
        let [at, follower] = places(&vm);
        assert!((at - Vector::new(release.x, release.y, at.z)).size() < 0.001, "{case} at {at:?}");
        assert!((76.0..78.0).contains(&(at.z - GROUND)), "{case} at {at:?}");
        assert_eq!(follower, last, "{case}");
    }
}
