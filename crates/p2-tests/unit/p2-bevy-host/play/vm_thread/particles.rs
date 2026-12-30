use super::*;
use p2_test_package::{PackageBuilder, PropertyType as Ty};
use p2_unreal::{Value, classes::{Actor, BeamEmitter}};

#[test]
fn actor_beams_read_their_own_targets_from_birth_through_replacement_and_removal() {
    let mut package = PackageBuilder::new("Fixture");
    let range = package.struct_type("Range");
    for name in ["Min", "Max"] {
        package.property(range, name, Ty::Float, 0);
    }
    let offsets = package.struct_type("RangeVector");
    let vector = package.struct_type("Vector");
    for name in ["X", "Y", "Z"] {
        package.property(offsets, name, Ty::Struct(range), 0);
        package.property(vector, name, Ty::Float, 0);
    }
    let point = package.struct_type("ParticleBeamEndPoint");
    package.property(point, "ActorTag", Ty::Name, 0);
    package.property(point, "Offset", Ty::Struct(offsets), 0);
    package.property(point, "Weight", Ty::Float, 0);
    let actor = package.class("Actor", None);
    package.property(actor, "Tag", Ty::Name, 0);
    package.property(actor, "bDeleteMe", Ty::Bool, 0);
    package.property(actor, "Location", Ty::Struct(vector), 0);
    let group = package.class("Emitter", Some(actor));
    package.array_property(group, "Emitters", Ty::Object, 0);
    let child = package.class("ParticleEmitter", None);
    package.property(child, "InitialDelayRange", Ty::Struct(range), 0);
    let beam = package.class("BeamEmitter", Some(child));
    package.property(beam, "DetermineEndPointBy", Ty::Byte, 0);
    package.array_property(beam, "BeamEndPoints", Ty::Struct(point), 0);
    package.array_property(beam, "HitActors", Ty::Object, 0);
    let dir = package.write_to_temp("beam-handoff").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load("Fixture").unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [actor, a, b, first, second] = ["Emitter", "BeamEmitter", "BeamEmitter", "Actor", "Actor"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    let x = Vector::new(100.0, 0.0, 0.0);
    let y = Vector::new(0.0, 200.0, 0.0);
    let span = |value| Value::Struct(vec![Value::Float(value); 2]);
    for (id, tag, target, at) in [(a, "LightA", first, x), (b, "LightB", second, y)] {
        let tag = vm.intern(tag);
        assert!(vm.store.set(target, Actor::Tag, Value::Name(tag)));
        assert!(vm.store.set(target, Actor::Location, Value::Vector(at)));
        let point = Value::Struct(vec![Value::Name(tag), Value::Struct(vec![span(0.0); 3]), Value::Float(1.0)]);
        assert!(vm.store.set(id, BeamEmitter::BeamEndPoints, Value::Array(vec![point])));
        assert!(vm.store.set(id, BeamEmitter::DetermineEndPointBy, Value::Byte(3)));
    }
    let mut reads = ParticleReads::new(&vm);
    let order = |vm: &mut Vm<Arc<Loader>>, children: &[ObjectId]| {
        let array = children.iter().map(|&id| Value::Object(Some(id))).collect();
        assert!(vm.store.set(actor, classes::Emitter::Emitters, Value::Array(array)));
    };
    order(&mut vm, &[a]);
    let born = Spawned {
        actor, emitter: emitter_actor(&vm, actor), mesh: None, skeletal: None, sprite: None, corona: None, restyled: false,
    };
    let mut frame = ParticleFrame::default();
    reads.read_beam_ends(&mut vm, &mut frame, &[born]);
    assert_eq!(frame.beam_ends.len(), 1);
    assert_eq!(frame.beam_ends[0].locations, [Some(x)]);
    let mut sample = |vm: &mut Vm<Arc<Loader>>| {
        let mut frame = ParticleFrame::default();
        let mark = vm.store.stamp();
        vm.store.next_stamp();
        frame.emitter_changes = reads.emitter_values.changes(vm, &[actor], mark);
        reads.read_beam_ends(vm, &mut frame, &[]);
        let mut found: Vec<_> = frame.beam_ends.into_iter().map(|beam| (beam.child, beam.locations)).collect();
        found.sort_by_key(|pair| pair.0);
        found
    };
    assert!(vm.store.set(b, classes::ParticleEmitter::InitialDelayRange, span(0.25)));
    order(&mut vm, &[b]);
    assert_eq!(sample(&mut vm), [(b, vec![])]);
    assert!(vm.store.set(b, classes::ParticleEmitter::InitialDelayRange, span(0.0)));
    assert_eq!(sample(&mut vm), [(b, vec![Some(y)])]);
    order(&mut vm, &[b, a]);
    assert_eq!(sample(&mut vm), [(a, vec![Some(x)]), (b, vec![Some(y)])]);
    assert!(vm.store.set(second, Actor::Location, Value::Vector(x + y)));
    assert_eq!(sample(&mut vm), [(a, vec![Some(x)]), (b, vec![Some(x + y)])]);
    assert!(vm.store.set(a, BeamEmitter::DetermineEndPointBy, Value::Byte(0)));
    assert_eq!(sample(&mut vm), [(b, vec![Some(x + y)])]);
    assert!(vm.destroy(second).unwrap());
    assert!(vm.store.is_deleted(second));
    assert_eq!(sample(&mut vm), [(b, vec![None])]);
    order(&mut vm, &[]);
    assert!(sample(&mut vm).is_empty());
}
