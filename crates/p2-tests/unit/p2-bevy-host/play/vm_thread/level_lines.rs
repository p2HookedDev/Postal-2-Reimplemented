use super::*;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};
use p2_unreal::{ESoundOcclusion, Value};

fn lines_package(name: &str) -> (PackageBuilder, i32) {
    let mut package = PackageBuilder::new(name);
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let class = package.class("Actor", None);
    package.property(class, "Location", PropertyType::Struct(vector), 0);
    for name in ["CollisionRadius", "CollisionHeight"] {
        package.property(class, name, PropertyType::Float, 0);
    }
    for name in ["bStatic", "bMovable", "bCollideActors", "bBlockZeroExtentTraces", "bWorldGeometry"] {
        package.property(class, name, PropertyType::Bool, 0);
    }
    package.property(class, "SoundOcclusion", PropertyType::Byte, 0);
    package.property(class, "Owner", PropertyType::Object, 0);
    (package, class)
}

#[test]
fn the_overlay_is_sent_when_live_world_geometry_changes() {
    let (package, _) = lines_package("Lines");
    let dir = package.write_to_temp("level-lines").expect("the package is written");
    let mut loader = Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
    loader.load("Lines").expect("the package loads");
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Lines", "Actor").expect("the class is found");
    let mut reads = LevelLineReads::default();
    let mut read = |vm: &mut Vm<Arc<Loader>>, new: &[ObjectId]| {
        let mut frame = ParticleFrame::default();
        reads.read(vm, new, &[], &mut frame);
        frame.level_lines
    };
    assert!(read(&mut vm, &[]).is_some());
    let bucket = vm.new_object(class, None);
    for flag in [classes::Actor::bCollideActors, classes::Actor::bBlockZeroExtentTraces, classes::Actor::bWorldGeometry] {
        vm.store.set(bucket, flag, Value::Bool(true));
    }
    vm.store.set(bucket, classes::Actor::CollisionRadius, Value::Float(10.0));
    vm.store.set(bucket, classes::Actor::CollisionHeight, Value::Float(10.0));
    let world = Arc::clone(vm.static_world());
    let (from, to) = (Vector::new(0.0, 0.0, 100.0), Vector::new(0.0, 0.0, -100.0));
    let lines = read(&mut vm, &[bucket]).expect("the bucket is world geometry the static world does not hold");
    assert!(world.line_now(from, to, &lines, None).is_some());
    assert!(read(&mut vm, &[]).is_none());
    vm.store.set(bucket, classes::Actor::bCollideActors, Value::Bool(false));
    let lines = read(&mut vm, &[bucket]).expect("the bucket stopped blocking");
    assert!(world.line_now(from, to, &lines, None).is_none());
}

#[test]
fn a_fixed_cylinder_resized_after_map_load_stops_particles_at_its_new_size() {
    use classes::Actor;
    const RADIUS: f32 = 20.0;
    const UNTOUCHED_X: f32 = 200.0;
    const COLUMNS: [f32; 5] = [5.0, 15.0, 40.0, UNTOUCHED_X + 15.0, UNTOUCHED_X + 25.0];
    const POSTS: [(&str, f32); 2] = [("Resized", 0.0), ("Untouched", UNTOUCHED_X)];
    let (mut package, actor) = lines_package("Posts");
    let info = package.class("LevelInfo", Some(actor));
    package.object(info, "MapLevel");
    package.class("GameInfo", Some(actor));
    let post = package.class("Post", Some(actor));
    let location = Actor::Location.declared().name;
    for size in [Actor::CollisionRadius, Actor::CollisionHeight].map(|field| field.declared().name) {
        package.default_value(post, size, DefaultValue::Float(RADIUS));
    }
    for flag in [Actor::bStatic, Actor::bWorldGeometry, Actor::bCollideActors, Actor::bBlockZeroExtentTraces].map(|field| field.declared().name) {
        package.default_value(post, flag, DefaultValue::Bool(true));
    }
    for (name, x) in POSTS {
        let placed = package.object(post, name);
        package.default_value(placed, location, DefaultValue::Vector([x, 0.0, 0.0]));
    }
    let dir = package.write_to_temp("resized-post").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    let map = loader.load("Posts").unwrap();
    let loader = Arc::new(loader);
    let mut vm = Vm::new(Arc::clone(&loader));
    let game = vm.find_class("Posts", "GameInfo").unwrap();
    let errors = vm.begin_play(map, game, "").unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    let posts = POSTS.map(|(name, _)| vm.stub(&format!("Posts.{name}"), "Post"));
    assert!(posts.iter().all(|&post| vm.static_line_cached(post)), "the map load did not cache both posts");
    let Slot::Here(mut sim) = PlayWorld::new(vm, loader, Vec3::ZERO, None).sim else { panic!("a new world holds its simulation") };

    let mut lines = Arc::<LineOverlay>::default();
    for resize in [None, Some((10.0, RADIUS)), Some((50.0, RADIUS)), Some((RADIUS, 10.0)), Some((RADIUS, 50.0)), Some((RADIUS, RADIUS))] {
        if let Some((radius, height)) = resize {
            let resized = sim.vm.call_native("SetCollisionSize", Some(posts[0]), &mut [Value::Float(radius), Value::Float(height)]).unwrap();
            assert_eq!(resized, Some(Value::Bool(true)));
        }
        let photo = photo::PhotoMode::read(&mut sim.vm);
        sim.begin_reads(photo);
        let mut frame = ParticleFrame::default();
        let Simulation { vm, level_lines, .. } = &mut *sim;
        level_lines.read(vm, &[], &[], &mut frame);
        lines = frame.level_lines.unwrap_or(lines);
        let (radius, height) = resize.unwrap_or((RADIUS, RADIUS));
        let vertical = COLUMNS.map(|x| ([100.0, -100.0].map(|z| Vector::new(x, 0.0, z)), x < radius || (x - UNTOUCHED_X).abs() < RADIUS));
        let horizontal = [15.0, 40.0].map(|z| ([100.0, -100.0].map(|x| Vector::new(x, 0.0, z)), z < height));
        for ([from, to], inside) in vertical.into_iter().chain(horizontal) {
            let traced = vm.call_native("FastTrace", None, &mut [Value::Vector(to), Value::Vector(from)]).unwrap();
            assert_eq!(traced, Some(Value::Bool(!inside)), "script trace after {resize:?} from {from:?}");
            let stopped = vm.static_world().line_now(from, to, &lines, None).is_some();
            assert_eq!(stopped, inside, "particle line after {resize:?} from {from:?}");
        }
    }
    assert!(sim.level_lines.off.is_empty() && sim.level_lines.shapes.is_empty());
}

#[test]
fn a_mover_muffles_an_emitter_with_static_mesh_occlusion_and_lets_particles_through() {
    use classes::Actor;
    const PACKAGE: &str = "Doors";
    const SIZE: f32 = 10.0;
    const CLEAR: [bool; 2] = [true, true];
    const BLOCKED: [bool; 2] = [false, false];
    let (mut package, actor) = lines_package(PACKAGE);
    package.class("Emitter", Some(actor));
    let door = package.class("Mover", Some(actor));
    for size in [Actor::CollisionRadius, Actor::CollisionHeight].map(|field| field.declared().name) {
        package.default_value(door, size, DefaultValue::Float(SIZE));
    }
    for flag in [Actor::bMovable, Actor::bCollideActors, Actor::bBlockZeroExtentTraces].map(|field| field.declared().name) {
        package.default_value(door, flag, DefaultValue::Bool(true));
    }
    let dir = package.write_to_temp("muffling-mover").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load(PACKAGE).unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [mover, emitter] = ["Mover", "Emitter"].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    assert!(vm.store.is_a(mover, Kind::Mover) && vm.store.is_a(emitter, Kind::Emitter));
    assert!(!vm.store.read_or(mover, Actor::bWorldGeometry, true));
    let (listener, sound) = (Vector::new(0.0, 0.0, 100.0), Vector::new(0.0, 0.0, -100.0));
    vm.store.set(emitter, Actor::Location, Value::Vector(sound));

    let mut reads = LevelLineReads::default();
    let mut lines = Arc::<LineOverlay>::default();
    let mut audible = |vm: &mut Vm<Arc<Loader>>, written: &[ObjectId]| {
        let mut frame = ParticleFrame::default();
        reads.read(vm, written, &[emitter], &mut frame);
        if let Some(sent) = frame.level_lines {
            lines = sent;
        }
        let world = Arc::clone(vm.static_world());
        for source in [None, lines.source(emitter.0)] {
            assert!(world.line_now(listener, sound, &lines, source).is_none(), "the mover stopped a particle");
        }
        let occlusion = ESoundOcclusion::of(vm, Some(emitter));
        [vm.is_audible_at(sound, listener, Some(emitter), occlusion), world.sound_line_clear(listener, sound, &lines, Some(emitter.0))]
    };

    assert_eq!(audible(&mut vm, &[]), CLEAR, "default occlusion checks the level only");
    vm.store.set(emitter, Actor::SoundOcclusion, Value::Byte(ESoundOcclusion::StaticMeshes as u8));
    assert_eq!(audible(&mut vm, &[]), BLOCKED, "the new occlusion mode checks a mover read before the change");

    vm.store.set(emitter, Actor::Owner, Value::Object(Some(mover)));
    assert_eq!(audible(&mut vm, &[]), CLEAR, "a mover does not muffle an emitter it owns");
    vm.store.set(emitter, Actor::Owner, Value::Object(None));
    assert_eq!(audible(&mut vm, &[]), BLOCKED, "the mover no longer owns the emitter");

    for (x, expected) in [(5.0 * SIZE, CLEAR), (0.0, BLOCKED)] {
        let mut place = [Value::Vector(Vector::new(x, 0.0, 0.0)), Value::Bool(true)];
        assert_eq!(vm.call_native("SetLocation", Some(mover), &mut place).unwrap(), Some(Value::Bool(true)));
        assert_eq!(audible(&mut vm, &[mover]), expected, "the mover is at x {x}");
    }
    for (collides, expected) in [(false, CLEAR), (true, BLOCKED)] {
        vm.call_native("SetCollision", Some(mover), &mut [Value::Bool(collides)]).unwrap();
        assert_eq!(audible(&mut vm, &[mover]), expected, "the mover collides: {collides}");
    }
    vm.store.set(mover, Actor::bBlockZeroExtentTraces, Value::Bool(false));
    assert_eq!(audible(&mut vm, &[mover]), CLEAR, "the mover does not block lines");
}
