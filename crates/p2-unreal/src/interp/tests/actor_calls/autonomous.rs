use super::*;
use crate::classes::Pawn;
use crate::enums::EPhysics;

const PAWN: &str = "Pawn";
const STEP: &str = "Step";
const TOUCHED: &str = "Touched";
const HEAD: &str = "HeadOnEntry";

fn autonomous_package() -> PackageBuilder {
    let (mut p, actor, class, spatial) = trace_package();
    p.property(actor, "Acceleration", spatial, 0);
    p.property(actor, "Physics", Ty::Byte, 0);
    let pending = p.property(actor, "PendingTouch", Ty::Object, 0);
    let pawn = p.class(PAWN, Some(class));
    p.property(pawn, "OldAcceleration", spatial, 0);
    let native = p.native_function(actor, "AutonomousPhysics", 3971);
    p.property(native, "DeltaSeconds", Ty::Float, CPF_PARM);
    let step = p.function(class, STEP, 0);
    p.script(step, Script::new().native(3971).token(Token::FloatConst).int(0.125_f32.to_bits() as i32)
        .token(Token::EndFunctionParms).return_void());
    let event = "PostTouch";
    if let Some(bit) = crate::states::probe_bit(event) {
        p.probe(class, bit);
    }
    let callback = p.function(class, event, p2_script::flags::FUNC_EVENT);
    let other = p.property(callback, "Other", Ty::Object, CPF_PARM);
    let touched = p.property(class, TOUCHED, Ty::Object, 0);
    let head = p.property(class, HEAD, Ty::Object, 0);
    p.script(callback, Script::new().token(Token::Let).token(Token::InstanceVariable).object(touched)
        .token(Token::LocalVariable).object(other)
        .token(Token::Let).token(Token::InstanceVariable).object(head)
        .token(Token::Context).token(Token::LocalVariable).object(other).word(5).byte(4)
        .token(Token::InstanceVariable).object(pending).return_void());
    p
}

#[test]
fn autonomous_physics_quantizes_before_dispatch_and_pops_one_touch_after_the_event() {
    let (mut vm, class, _) = fixture(autonomous_package(), "autonomous");
    let pawn = vm.find_class(PACKAGE, PAWN).unwrap();
    let step = vm.find_function(class, STEP).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for kind in [class, pawn] {
            let mover = vm.new_object(kind, None);
            let [first, second] = [(); 2].map(|()| vm.new_object(class, None));
            let waiting = Actor::PendingTouch;
            assert!(vm.store.set(mover, waiting, Object(Some(first))));
            assert!(vm.store.set(first, waiting, Object(Some(second))));
            assert!(vm.store.set(mover, Actor::Acceleration, vector(1.29, -2.99, -0.07)));
            assert_eq!(vm.call(&step, Some(mover), kind, []).unwrap(), None);
            let rounded = vector(12.0 * 0.1, -29.0 * 0.1, 0.0);
            assert_eq!(vm.store.get(mover, Actor::Acceleration), Some(rounded.clone()));
            assert_eq!(vm.store.get(mover, waiting), Some(Object(Some(first))));
            assert_eq!(vm.store.get(first, TOUCHED), Some(Object(None)));
            assert!(vm.store.set(mover, Actor::Physics, Byte(EPhysics::Rotating as u8)));
            for (head, next) in [(first, Some(second)), (second, None)] {
                assert_eq!(vm.call(&step, Some(mover), kind, []).unwrap(), None);
                assert_eq!(vm.store.get(head, TOUCHED), Some(Object(Some(mover))));
                assert_eq!(vm.store.get(head, HEAD), Some(Object(Some(head))));
                assert_eq!(vm.store.get(head, waiting), Some(Object(None)));
                assert_eq!(vm.store.get(mover, waiting), Some(Object(next)));
            }
            if kind == pawn {
                assert_eq!(vm.store.get(mover, Pawn::OldAcceleration), Some(rounded));
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn autonomous_physics_uses_the_signed_conversion_limit_for_invalid_components() {
    let (mut vm, class, actor) = fixture(autonomous_package(), "autonomous-limits");
    let step = vm.find_function(class, STEP).unwrap().unwrap();
    let limit = i32::MIN as f32 * 0.1;
    assert!(vm.store.set(actor, Actor::Acceleration, vector(f32::NAN, f32::INFINITY, 214_748_368.0)));
    vm.call(&step, Some(actor), class, []).unwrap();
    assert_eq!(vm.store.get(actor, Actor::Acceleration), Some(vector(limit, limit, limit)));
}
