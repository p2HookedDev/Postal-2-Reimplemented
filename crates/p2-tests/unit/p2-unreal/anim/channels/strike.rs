use super::*;
use crate::FunctionProfiling::{Off, On};
use p2_math::Vector;
use p2_script::flags::CPF_OUT_PARM;

const PAWN: &str = "Pawn";
const STRIKE: &str = "Strike";
const STRUCK: &str = "Struck";
const STRIKERS: &str = "Strikers";
const NOT_EQUAL: u16 = 119;
const COLLIDING: u16 = 321;
const FAST_TRACE: u16 = 548;
const OPTIONAL: u32 = CPF_PARM | CPF_OPTIONAL_PARM;
const IMPACT: [f32; 3] = [200.0, 0.0, 0.0];
const REACH: f32 = 220.0;

fn strike_vm() -> (Vm<Arc<Loader>>, ObjectId) {
    let mut p = PackageBuilder::new(PACKAGE);
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let vector = Ty::Struct(vector);
    let actor = p.class(CLASS, None);
    let location = p.property(actor, "Location", vector, 0);
    for (name, ty) in [
        ("Mesh", Ty::Object), ("DrawType", Ty::Byte), ("CollisionRadius", Ty::Float), ("CollisionHeight", Ty::Float),
        ("bDeleteMe", Ty::Bool), ("bCollideActors", Ty::Bool), ("bBlockZeroExtentTraces", Ty::Bool), ("bWorldGeometry", Ty::Bool),
    ] {
        p.property(actor, name, ty, 0);
    }
    for (name, index, params) in [
        ("NotEqual_ObjectObject", NOT_EQUAL, &[
            ("A", Ty::Object, CPF_PARM), ("B", Ty::Object, CPF_PARM), ("ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM),
        ][..]),
        ("CollidingActors", COLLIDING, &[
            ("BaseClass", Ty::Object, CPF_PARM), ("Actor", Ty::Object, CPF_PARM | CPF_OUT_PARM),
            ("Radius", Ty::Float, CPF_PARM), ("Loc", vector, OPTIONAL),
        ]),
        ("FastTrace", FAST_TRACE, &[
            ("TraceEnd", vector, CPF_PARM), ("TraceStart", vector, OPTIONAL), ("ReturnValue", Ty::Bool, CPF_PARM | CPF_RETURN_PARM),
        ]),
    ] {
        let native = p.native_function(actor, name, index);
        for &(param, ty, flags) in params {
            p.property(native, param, ty, flags);
        }
    }

    let strikers = p.array_property(actor, STRIKERS, Ty::Object, 0);
    let struck = p.function(actor, STRUCK, 0);
    let by = p.property(struck, "By", Ty::Object, CPF_PARM);
    p.script(struck, Script::new().token(Token::Let).token(Token::DynArrayElement)
        .token(Token::DynArrayLength).token(Token::InstanceVariable).object(strikers)
        .token(Token::InstanceVariable).object(strikers).token(Token::LocalVariable).object(by).return_void());

    let struck = p.name(STRUCK) as i32;
    let pawn = p.class(PAWN, Some(actor));
    let strike = p.function(pawn, STRIKE, 0);
    let candidate = p.property(strike, "Candidate", Ty::Object, 0);
    let impact = |s: Script| IMPACT.iter().fold(s.token(Token::VectorConst), |s, v| s.int(v.to_bits() as i32));
    let body = |s: Script, next: u16| {
        let s = s.token(Token::JumpIfNot).word(next).native(NOT_EQUAL)
            .token(Token::LocalVariable).object(candidate).token(Token::SelfObject).token(Token::EndFunctionParms);
        impact(s.token(Token::JumpIfNot).word(next).native(FAST_TRACE))
            .token(Token::Context).token(Token::LocalVariable).object(candidate).word(5).byte(12)
            .token(Token::InstanceVariable).object(location).token(Token::EndFunctionParms)
            .token(Token::Context).token(Token::LocalVariable).object(candidate).word(7).byte(0)
            .token(Token::VirtualFunction).object(struck).token(Token::SelfObject).token(Token::EndFunctionParms)
    };
    let head = Script::new().token(Token::Iterator).native(COLLIDING).token(Token::ObjectConst).object(actor)
        .token(Token::LocalVariable).object(candidate).token(Token::FloatConst).int(REACH.to_bits() as i32);
    let head = impact(head).token(Token::EndFunctionParms);
    let next = (head.offset() + 2 + body(Script::new(), 0).offset()) as u16;
    p.script(strike, body(head.word(next + 1), next).token(Token::IteratorNext).token(Token::IteratorPop).return_void());

    let cue = add_cue(&mut p, STRIKE);
    let (vm, owner, ..) = load_animated(&p, "channel-strike", PAWN, cue);
    (vm, owner)
}

fn place(vm: &mut Vm<Arc<Loader>>, actor: ObjectId, [x, y]: [f32; 2], size: f32) {
    assert!(vm.store.set(actor, Actor::Location, Value::Vector(Vector::new(x, y, 0.0))));
    for flag in [Actor::bCollideActors, Actor::bBlockZeroExtentTraces] {
        assert!(vm.store.set(actor, flag, Bool(true)));
    }
    for dimension in [Actor::CollisionRadius, Actor::CollisionHeight] {
        assert!(vm.store.set(actor, dimension, Float(size)));
    }
}

#[test]
fn a_cue_strikes_each_unscreened_actor_around_its_own_point_once() {
    let (mut vm, owner) = strike_vm();
    let step = vm.intern(STEP);
    place(&mut vm, owner, [0.0, 0.0], 100.0);
    let [clear, prop, screened, near_owner_only, wall] = [
        (PAWN, [400.0, 0.0]), (CLASS, [200.0, -100.0]), (PAWN, [200.0, 100.0]), (PAWN, [0.0, -150.0]), (CLASS, [200.0, 50.0]),
    ].map(|(class, at)| {
        let class = vm.find_class(PACKAGE, class).unwrap();
        let actor = vm.new_object(class, None);
        place(&mut vm, actor, at, 10.0);
        actor
    });
    assert!(vm.store.set(wall, Actor::bWorldGeometry, Bool(true)));
    assert!(vm.radius_actors(IMPACT.into(), REACH, |_, actor| Some(actor)).contains(&owner));

    let mut hits = [0_usize; 5];
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (notify, wall_y, struck) in [(1, 50.0, [1, 1, 0, 0, 0]), (0, 50.0, [0; 5]), (1, 1000.0, [1, 1, 1, 0, 0])] {
            assert!(vm.store.set(wall, Actor::Location, Value::Vector(Vector::new(200.0, wall_y, 0.0))));
            vm.relocate(wall);
            vm.call_native(ENABLE, Some(owner), &mut [Int(0), Int(notify)]).unwrap();
            vm.call_native(AT, Some(owner), &mut [Name(step), Float(1.0), Float(0.0), Int(0), Float(0.25)]).unwrap();
            for (frame, cues) in [(0.375, 0), (0.5, 1), (0.625, 0)] {
                vm.update_animation(owner, 0.0625).unwrap();
                assert_eq!(vm.channel(owner, 0).unwrap().frame, frame);
                for (total, hit) in hits.iter_mut().zip(struck) {
                    *total += cues * hit;
                }
                let received = [clear, prop, screened, near_owner_only, owner].map(|actor| vm.store.object_list(actor, STRIKERS));
                assert_eq!(received, hits.map(|count| vec![owner; count]),
                    "[clear, prop, screened, near owner only, owner] at {frame}, notify {notify}, wall {wall_y}");
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
