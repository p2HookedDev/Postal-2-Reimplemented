use super::*;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};
use p2_unreal::Value;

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
    for name in ["bStatic", "bCollideActors", "bBlockZeroExtentTraces", "bWorldGeometry"] {
        package.property(class, name, PropertyType::Bool, 0);
    }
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
    let Slot::Here(mut sim) = PlayWorld::new(vm, loader, Vec3::ZERO, None, PathBuf::new()).sim else { panic!("a new world holds its simulation") };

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
