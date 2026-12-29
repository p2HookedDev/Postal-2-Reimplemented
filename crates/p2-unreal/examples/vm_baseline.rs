#![expect(clippy::print_stdout, reason = "The benchmark reports its measurements on stdout")]

use std::{hint::black_box, sync::Arc, time::Instant};

use p2_package::{Ini, Loader};
use p2_script::flags::{CPF_OUT_PARM, CPF_PARM};
use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};
use p2_unreal::{NameId, Value, Vm, classes::Actor, native::Field};

#[path = "vm_baseline/movement.rs"]
mod movement;
#[path = "vm_baseline/radius.rs"]
mod radius;
#[path = "vm_baseline/roles.rs"]
mod roles;
#[path = "vm_baseline/targets.rs"]
mod targets;

const SAMPLES: usize = 51;
const WARMUP: usize = 1_000;
const BATCH: usize = 10_000;
const FIELD: &str = "Counter";
const STATE: &str = "Counting";
const PACKAGE: &str = "Fixture";
const CLASS: &str = "Thing";
const DISPATCH: &str = "Dispatch";
const TYPES: [&str; 5] = ["Inherited", "First", "Second", "Third", "Fourth"];
const CALLBACK: &str = "Callback";
const INVOKE: &str = "Invoke";
const LEAF: &str = "Leaf";
const PATH: &str = "ObjectPath";
const LOOKUP: &str = "Lookup";
const CAPTION: &str = "Caption";
const WRITE_STRING: &str = "WriteString";
const UPPER: &str = "Upper";
const TEXT: &str = "Level.Controller.Pawn";
const WIDE_TEXT: &str = "M\u{e9}tro\u{1f9ed}";
const LONG_UNITS: usize = 8 * TEXT.len();
const SECTION: &str = "Options";
const KEY: &str = "Chosen";
const FIELDS: [Field<f32>; 4] = [Actor::LifeSpan, Actor::LastRenderTime, Actor::TimerRate, Actor::TimerCounter];
const MIXED: [Field<f32>; 4] = [Actor::LifeSpan, Actor::CollisionRadius, Actor::TimerRate, Actor::TimerCounter];

#[derive(Clone, Copy, Debug)]
enum Work {
    Property,
    Virtual,
    Alternating,
    Overflow,
    Delegate,
    Assignment,
    Output,
    State,
    StringWrite,
    ObjectPath,
    Fields,
    Collisions,
    ObjectMiss,
    UserPath,
    StringLong,
    StringWide,
    LoadedMiss,
    PickTarget,
    PickShared,
    CollidingActors,
}

fn loaders(with_latent_float: bool) -> (Arc<Loader>, Arc<Loader>) {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let field = p.int_property(class, FIELD, 0);
    if with_latent_float {
        p.property(class, Actor::LatentFloat.declared().name, PropertyType::Float, 0);
    }
    let read = p.function(class, "Read", 0);
    p.script(read, Script::new().token(Token::Return).token(Token::InstanceVariable).object(field));
    let leaf = p.function(class, LEAF, 0);
    p.script(leaf, Script::new().token(Token::Return).token(Token::IntConst).int(7));
    let name = p.name(LEAF);
    let dispatch = p.function(class, DISPATCH, 0);
    p.script(dispatch, Script::new().token(Token::Return).token(Token::VirtualFunction).object(name as i32)
        .token(Token::EndFunctionParms));
    p.post_increment(class);
    let add = p.native_function(class, "AddEqual_IntInt", 161);
    p.int_property(add, "A", CPF_PARM | CPF_OUT_PARM);
    p.int_property(add, "B", CPF_PARM);
    let sum = p.function(class, "Sum", 0);
    p.script(sum, Script::new().token(Token::Return).byte(161).token(Token::InstanceVariable).object(field)
        .token(Token::IntConst).int(1).token(Token::EndFunctionParms));
    let increment = p.function(class, "Increment", 0);
    let out = p.int_property(increment, "Slot", CPF_PARM | CPF_OUT_PARM);
    p.script(increment, Script::new().byte(165).token(Token::LocalVariable).object(out)
        .token(Token::EndFunctionParms).token(Token::Return).token(Token::Nothing));
    let caller = p.function(class, "Output", 0);
    p.script(caller, Script::new().token(Token::FinalFunction).object(increment)
        .token(Token::InstanceVariable).object(field).token(Token::EndFunctionParms)
        .token(Token::Return).token(Token::InstanceVariable).object(field));
    let sleep = p.native_function(class, "Sleep", 256);
    p.property(sleep, "Seconds", PropertyType::Float, CPF_PARM);
    let state = p.state(class, STATE);
    let begin = p.name("Begin");
    p.script(state, Script::new().byte(165).token(Token::InstanceVariable).object(field).token(Token::EndFunctionParms)
        .byte(0x61).byte(0).token(Token::FloatConst).int(0).token(Token::EndFunctionParms)
        .token(Token::Jump).byte(0).byte(0).label_table(&[(begin, 0)]));
    let standard = load(&p, "vm-baseline");
    for (i, ty) in TYPES.iter().enumerate() {
        let child = p.class(ty, Some(class));
        if i != 0 {
            let f = p.override_function(child, LEAF, 0, leaf);
            p.script(f, Script::new().token(Token::Return).token(Token::IntConst).int(7 + i as i32));
        }
    }
    let callback = p.delegate_property(class, CALLBACK, leaf);
    let invoke = p.function(class, INVOKE, 0);
    p.script(invoke, Script::new().token(Token::Return).token(Token::DelegateFunction)
        .object(callback).object(name as i32).token(Token::EndFunctionParms));
    (standard, load(&p, "vm-dispatch"))
}

fn lookup_loader() -> Arc<Loader> {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    for field in FIELDS.into_iter().chain([Actor::CollisionRadius]) {
        p.property(class, field.declared().name, PropertyType::Float, 0);
    }
    let counter = p.int_property(class, FIELD, 0);
    let caption = p.property(class, CAPTION, PropertyType::Str, 0);
    let upper = p.property(class, UPPER, PropertyType::Str, 0);
    for (name, index) in [("Caps", 235), ("Len", 125)] {
        let f = p.native_function(class, name, index);
        p.property(f, "S", PropertyType::Str, CPF_PARM);
    }
    let write = p.function(class, WRITE_STRING, 0);
    p.script(write, Script::new().token(Token::Let).token(Token::InstanceVariable).object(upper)
        .byte(235).token(Token::InstanceVariable).object(caption).token(Token::EndFunctionParms)
        .token(Token::Return).byte(125).token(Token::InstanceVariable).object(upper).token(Token::EndFunctionParms));
    let path = p.property(class, PATH, PropertyType::Str, 0);
    let find = p.native_function(class, "FindObject", 0);
    p.property(find, "ObjectName", PropertyType::Str, CPF_PARM);
    p.property(find, "ObjectClass", PropertyType::Object, CPF_PARM);
    let lookup = p.function(class, LOOKUP, 0);
    p.script(lookup, Script::new().token(Token::Return).token(Token::Context)
        .token(Token::FinalFunction).object(find).token(Token::InstanceVariable).object(path)
        .token(Token::ObjectConst).object(class).token(Token::EndFunctionParms)
        .word(5).byte(4).token(Token::InstanceVariable).object(counter));
    load(&p, "vm-lookups")
}

fn load(p: &PackageBuilder, tag: &str) -> Arc<Loader> {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Arc::new(loader)
}

fn prepare(loader: Arc<Loader>, work: Work) -> impl FnMut(usize) -> i64 {
    let mut vm = Vm::new(loader);
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let object = vm.new_object(class, None);
    assert!(vm.store.set(object, FIELD, Value::Int(7)));
    let types = match work {
        Work::Alternating => &TYPES[..2],
        Work::Overflow => &TYPES[..],
        _ => &[],
    };
    let receivers: Vec<_> = types.iter().map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        (vm.new_object(class, None), class)
    }).collect();
    let fields = match work {
        Work::Fields => Some(FIELDS),
        Work::Collisions => Some(MIXED),
        _ => None,
    };
    let name = match work {
        Work::StringWrite | Work::StringLong | Work::StringWide => {
            let caption = match work {
                Work::StringLong => TEXT.repeat(LONG_UNITS / TEXT.len()).into(),
                Work::StringWide => WIDE_TEXT.repeat(LONG_UNITS / WIDE_TEXT.encode_utf16().count()).into(),
                _ => TEXT.into(),
            };
            assert!(vm.store.set(object, CAPTION, Value::Str(caption)));
            Some(WRITE_STRING)
        }
        Work::ObjectPath | Work::ObjectMiss | Work::UserPath | Work::LoadedMiss => {
            let other = vm.new_object(class, Some("Target"));
            assert!(vm.store.set(other, FIELD, Value::Int(17)));
            let target = vm.store.object(other).path.to_ascii_uppercase();
            let path = match work {
                Work::ObjectMiss => "TRANSIENT.ABSENT".to_owned(),
                Work::LoadedMiss => format!("{PACKAGE}.Absent"),
                Work::UserPath => {
                    let mut user = Ini::default();
                    user.set(SECTION, KEY, &target);
                    vm.add_config("User", user);
                    format!("USR:{SECTION}.{KEY}")
                }
                _ => target,
            };
            assert!(vm.store.set(object, PATH, Value::Str(path.into())));
            Some(LOOKUP)
        }
        Work::Fields | Work::Collisions => {
            for (i, field) in fields.unwrap().into_iter().enumerate() {
                assert!(vm.store.set(object, field.declared().name, Value::Float((i + 1) as f32)));
            }
            None
        }
        Work::Property => Some("Read"),
        Work::CollidingActors => {
            radius::populate(&mut vm, class, 0);
            Some(radius::WALK)
        }
        Work::PickTarget | Work::PickShared => {
            targets::populate(&mut vm, object, class);
            Some(if matches!(work, Work::PickShared) { targets::SHARED } else { targets::SEPARATE })
        }
        Work::Virtual | Work::Alternating | Work::Overflow => Some(DISPATCH),
        Work::Delegate => {
            let target = vm.find_class(PACKAGE, TYPES[1]).unwrap();
            let callback = Value::Delegate { object: Some(vm.new_object(target, None)), function: vm.intern(LEAF) };
            assert!(vm.store.set(object, CALLBACK, callback));
            Some(INVOKE)
        }
        Work::Assignment => Some("Sum"),
        Work::Output => Some("Output"),
        Work::State => {
            let state = vm.intern(STATE);
            vm.goto_state(object, state, NameId::NONE).unwrap();
            None
        }
    };
    let function = name.map(|n| vm.find_function(class, n).unwrap().unwrap());
    move |n| {
        if let Some(fields) = fields {
            let mut sum = 0;
            for i in 0..n {
                sum += black_box(vm.store.read(object, fields[i % fields.len()])) as i64;
            }
            sum
        } else if let Some(f) = &function {
            let mut sum = 0;
            for i in 0..n {
                let (object, class) = if receivers.is_empty() { (object, class) } else { receivers[i % receivers.len()] };
                let Some(Value::Int(value)) = black_box(vm.call(f, Some(object), class, []).unwrap()) else { panic!("missing result") };
                sum += i64::from(value);
            }
            sum
        } else {
            for _ in 0..n {
                vm.tick(object, 1.0 / 60.0).unwrap();
            }
            let Some(Value::Int(value)) = vm.store.get(object, FIELD) else { panic!("missing counter") };
            i64::from(value)
        }
    }
}

fn report(work: impl std::fmt::Debug, phase: &str, n: usize, mut samples: Vec<(u128, u64)>, checksum: i64) -> u64 {
    samples.sort_unstable();
    let time = |rank: usize| samples[rank].0 as f64 / n as f64;
    let counts = samples.iter().map(|s| s.1);
    let max = counts.clone().max().unwrap();
    println!("{work:?} {phase}: {:.1}/{:.1} ns, {}..{max} allocs/batch, checksum {checksum}",
        time(SAMPLES / 2), time((95 * SAMPLES).div_ceil(100) - 1), counts.min().unwrap());
    max
}

fn sample(run: &mut impl FnMut(usize) -> i64, n: usize, checksum: &mut i64) -> (u128, u64) {
    let mut elapsed = 0;
    let allocations = allocation_counter::measure(|| {
        let start = Instant::now();
        let value = run(n);
        elapsed = start.elapsed().as_nanos();
        *checksum += value;
    });
    (elapsed, allocations.count_total)
}

fn measure<F: FnMut(usize) -> i64>(work: impl Copy + std::fmt::Debug, prepare: impl Fn() -> F, initial: i64, expected: i64) -> u64 {
    let mut cold = 0;
    let samples = (0..SAMPLES).map(|_| sample(&mut prepare(), 1, &mut cold)).collect();
    assert_eq!(cold, initial * SAMPLES as i64);
    report(work, "first", 1, samples, cold);

    let mut run = prepare();
    black_box(run(WARMUP));
    let mut warm = 0;
    let samples = (0..SAMPLES).map(|_| sample(&mut run, BATCH, &mut warm)).collect();
    assert_eq!(warm, expected);
    report(work, "warm", BATCH, samples, warm)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Suite {
    All,
    Radius,
    States,
    Dispatch,
}

impl Suite {
    fn includes(self, work: Work) -> bool {
        match self {
            Self::All => true,
            Self::States => matches!(work, Work::Property | Work::State),
            Self::Radius => matches!(work, Work::CollidingActors),
            Self::Dispatch => matches!(work, Work::Property | Work::Virtual | Work::Output | Work::Alternating
                | Work::Overflow | Work::StringWide | Work::PickTarget),
        }
    }
}

fn measure_probes() {
    const ACTOR: &str = "Actor";
    const TICK: &str = "Tick";
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let field = p.int_property(actor, FIELD, 0);
    p.post_increment(actor);
    let state = p.state(actor, STATE);
    p.probe(state, 36);
    let tick = p.function(actor, TICK, 0);
    p.script(tick, Script::new().native(165).token(Token::InstanceVariable).object(field).token(Token::EndFunctionParms).return_void());
    let loader = load(&p, "vm-probes");
    for active in [false, true] {
        let prepare = || {
            let mut vm = Vm::new(loader.clone());
            let class = vm.find_class(PACKAGE, ACTOR).unwrap();
            let object = vm.new_object(class, None);
            if active {
                let state = vm.intern(STATE);
                vm.goto_state(object, state, NameId::NONE).unwrap();
            }
            move |n| {
                for _ in 0..n {
                    vm.event(object, TICK, []).unwrap();
                }
                let Some(Value::Int(value)) = vm.store.get(object, FIELD) else { panic!("missing counter") };
                i64::from(value)
            }
        };
        let total = SAMPLES * WARMUP + BATCH * SAMPLES * (SAMPLES + 1) / 2;
        if active {
            measure("StateTick", prepare, 1, total as i64);
        } else {
            measure("MaskedTick", prepare, 0, 0);
        }
    }
}

fn measure_math() {
    use Value::{Array, Float, Struct};
    let (loader, _) = loaders(false);
    let directions = || {
        let mut vm = Vm::new(loader.clone());
        move |n| {
            let mut sum = 0;
            for _ in 0..n {
                let Some(Value::Vector(v)) = vm.call_native("VRand", None, &mut []).unwrap() else { panic!() };
                sum += i64::from(v.x > 0.0) + 2 * i64::from(v.y > 0.0) + 4 * i64::from(v.z > 0.0);
            }
            sum
        }
    };
    assert_eq!(measure("Directions", directions, 3, 1_786_142), 0);
    for (name, count, input, expected) in [
        ("TwoPoints", 2, 0.5, 2.0_f32),
        ("FirstSegment", 64, 0.5, 2.0),
        ("LastSegment", 64, 62.5, 126.0),
        ("PastEnd", 64, 64.0, 0.0),
    ] {
        let points = (0..count).map(|i| Struct(vec![Float(i as f32), Float((2 * i + 1) as f32)])).collect();
        let curve = Struct(vec![Array(points)]);
        let prepare = || {
            let mut vm = Vm::new(loader.clone());
            let mut args = [curve.clone(), Float(input)];
            move |n| {
                let mut sum = 0;
                for _ in 0..n {
                    let result = vm.call_native("InterpCurveEval", None, black_box(&mut args)).unwrap();
                    let Some(Float(value)) = result else { panic!() };
                    sum += i64::from(value.to_bits());
                }
                sum
            }
        };
        let bits = i64::from(expected.to_bits());
        let allocations = measure(format_args!("{name}"), prepare, bits, bits * (SAMPLES * BATCH) as i64);
        assert_eq!(allocations, 0, "{name} allocated after warmup");
    }
}

fn measure_rounding() {
    for (name, expected) in [("Floor", -2), ("Ceil", -1)] {
        let mut p = PackageBuilder::new(PACKAGE);
        let class = p.class(CLASS, None);
        let native = p.native_function(class, name, 0);
        p.property(native, "N", PropertyType::Float, CPF_PARM);
        let probe = p.function(class, INVOKE, 0);
        let input = p.property(probe, "Input", PropertyType::Float, CPF_PARM);
        p.script(probe, Script::new().token(Token::Return).token(Token::FinalFunction).object(native)
            .token(Token::LocalVariable).object(input).token(Token::EndFunctionParms));
        let loader = load(&p, "vm-rounding");
        let prepare = || {
            let mut vm = Vm::new(loader.clone());
            let class = vm.find_class(PACKAGE, CLASS).unwrap();
            let object = vm.new_object(class, None);
            let function = vm.find_function(class, INVOKE).unwrap().unwrap();
            move |n| {
                let mut sum = 0;
                for _ in 0..n {
                    let args = [Value::Float(black_box(-1.5))];
                    let Some(Value::Float(value)) = vm.call(&function, Some(object), class, args).unwrap() else { panic!() };
                    sum += i64::from(value.to_bits());
                }
                sum
            }
        };
        let bits = i64::from((expected as f32).to_bits());
        measure(format_args!("{name}"), prepare, bits, bits * (SAMPLES * BATCH) as i64);
    }
}

fn measure_search() {
    let (loader, _) = loaders(false);
    let wide = WIDE_TEXT.repeat(LONG_UNITS / WIDE_TEXT.encode_utf16().count());
    let path = format!("{wide}#Start");
    let end = wide.encode_utf16().count() as i64;
    for (case, text, needle, expected) in [
        ("Path", TEXT, ".", 5),
        ("ClassName", TEXT, "Pawn", 17),
        ("WidePath", &path, "#", end),
        ("WideMiss", &path, "Missing", -1),
        ("WideMatch", &path, "\u{1f9ed}#", end - 2),
    ] {
        let prepare = || {
            let mut vm = Vm::new(loader.clone());
            let mut args = [Value::Str(text.into()), Value::Str(needle.into())];
            move |n| {
                let mut sum = 0;
                for _ in 0..n {
                    let Some(Value::Int(at)) = vm.call_native("InStr", None, black_box(&mut args)).unwrap() else { panic!() };
                    sum += i64::from(at);
                }
                sum
            }
        };
        let allocations = measure(format_args!("{case}"), prepare, expected, expected * (SAMPLES * BATCH) as i64);
        assert_eq!(allocations, 0, "{case} allocated after warmup");
    }
}

fn main() {
    let suite = match std::env::args().nth(1).as_deref() {
        Some("--movement") => return movement::measure_polls(),
        Some("--math") => return measure_math(),
        Some("--rounding") => return measure_rounding(),
        Some("--search") => return measure_search(),
        Some("--roles") => return roles::measure_roles(),
        Some("--probes") => return measure_probes(),
        Some("--states") => Suite::States,
        Some("--radius") => Suite::Radius,
        Some("--dispatch") => Suite::Dispatch,
        None => Suite::All,
        Some(other) => panic!("unknown suite {other}, expected --movement, --roles, --math, --rounding, --search, --radius, --states, --dispatch or --probes"),
    };
    let (standard, dispatch) = loaders(suite == Suite::States);
    let lookups = lookup_loader();
    let controllers = targets::loader();
    let (nearby, moving) = radius::loaders();
    println!("{SAMPLES} samples, first use x1, warmup {WARMUP}, warm x{BATCH}, median/p95 per operation");
    for work in [Work::Property, Work::Virtual, Work::Assignment, Work::Output, Work::State,
        Work::Alternating, Work::Overflow, Work::Delegate, Work::StringWrite, Work::ObjectPath, Work::Fields, Work::Collisions,
        Work::ObjectMiss, Work::UserPath, Work::StringLong, Work::StringWide, Work::LoadedMiss, Work::PickTarget, Work::PickShared,
        Work::CollidingActors] {
        if !suite.includes(work) {
            continue;
        }
        let loader = match work {
            Work::Alternating | Work::Overflow | Work::Delegate => &dispatch,
            Work::StringWrite | Work::StringLong | Work::StringWide | Work::ObjectPath | Work::ObjectMiss
                | Work::UserPath | Work::Fields | Work::Collisions | Work::LoadedMiss => &lookups,
            Work::PickTarget | Work::PickShared => &controllers,
            Work::CollidingActors => &nearby,
            _ => &standard,
        };
        let initial = match work {
            Work::Property | Work::Virtual | Work::Alternating | Work::Overflow => 7,
            Work::StringWrite => TEXT.len() as i64,
            Work::StringLong | Work::StringWide => LONG_UNITS as i64,
            Work::ObjectPath | Work::UserPath => 17,
            Work::ObjectMiss | Work::LoadedMiss => 0,
            Work::PickTarget => i64::from(targets::COUNT),
            Work::CollidingActors => i64::from(radius::CHECKSUM),
            Work::Fields | Work::Collisions | Work::PickShared => 1,
            Work::Delegate | Work::Assignment | Work::Output | Work::State => 8,
        };
        let start = 7 + WARMUP as i64;
        let n = (BATCH * SAMPLES) as i64;
        let expected = match work {
            Work::Property | Work::Virtual | Work::StringWrite | Work::StringLong | Work::StringWide
                | Work::ObjectPath | Work::ObjectMiss | Work::UserPath | Work::LoadedMiss
                | Work::PickTarget | Work::PickShared | Work::CollidingActors => initial * n,
            Work::Fields | Work::Collisions => 10 * (n / 4),
            Work::Alternating => 15 * (n / 2),
            Work::Overflow => 9 * n,
            Work::Delegate => 8 * n,
            Work::Assignment | Work::Output => n * start + n * (n + 1) / 2,
            Work::State => SAMPLES as i64 * start + n * (SAMPLES as i64 + 1) / 2,
        };
        measure(work, || prepare(loader.clone(), work), initial, expected);
    }
    if matches!(suite, Suite::All | Suite::Radius) {
        radius::measure_movement(moving);
    }
    if matches!(suite, Suite::All | Suite::Dispatch) {
        targets::verify(controllers);
    }
}
