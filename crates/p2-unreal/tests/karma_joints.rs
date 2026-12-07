mod common;

use common::{DT, game_dir, object_of, start_single_player, vector};
use p2_math::{Rotator, Vector};
use p2_package::Loader;
use p2_unreal::{ObjectId, Value, Vm};

const KARMA_UNIT: f32 = 50.0;
const PUSH: f32 = 10_000.0;
const MAPS: [&str; 4] = ["WestMall", "Napalm", "Compound", "Brewery"];

fn rotation(vm: &Vm<&Loader>, actor: ObjectId) -> Rotator {
    match vm.store.get(actor, "Rotation") {
        Some(Value::Rotator(rotation)) => rotation,
        _ => Rotator::default(),
    }
}

fn on_body(vm: &Vm<&Loader>, body: Option<ObjectId>, local: Vector) -> Vector {
    let Some(body) = body else { return local };
    let [x, y, z] = rotation(vm, body).axes();
    Vector::from(vector(vm, body, "Location")) + x * local.x + y * local.y + z * local.z
}

fn anchor_gap(vm: &Vm<&Loader>, joint: ObjectId, bodies: [Option<ObjectId>; 2]) -> f32 {
    let [first, second] = ["KPos1", "KPos2"].map(|pos| Vector::from(vector(vm, joint, pos)) * KARMA_UNIT);
    (on_body(vm, bodies[0], first) - on_body(vm, bodies[1], second)).size()
}

struct Joined {
    joint: ObjectId,
    bodies: [Option<ObjectId>; 2],
    start: f32,
    worst: f32,
}

fn pushed_joints(map: &str, dir: &std::path::Path) -> Vec<Settled> {
    let mut loader = Loader::open(&dir.join("System")).unwrap();
    loader.load_scripts().unwrap();
    let id = loader.load(map).unwrap();
    loader.load_imports(id).unwrap();
    loader.load_imported(&["StaticMesh"]).unwrap();
    let (mut vm, _, _) = start_single_player(dir, &loader, id);
    let tick = |vm: &mut Vm<&Loader>| assert!(vm.tick_level(DT).is_empty());
    for _ in 0..5 {
        tick(&mut vm);
    }
    let mut joined: Vec<Joined> = vm
        .actors()
        .filter(|&a| vm.store.is_a(a, "KConstraint"))
        .map(|joint| Joined { joint, bodies: ["KConstraintActor1", "KConstraintActor2"].map(|name| object_of(&vm, joint, name)), start: 0.0, worst: 0.0 })
        .filter(|joined| joined.bodies[0].is_some())
        .collect();
    for j in &mut joined {
        j.start = anchor_gap(&vm, j.joint, j.bodies);
    }
    let seconds: Vec<Option<Vector>> = joined.iter().map(|j| j.bodies[1].map(|b| Vector::from(vector(&vm, b, "Location")))).collect();
    for j in &joined {
        let Some(first) = j.bodies[0] else { continue };
        let [x, y, z] = rotation(&vm, first).axes();
        let primary = Vector::from(vector(&vm, j.joint, "KPriAxis1"));
        let axis = (x * primary.x + y * primary.y + z * primary.z).normalize();
        let axis = if axis.size() > 0.5 { axis } else { Vector::new(0.0, 0.0, 1.0) };
        let side = axis.cross(if axis.z.abs() < 0.9 { Vector::new(0.0, 0.0, 1.0) } else { Vector::new(1.0, 0.0, 0.0) }).normalize();
        let at = on_body(&vm, Some(first), Vector::from(vector(&vm, j.joint, "KPos1")) * KARMA_UNIT) + side * 40.0;
        vm.call_native("KAddImpulse", Some(first), &mut [Value::Vector(axis.cross(side) * PUSH), Value::Vector(at)]).unwrap();
    }
    for _ in 0..300 {
        tick(&mut vm);
        for j in &mut joined {
            j.worst = j.worst.max(anchor_gap(&vm, j.joint, j.bodies));
        }
    }
    joined
        .iter()
        .zip(seconds)
        .map(|(j, second_at)| {
            let moved = j.bodies[1].zip(second_at).map(|(b, at)| (Vector::from(vector(&vm, b, "Location")) - at).size());
            let path = |actor: Option<ObjectId>| actor.map_or("world".to_owned(), |a| vm.store.object(a).path.clone());
            Settled {
                line: format!("{} {} + {}: start gap {:.1}, worst gap {:.1}, second moved {moved:?}", vm.store.object(j.joint).path, path(j.bodies[0]), path(j.bodies[1]), j.start, j.worst),
                end_gap: anchor_gap(&vm, j.joint, j.bodies),
            }
        })
        .collect()
}

struct Settled {
    line: String,
    end_gap: f32,
}

#[test]
fn a_pushed_joint_keeps_its_bodies_together_and_drags_the_second_along() {
    let Some(dir) = game_dir() else { return };
    let settled: Vec<Settled> = MAPS.iter().flat_map(|map| pushed_joints(map, &dir)).collect();
    let report: Vec<String> = settled.iter().map(|s| format!("{}, end gap {:.1}", s.line, s.end_gap)).collect();
    eprintln!("{}", report.join("\n"));
    assert!(settled.iter().all(|s| s.end_gap < 10.0), "a joint came apart:\n{}", report.join("\n"));
}

#[test]
fn a_body_leaving_karma_ends_the_joints_that_hold_it() {
    let Some(dir) = game_dir() else { return };
    let mut loader = Loader::open(&dir.join("System")).unwrap();
    loader.load_scripts().unwrap();
    let id = loader.load("Napalm").unwrap();
    loader.load_imports(id).unwrap();
    loader.load_imported(&["StaticMesh"]).unwrap();
    let (mut vm, _, _) = start_single_player(&dir, &loader, id);
    for _ in 0..5 {
        assert!(vm.tick_level(DT).is_empty());
    }
    let named = |vm: &Vm<&Loader>, name: &str| vm.actors().find(|&a| vm.store.object(a).path.ends_with(&format!(".{name}"))).unwrap();
    let hose = named(&vm, "KActor25");
    vm.call_native("SetPhysics", Some(hose), &mut [Value::Byte(0)]).unwrap();
    assert!(vm.tick_level(DT).is_empty());
    let physics = |vm: &Vm<&Loader>, joint: &str| vm.store.get(named(vm, joint), "Physics");
    assert_eq!([physics(&vm, "KBSJoint5"), physics(&vm, "KBSJoint9"), physics(&vm, "KBSJoint8")], [Some(Value::Byte(0)), Some(Value::Byte(0)), Some(Value::Byte(13))]);
}
