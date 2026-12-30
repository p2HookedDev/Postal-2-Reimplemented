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
const LANDED_AT: &str = "LandedAt";

fn contact_event(p: &mut PackageBuilder, class: i32, name: &str, vector: i32, [count, seen]: [i32; 2]) -> (i32, i32, Script) {
    p.probe(class, probe_bit(name).unwrap());
    let event = p.function(class, name, FUNC_EVENT);
    let normal = p.property(event, "HitNormal", Ty::Struct(vector), CPF_PARM);
    let code = Script::new().native(165).token(Token::InstanceVariable).object(count).token(Token::EndFunctionParms)
        .token(Token::Let).token(Token::InstanceVariable).object(seen).token(Token::LocalVariable).object(normal);
    (event, normal, code)
}

fn listening_loader(tag: &str) -> Loader {
    let PawnPackage { package: mut p, vector, actor, location, physics, base, pawn, fps_pawn, owner, controller } = pawn_package();
    p.post_increment(actor);
    let landing = [p.int_property(actor, LANDINGS, 0), p.property(actor, CONTACT, Ty::Struct(vector), 0)];
    let notice = [p.int_property(controller, NOTICES, 0), p.property(controller, NOTICED, Ty::Struct(vector), 0)];
    let prior = p.int_property(pawn, PRIOR_NOTICES, 0);
    let landed_at = p.property(pawn, LANDED_AT, Ty::Struct(vector), 0);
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
        .token(Token::Let).token(Token::InstanceVariable).object(landed_at).token(Token::InstanceVariable).object(location)
        .token(Token::Let).token(Token::InstanceVariable).object(prior).context_field(owner, notice[0], 4)
        .token(Token::Context).token(Token::InstanceVariable).object(owner).word(11).byte(0)
        .token(Token::VirtualFunction).object(forwarded).token(Token::LocalVariable).object(normal)
        .token(Token::EndFunctionParms).return_void());
    load(&p, tag)
}

fn place(vm: &mut Vm<&Loader>, actor: ObjectId, at: Vector) {
    assert_eq!(vm.call_native("SetLocation", Some(actor), &mut [Value::Vector(at)]).unwrap(), Some(Value::Bool(true)));
}

fn set_physics(vm: &mut Vm<&Loader>, actor: ObjectId, physics: EPhysics) {
    vm.call_native("SetPhysics", Some(actor), &mut [Value::Byte(physics as u8)]).unwrap();
    assert_eq!(vm.store.physics_of(actor), Some(physics));
}

#[test]
fn stopping_physics_after_landing_keeps_the_adjusted_height_until_wake() {
    let loader = listening_loader("landing-before-stasis");
    for z in [GROUND, -1440.0, -832.0] {
        for hz in [20, 60, 120, 240, 267] {
            let (mut vm, pawn, level, controller) = landing_pawn(&loader, FPS_PAWN);
            vm.cache_world_shapes(p2_collision::StaticWorld::new(Some(floor(z)), Vec::new(), Some(level.0)));
            vm.store.set_vector(pawn, Actor::Location, Vector::new(0.0, 0.0, z + 80.0));
            assert!(vm.store.set(controller, PAWN, Value::Object(Some(pawn))));
            let dt = 1.0 / hz as f32;
            let case = format!("{z} at {hz} Hz");
            let mut tick = 0;
            while vm.store.physics_of(pawn) == Some(EPhysics::Falling) && tick < hz {
                tick += 1;
                vm.tick_actor(pawn, dt).unwrap();
            }
            let contact = vm.store.vector(pawn, LANDED_AT).z - z;
            let held = vm.store.location(pawn);
            // From rest the last step travels g dt² (tick - 1/2). The BSP pullback includes the two-unit move extension.
            let travel = 1500.0 * dt * dt * (tick as f32 - 0.5);
            let expected = 72.0 + 2.0 + 0.1 * (travel + 2.0);
            let up = Vector::new(0.0, 0.0, 1.0);
            let base = Some(Value::Object(Some(level)));
            assert_eq!(vm.store.get(controller, SEEN_BASE), base, "{case}");
            assert_eq!(vm.store.vector(pawn, CONTACT), up, "{case}");
            assert_eq!(vm.store.physics_of(pawn), Some(EPhysics::Walking), "{case}");
            assert!((contact - expected).abs() < 0.001, "{case} hit on tick {tick} at {contact}, expected {expected}");
            assert!((held.z - z - contact - 2.15).abs() < 0.001, "{case} held at {held:?}");
            set_physics(&mut vm, pawn, EPhysics::None);
            for _ in 0..hz {
                vm.tick_actor(pawn, dt).unwrap();
            }
            assert_eq!(vm.store.location(pawn), held, "{case}");
            assert_eq!(vm.store.get(pawn, Actor::Base), base, "{case}");
            assert_eq!(vm.store.vector(pawn, Pawn::Floor), up, "{case}");
            assert_eq!(vm.store.get(pawn, LANDINGS), Some(Value::Int(1)), "{case}");
            set_physics(&mut vm, pawn, EPhysics::Falling);
            for _ in 0..hz {
                vm.tick_actor(pawn, dt).unwrap();
            }
            assert_eq!(vm.store.get(pawn, LANDINGS), Some(Value::Int(2)), "{case}");
            assert_eq!(vm.store.get(pawn, Actor::Base), base, "{case}");
            assert_eq!(vm.store.physics_of(pawn), Some(EPhysics::Walking), "{case}");
            assert!((vm.store.location(pawn).z - z - 77.85).abs() < 0.001, "{case}");
        }
    }
}

#[test]
fn a_pawn_released_by_a_script_follower_lands_and_reports_once() {
    let loader = listening_loader("released-landing");
    let up = Vector::new(0.0, 0.0, 1.0);
    let [first, buried, last, release] = [[80.0, -60.0, 120.0], [200.0, -150.0, 40.0], [320.0, -240.0, 160.0], [352.0, -216.0, 200.0]]
        .map(|[x, y, z]| Vector::new(x, y, GROUND + z));
    let runs = [(60, false), (60, true), (240, false), (240, true)];
    for (kind, (hz, handled)) in [PAWN, FPS_PAWN].into_iter().flat_map(|kind| runs.map(|run| (kind, run))) {
        let case = format!("{kind}, {hz} Hz, handled {handled}");
        let (mut vm, pawn, level, controller) = landing_pawn(&loader, kind);
        vm.cache_world_shapes(p2_collision::StaticWorld::new(Some(floor(GROUND)), Vec::new(), Some(level.0)));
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
