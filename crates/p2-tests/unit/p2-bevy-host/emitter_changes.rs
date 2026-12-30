#[test]
fn particle_commands_keep_the_spawn_mode_and_restore_the_current_line() {
    use p2_math::{Rotator, Vector};
    use p2_particles::{EmitterSettings, Range};

    let start = Vector::new(1.0, 0.0, 0.0);
    let end = Vector::new(2.0, 0.0, 0.0);
    for (kind, survivors) in [(ParticleSpawn::Direct, 0), (ParticleSpawn::Line([end, start]), 0), (ParticleSpawn::Forced, 1)] {
        let props = EmitterProperties {
            max_particles: 1,
            automatic_initial_spawning: false,
            respawn_dead_particles: false,
            lifetime_range: Range::new(0.125, 0.125),
            line_start: start,
            line_end: end,
            ..EmitterProperties::default()
        };
        let mut simulation = Emitter::new(EmitterSettings::default(), vec![props], 1);
        let command = ParticleCommand::Spawn { emitter: ObjectId(1), offset: Vector::ZERO, kind };
        apply_command(&mut simulation, 0, command.with_properties(|_| unreachable!()));
        let current = simulation.emitters()[0].props();
        assert_eq!((current.line_start, current.line_end), (start, end));
        assert_eq!(simulation.emitters()[0].live_particles(), 1);
        simulation.tick(0.25, Vector::ZERO, Rotator::ZERO);
        assert_eq!(simulation.emitters()[0].live_particles(), survivors, "{kind:?}");
    }
}

#[test]
fn emitter_references_resolve_in_the_original_script_array_before_removing_empty_slots() {
    use p2_test_package::{PackageBuilder, PropertyType};
    use p2_unreal::Value;
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Emitter", None);
    package.array_property(actor, "Emitters", PropertyType::Object, 0);
    let child = package.class("ParticleEmitter", None);
    for field in ["AddLocationFromOtherEmitter", "AddVelocityFromOtherEmitter", "SpawnFromOtherEmitter"] {
        package.property(child, field, PropertyType::Int, 0);
    }
    let beam = package.class("BeamEmitter", Some(child));
    package.property(beam, "BranchEmitter", PropertyType::Int, 0);
    let dir = package.write_to_temp("sparse-emitter-references").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load("Fixture").unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [actor, source, target, tail] = ["Emitter", "BeamEmitter", "ParticleEmitter", "ParticleEmitter"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    for (field, index) in [("AddLocationFromOtherEmitter", 1), ("AddVelocityFromOtherEmitter", 2), ("SpawnFromOtherEmitter", 10), ("BranchEmitter", 3)] {
        assert!(vm.store.set(source, field, Value::Int(index)));
    }
    for trailing_hole in [false, true] {
        let mut slots = vec![Some(source), None, Some(target), Some(tail)];
        if trailing_hole {
            slots.push(None);
        }
        assert!(vm.store.set(actor, classes::Emitter::Emitters, Value::Array(slots.into_iter().map(Value::Object).collect())));
        let born = crate::actors::emitter_actor(&vm, actor).unwrap();
        assert_eq!(born.objects, [source, target, tail]);
        let p = &born.emitters[0].0;
        assert_eq!(p.add_location_from_other_emitter, None);
        assert_eq!(p.add_velocity_from_other_emitter, Some(1));
        assert_eq!(p.spawn_from_other_emitter, (!trailing_hole).then_some(2));
        assert_eq!(p.beam.branch_emitter, Some(2));
    }
}

#[test]
fn an_empty_emitter_can_receive_children_after_it_is_first_seen() {
    use p2_test_package::{PackageBuilder, PropertyType};
    use p2_unreal::Value;
    let mut package = PackageBuilder::new("Fixture");
    let emitter = package.class("Emitter", None);
    package.array_property(emitter, "Emitters", PropertyType::Object, 0);
    package.class("ModEffect", Some(emitter));
    let particles = package.class("ParticleEmitter", None);
    package.property(particles, "AlphaRef", PropertyType::Byte, 0);
    let sprite = package.class("SpriteEmitter", Some(particles));
    package.class("ModParticle", Some(sprite));
    package.class("MeshEmitter", Some(particles));
    let dir = package.write_to_temp("edited-emitter-list").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load("Fixture").unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [actor, smoke, debris, dust] = ["ModEffect", "ModParticle", "MeshEmitter", "ModParticle"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    let mut values = EmitterValues::default();
    let mut sample = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>| {
        let mark = vm.store.stamp();
        vm.store.next_stamp();
        values.changes(vm, &[actor], mark)
    };
    assert!(crate::actors::emitter_actor(&vm, smoke).is_none());
    assert!(crate::actors::emitter_actor(&vm, actor).unwrap().objects.is_empty());
    assert_eq!(sample(&mut vm).len(), 1);
    for order in [
        vec![Some(smoke), None, Some(debris)],
        vec![Some(debris), None, Some(smoke)],
        vec![Some(debris), Some(smoke), None],
        vec![Some(debris), Some(dust)],
        vec![],
        vec![Some(smoke)],
    ] {
        let members = order.iter().copied().map(Value::Object).collect();
        assert!(vm.store.set(actor, classes::Emitter::Emitters, Value::Array(members)));
        let sent = sample(&mut vm);
        assert_eq!(sent.len(), 1, "{order:?}");
        let (expected, slots) = EmitterSlots::collect(order.into_iter());
        assert_eq!(sent[0].actor, actor);
        assert_eq!(sent[0].slots, Some(slots));
        assert!(sent[0].children.iter().map(|entry| entry.object).eq(expected));
        assert!(sample(&mut vm).is_empty());
    }
    let both = Value::Array(vec![Value::Object(Some(smoke)), Value::Object(None), Value::Object(Some(smoke))]);
    assert!(vm.store.set(actor, classes::Emitter::Emitters, both));
    let _ = sample(&mut vm);
    assert!(vm.store.set(smoke, "AlphaRef", Value::Byte(123)));
    let sent = sample(&mut vm);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].slots.is_none());
    assert!(sent[0].children.iter().map(|child| (child.index, child.props.alpha_ref)).eq([(0, 123), (1, 123)]));
}

#[test]
fn the_host_uses_the_cached_strip_direction_even_after_it_is_cleared() {
    use p2_math::Vector;
    use p2_test_package::{PackageBuilder, PropertyType as Ty};
    use p2_unreal::{Value, classes::StripEmitter as Strip};

    let mut package = PackageBuilder::new("Fixture");
    let vector = package.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        package.property(vector, axis, Ty::Float, 0);
    }
    let base = package.class("Actor", None);
    let owner = package.class("Emitter", Some(base));
    package.array_property(owner, "Emitters", Ty::Object, 0);
    let particles = package.class("ParticleEmitter", None);
    package.property(particles, "Initialized", Ty::Bool, 0);
    let strip = package.class("StripEmitter", Some(particles));
    for name in ["ProjectionNormal", "RealProjectionNormal"] {
        package.property(strip, name, Ty::Struct(vector), 0);
    }
    let dir = package.write_to_temp("strip-projection-changes").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load("Fixture").unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [actor, child] = ["Emitter", "StripEmitter"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    let raw = Vector::new(0.0, 3.0, 0.0);
    assert!(vm.store.set(actor, classes::Emitter::Emitters, Value::Array(vec![Value::Object(Some(child))])));
    assert!(vm.store.set(child, Strip::ProjectionNormal, Value::Vector(raw)));
    vm.tick_actor(actor, 0.0).unwrap();
    let mut values = EmitterValues::default();
    let mut objects = Vec::new();
    let mut slots = EmitterSlots::default();
    let mut simulation = Emitter::new(Default::default(), Vec::new(), 1);
    let mut sample = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>| {
        let changes = values.changes(vm, &[actor], vm.store.stamp());
        vm.store.next_stamp();
        assert_eq!(changes.len(), 1);
        for batch in changes {
            batch.apply(&mut simulation, &mut objects, &mut slots, |_, _, _, _| {});
        }
        let props = simulation.emitters()[0].props();
        (props.projection_normal, props.real_projection_normal)
    };
    assert_eq!(sample(&mut vm), (raw, raw.safe_normal()));
    let edit = Vector::new(2.0, 0.0, 0.0);
    assert!(vm.store.set(child, Strip::ProjectionNormal, Value::Vector(edit)));
    assert_eq!(sample(&mut vm), (edit, raw.safe_normal()));
    vm.call_native("SetProjectionNormal", Some(child), &mut [Value::Vector(Vector::ZERO)]).unwrap();
    assert_eq!(sample(&mut vm), (Vector::ZERO, Vector::ZERO));
}

#[test]
fn a_live_static_mesh_change_reaches_the_host() {
    use p2_particles::EmitterKind::{Mesh, Sprite};
    use p2_test_package::{PackageBuilder, PropertyType};
    use p2_unreal::Value;

    let mut package = PackageBuilder::new("Fixture");
    let emitter = package.class("Emitter", None);
    package.array_property(emitter, "Emitters", PropertyType::Object, 0);
    let particles = package.class("ParticleEmitter", None);
    package.property(particles, "Texture", PropertyType::Object, 0);
    let meshes = package.class("MeshEmitter", Some(particles));
    package.property(meshes, "StaticMesh", PropertyType::Object, 0);
    package.class("SpriteEmitter", Some(particles));
    let dir = package.write_to_temp("live-emitter-mesh").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load("Fixture").unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [actor, debris, smoke] = ["Emitter", "MeshEmitter", "SpriteEmitter"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    let [first, second] = ["Debris.First", "Debris.Second"].map(|path| vm.stub(path, "StaticMesh"));
    let [grey, black] = ["Smoke.Grey", "Smoke.Black"].map(|path| vm.stub(path, "Texture"));
    let children = [debris, smoke].map(|child| Value::Object(Some(child))).to_vec();
    assert!(vm.store.set(actor, classes::Emitter::Emitters, Value::Array(children)));
    assert!(vm.store.set(debris, classes::MeshEmitter::StaticMesh, Value::Object(Some(first))));
    for child in [debris, smoke] {
        assert!(vm.store.set(child, classes::ParticleEmitter::Texture, Value::Object(Some(grey))));
    }

    let path = |path: &str| Some(path.to_owned());
    let born = crate::actors::emitter_actor(&vm, actor).unwrap().emitters;
    let born: Vec<_> = born.into_iter().map(|(properties, resource)| (properties.kind, resource)).collect();
    assert_eq!(born, [(Mesh, path("Debris.First")), (Sprite, path("Smoke.Grey"))]);

    let mut values = EmitterValues::default();
    let mut sent = |vm: &Vm<std::sync::Arc<p2_package::Loader>>| -> Vec<_> {
        let changes = values.changes(vm, &[actor], vm.store.stamp());
        changes.into_iter().flat_map(|batch| batch.children).map(|child| (child.object, child.props.kind, child.path)).collect()
    };
    assert_eq!(sent(&vm), [(debris, Mesh, path("Debris.First")), (smoke, Sprite, path("Smoke.Grey"))]);

    vm.store.next_stamp();
    assert!(vm.store.set(debris, classes::MeshEmitter::StaticMesh, Value::Object(Some(second))));
    assert_eq!(sent(&vm), [(debris, Mesh, path("Debris.Second"))]);

    vm.store.next_stamp();
    assert!(vm.store.set(debris, classes::MeshEmitter::StaticMesh, Value::Object(None)));
    assert_eq!(sent(&vm), [(debris, Mesh, None)], "a cleared mesh does not fall back to the texture");

    vm.store.next_stamp();
    assert!(vm.store.set(smoke, classes::ParticleEmitter::Texture, Value::Object(Some(black))));
    assert_eq!(sent(&vm), [(smoke, Sprite, path("Smoke.Black"))]);
}
