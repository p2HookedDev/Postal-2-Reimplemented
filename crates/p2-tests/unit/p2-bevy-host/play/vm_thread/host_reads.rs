use super::*;
use bevy::ecs::{system::SystemState, world::World};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};
use p2_unreal::Value;

#[test]
fn the_host_reads_of_an_actor_are_all_on_the_drawn_list() {
    let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let actor = vm.stub("Fixture.Thing0", "Actor");
    let mut names = FxHashMap::default();
    let frame = vm.store.reading_drawn(|| actor_frame(&vm, actor, None, &mut names));
    assert!(frame.attachment.is_none() && !frame.gone);
    let restyle = vm.store.reading_drawn(|| (mesh_actor(&vm, actor), skeletal_actor(&vm, actor), crate::actors::sprite_actor(&vm, actor)));
    assert!(restyle.0.is_none() && restyle.1.is_none() && restyle.2.is_none());
}

#[derive(Clone, Copy)]
enum Scan {
    Full,
    Reduced,
}

struct Fixture {
    sim: Box<Simulation>,
    class: p2_unreal::ClassId,
}

struct Window {
    changes: Vec<(ObjectId, ActorSnapshot)>,
    spawned: Vec<Spawned>,
    natives: Vec<(ObjectId, p2_unreal::native::NativeWords)>,
    read_at: Vec<Option<u64>>,
}

fn quiet_package() -> (PackageBuilder, i32) {
    let mut package = PackageBuilder::new("Quiet");
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let actor = package.class("Actor", None);
    package.property(actor, "Location", PropertyType::Struct(vector), 0);
    for name in ["CullDistance", "TimerCounter"] {
        package.property(actor, name, PropertyType::Float, 0);
    }
    package.property(actor, "bOwnerNoSee", PropertyType::Bool, 0);
    use classes::Actor;
    for field in [Actor::bHidden, Actor::bStatic, Actor::bShadowCast, Actor::bLightChanged, Actor::bSpecialLit, Actor::bCollideActors, Actor::bMovable, Actor::bBlockActors, Actor::bBlockNonZeroExtentTraces] {
        package.property(actor, field.declared().name, PropertyType::Bool, 0);
    }
    for field in [Actor::CollisionRadius, Actor::CollisionHeight, Actor::DrawScale] {
        package.property(actor, field.declared().name, PropertyType::Float, 0);
    }
    package.property(actor, "DrawScale3D", PropertyType::Struct(vector), 0);
    package.property(actor, "PrePivot", PropertyType::Struct(vector), 0);
    package.property(actor, "ForcedVisibilityZoneTag", PropertyType::Name, 0);
    package.property(actor, "AmbientGlow", PropertyType::Byte, 0);
    package.property(actor, "DrawType", PropertyType::Byte, 0);
    package.property(actor, "StaticMesh", PropertyType::Object, 0);
    package.property(actor, "StaticMeshInstance", PropertyType::Object, 0);
    package.array_property(actor, "Emitters", PropertyType::Object, 0);
    package.property(actor, "Disabled", PropertyType::Bool, 0);
    let particle = package.class("ParticleEmitter", None);
    package.property(particle, "Disabled", PropertyType::Bool, 0);
    package.array_property(actor, "Skins", PropertyType::Object, 0);
    package.class("Emitter", Some(actor));
    let color = package.struct_type("Color");
    for member in ["B", "G", "R", "A"] {
        package.property(color, member, PropertyType::Byte, 0);
    }
    let texture = package.class("Texture", None);
    let modifier = package.class("Modifier", None);
    package.property(modifier, "Material", PropertyType::Object, 0);
    let tint = package.class("ColorModifier", Some(modifier));
    package.property(tint, "AlphaBlend", PropertyType::Bool, 0);
    let constant = package.class("ConstantColor", None);
    for class in [tint, constant] {
        package.property(class, "Color", PropertyType::Struct(color), 0);
    }
    let [panel, fade] = [(texture, "Panel"), (tint, "Fade")].map(|(class, name)| package.object(class, name));
    package.default_value(fade, "Color", DefaultValue::Color([200, 100, 50, 128]));
    package.default_value(fade, "Material", DefaultValue::Object(panel));
    (package, actor)
}

fn fixture(dir: &str) -> Fixture {
    let (package, _) = quiet_package();
    let dir = package.write_to_temp(dir).expect("the package is written");
    let mut loader = Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
    loader.load("Quiet").expect("the package loads");
    let loader = Arc::new(loader);
    let mut vm = Vm::new(Arc::clone(&loader));
    let class = vm.find_class("Quiet", "Actor").expect("the class is found");
    let world = PlayWorld::new(vm, loader, Vec3::ZERO, None, PathBuf::new());
    let Slot::Here(sim) = world.sim else { panic!("a new world holds its simulation") };
    Fixture { sim, class }
}

fn made(fixtures: &mut [Fixture; 2]) -> ObjectId {
    let [full, reduced] = fixtures.each_mut().map(|fixture| fixture.sim.vm.new_object(fixture.class, None));
    assert_eq!(full, reduced);
    reduced
}

fn open(fixtures: &mut [Fixture; 2]) {
    for Fixture { sim, .. } in fixtures {
        let photo = photo::PhotoMode::read(&mut sim.vm);
        sim.begin_reads(photo);
    }
}

fn pass(sim: &mut Simulation, scan: Scan, list: &[ObjectId]) -> Window {
    let mut frame = VmFrame::default();
    sim.prepare_actor_batch(&mut frame);
    for &actor in list {
        if matches!(scan, Scan::Full) {
            sim.actors.quiet.actors.clear();
        }
        sim.pass_actor(actor, &mut frame);
    }
    let read_at = list.iter().map(|actor| sim.actors.sent.get(actor).map(|sent| sent.read_at)).collect();
    Window { changes: frame.actor_changes, spawned: frame.kept.spawned, natives: frame.native_changes, read_at }
}

fn read_one(sim: &mut Simulation, actor: ObjectId) -> Window {
    let photo = photo::PhotoMode::read(&mut sim.vm);
    sim.begin_reads(photo);
    pass(sim, Scan::Reduced, &[actor])
}

#[test]
fn mesh_flags_blocked_move_keeps_the_committed_pose_in_the_next_host_report() {
    use classes::Actor;
    let Fixture { mut sim, class } = fixture("blocked-panel");
    let [panel, obstacle] = [64.0, 85.0].map(|x| {
        let id = sim.vm.new_object(class, None);
        for field in [Actor::bCollideActors, Actor::bBlockActors, Actor::bBlockNonZeroExtentTraces] {
            assert!(sim.vm.store.set(id, field, Value::Bool(true)));
        }
        for field in [Actor::CollisionRadius, Actor::CollisionHeight] {
            assert!(sim.vm.store.set(id, field, Value::Float(10.0)));
        }
        assert!(sim.vm.store.set(id, Actor::Location, Value::Vector([x, 0.0, 0.0].into())));
        id
    });
    let mesh = sim.vm.stub("Props.Blocked", Actor::StaticMesh.declared().name);
    assert!(sim.vm.store.set(panel, Actor::DrawType, Value::Byte(p2_assets::EDrawType::StaticMesh as u8)));
    assert!(sim.vm.store.set(panel, Actor::StaticMesh, Value::Object(Some(mesh))));
    assert!(sim.vm.store.set(panel, Actor::bMovable, Value::Bool(true)));
    assert!(sim.vm.store.set(panel, Actor::DrawScale, Value::Float(1.0)));
    assert!(sim.vm.store.set(panel, Actor::DrawScale3D, Value::Vector([1.0; 3].into())));
    let before = read_one(&mut sim, panel).changes[0].1.location;
    let movement = "Move";
    let step = Value::Vector([128.0, 0.0, 0.0].into());
    assert_eq!(sim.vm.call_native(movement, Some(panel), &mut [step.clone()]).unwrap(), Some(Value::Bool(false)));
    assert!(sim.vm.store.set(panel, Actor::AmbientGlow, Value::Byte(4)));
    let report = read_one(&mut sim, panel);
    assert_eq!(report.changes.len(), 1);
    let frame = &report.changes[0].1;
    assert_eq!(frame.location, before);
    assert_eq!(frame.location, sim.vm.store.location(panel));
    let model = mesh_actor(&sim.vm, panel).unwrap();
    let follow = FollowActor { actor: panel, scale: model.scale, pre_pivot: model.pre_pivot, skeletal: None };
    assert_eq!(follow.transform(frame.location, frame.rotation).translation, Vec3::new(64.0, 0.0, 0.0));
    assert!(sim.vm.store.set(obstacle, Actor::bBlockActors, Value::Bool(false)));
    assert_eq!(sim.vm.call_native(movement, Some(panel), &mut [step]).unwrap(), Some(Value::Bool(true)));
    assert_eq!(read_one(&mut sim, panel).changes[0].1.location.x, 192.0);
}

#[test]
fn mesh_flags_reveal_the_latest_hidden_static_mesh_and_keep_it_when_collision_changes() {
    use classes::Actor;
    let Fixture { mut sim, class } = fixture("hidden-panel");
    let actor = sim.vm.new_object(class, None);
    let first = sim.vm.stub("Props.First", Actor::StaticMesh.declared().name);
    let replacement = "Props.Second";
    let second = sim.vm.stub(replacement, Actor::StaticMesh.declared().name);
    assert!(sim.vm.store.set(actor, Actor::DrawType, Value::Byte(p2_assets::EDrawType::StaticMesh as u8)));
    assert!(sim.vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(first))));
    for field in [Actor::bStatic, Actor::bHidden, Actor::bCollideActors] {
        assert!(sim.vm.store.set(actor, field, Value::Bool(true)));
    }
    assert!(matches!(read_one(&mut sim, actor).changes[0].1.seen, Seen::Nowhere));
    assert!(mesh_actor(&sim.vm, actor).is_none());
    assert!(sim.vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(second))));
    assert!(read_one(&mut sim, actor).spawned.iter().all(|report| report.mesh.is_none()));
    for _ in 0..2 {
        assert!(sim.vm.store.set(actor, Actor::bHidden, Value::Bool(false)));
        let visible = read_one(&mut sim, actor);
        assert!(matches!(visible.changes[0].1.seen, Seen::Everywhere));
        assert_eq!(visible.spawned.len(), 1);
        assert_eq!(visible.spawned[0].mesh.as_ref().unwrap().static_mesh, replacement);
        for enabled in [false, true] {
            sim.vm.call_native("SetCollision", Some(actor), &mut [Value::Bool(enabled)]).unwrap();
            assert!(read_one(&mut sim, actor).spawned.is_empty());
            assert_eq!(mesh_actor(&sim.vm, actor).unwrap().static_mesh, replacement);
        }
        assert!(sim.vm.store.set(actor, Actor::bHidden, Value::Bool(true)));
        let hidden = read_one(&mut sim, actor);
        assert!(matches!(hidden.changes[0].1.seen, Seen::Nowhere));
        assert!(hidden.spawned.iter().all(|report| report.mesh.is_none()));
    }
}

const FIRST_MESH: &str = "Quiet.First";
const SWAPS: [Option<&str>; 3] = [Some("Quiet.Second"), None, Some(FIRST_MESH)];

#[derive(Clone, Copy, PartialEq)]
enum Follower {
    Absent,
    Present,
}

#[derive(Clone, Copy, PartialEq)]
enum FirstUpdate {
    Idle,
    Swaps,
}

fn placed_meshes(dir: &str) -> (PlayWorld, [ObjectId; 2]) {
    use classes::{Actor, LevelInfo};
    const FIXED: &str = "Fixed";
    const PLACED: [&str; 2] = ["Swapped", "Untouched"];
    let (mut package, actor) = quiet_package();
    let info = package.class("LevelInfo", Some(actor));
    package.property(info, LevelInfo::TimeSeconds.declared().name, PropertyType::Float, 0);
    package.object(info, "MapLevel");
    package.class("GameInfo", Some(actor));
    let mesh = package.class("StaticMesh", None);
    let [first, _] = [("First", 1.0), ("Second", 3.0)].map(|(name, x)| package.static_mesh(mesh, name, [[0.0; 3], [0.0, 1.0, 0.0], [x, 0.0, 0.0]]));
    let fixed = package.class(FIXED, Some(actor));
    package.default_value(fixed, Actor::StaticMesh.declared().name, DefaultValue::Object(first));
    package.default_value(fixed, Actor::DrawScale.declared().name, DefaultValue::Float(1.0));
    package.default_value(fixed, Actor::DrawScale3D.declared().name, DefaultValue::Vector([1.0; 3]));
    package.default_value(fixed, Actor::bStatic.declared().name, DefaultValue::Bool(true));
    package.default_value(fixed, Actor::DrawType.declared().name, DefaultValue::Byte(p2_assets::EDrawType::StaticMesh as u8));
    for name in PLACED {
        package.object(fixed, name);
    }
    let dir = package.write_to_temp(dir).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    let map = loader.load("Quiet").unwrap();
    let loader = Arc::new(loader);
    let mut vm = Vm::new(Arc::clone(&loader));
    let game = vm.find_class("Quiet", "GameInfo").unwrap();
    let errors = vm.begin_play(map, game, "").unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    let actors = PLACED.map(|name| {
        let actor = vm.stub(&format!("Quiet.{name}"), FIXED);
        let model = mesh_actor(&vm, actor).unwrap();
        assert_eq!((model.static_mesh.as_str(), model.movable), (FIRST_MESH, false));
        actor
    });
    let (pkg, export) = vm.loader().loaded_export_by_path("Quiet.Fade").unwrap();
    let fade = vm.load_object(pkg, export).unwrap();
    assert!(vm.store.set(actors[0], Actor::Skins, Value::Array(vec![held(fade)])));
    (PlayWorld::new(vm, loader, Vec3::ZERO, None, PathBuf::new()), actors)
}

fn update(play: &mut PlayWorld, followed: Option<ObjectId>) -> VmFrame {
    let mut world = World::new();
    world.init_resource::<MoversSeen>();
    world.init_resource::<ShadowOnly>();
    if let Some(actor) = followed {
        world.spawn((FollowActor { actor, scale: [1.0; 3].into(), pre_pivot: Vector::ZERO, skeletal: None }, ViewVisibility::default()));
    }
    let mut state = SystemState::<DrawnActors>::new(&mut world);
    let batch = TickBatch { step: 1.0 / 60.0, count: 1 };
    let job = next_job(play, state.get_mut(&mut world).unwrap(), &PlayerInput::default(), &mut InputBacklog::default(), &FrameTimes::default(), batch, HudCanvas::default());
    assert!(job.followed.iter().copied().eq(followed));
    assert!(job.watched.is_empty());
    play.sim_mut().unwrap().run(job)
}

fn swap_reports(dir: &str, follower: Follower, first: FirstUpdate) -> Vec<Vec<Option<String>>> {
    use classes::Actor;
    let (mut play, [swapped, untouched]) = placed_meshes(dir);
    let followed = (follower == Follower::Present).then_some(swapped);
    if first == FirstUpdate::Idle {
        assert!(update(&mut play, followed).kept.spawned.is_empty());
    }
    let mut reports = Vec::new();
    for path in SWAPS {
        let vm = &mut play.sim_mut().unwrap().vm;
        let mesh = path.map(|path| vm.stub(path, Actor::StaticMesh.declared().name));
        vm.call_native("SetStaticMesh", Some(swapped), &mut [Value::Object(mesh)]).unwrap();
        assert_eq!(vm.store.read_or(swapped, Actor::StaticMesh, None), mesh);
        for _ in 0..2 {
            let frame = update(&mut play, followed);
            assert!(frame.actor_changes.iter().all(|&(actor, _)| actor != untouched), "an untouched mesh was read");
            assert!(frame.actor_changes.iter().filter(|&&(actor, _)| actor == swapped).count() <= 1, "a snapshot was sent twice");
            assert!(frame.kept.spawned.iter().all(|report| report.actor == swapped && report.restyled));
            reports.push(frame.kept.spawned.into_iter().map(|report| report.mesh.map(|mesh| mesh.static_mesh)).collect());
        }
    }
    reports
}

fn each_swap_once() -> Vec<Vec<Option<String>>> {
    SWAPS.into_iter().flat_map(|path| [vec![path.map(str::to_owned)], Vec::new()]).collect()
}

#[test]
fn a_fixed_mesh_without_a_follower_reports_each_swap_once() {
    assert_eq!(swap_reports("fixed-swap-later", Follower::Absent, FirstUpdate::Idle), each_swap_once());
}

#[test]
fn a_fixed_mesh_without_a_follower_reports_a_swap_from_the_first_update() {
    assert_eq!(swap_reports("fixed-swap-first", Follower::Absent, FirstUpdate::Swaps), each_swap_once());
}

#[test]
fn a_followed_fixed_mesh_reports_each_swap_once() {
    assert_eq!(swap_reports("followed-swap-later", Follower::Present, FirstUpdate::Idle), each_swap_once());
}

#[test]
fn a_followed_fixed_mesh_reports_a_swap_from_the_first_update() {
    assert_eq!(swap_reports("followed-swap-first", Follower::Present, FirstUpdate::Swaps), each_swap_once());
}

#[test]
fn a_fixed_mesh_follows_visibility_edits_after_the_last_section_disappears() {
    let (mut play, [actor, _]) = placed_meshes("fixed-visibility");
    for hidden in [true, false, false, true] {
        let vm = &mut play.sim_mut().unwrap().vm;
        let changed = vm.store.read_or(actor, classes::Actor::bHidden, false) != hidden;
        vm.store.set(actor, classes::Actor::bHidden, Value::Bool(hidden));
        let frame = update(&mut play, None);
        let sent = &frame.kept.spawned;
        assert_eq!(sent.len(), usize::from(changed));
        if let Some(report) = sent.first() {
            assert_eq!(report.actor, actor);
            assert!(report.restyled);
            assert_eq!(report.mesh.as_ref().map(|mesh| mesh.static_mesh.as_str()), (!hidden).then_some(FIRST_MESH));
        }
    }
}

#[test]
fn a_tag_that_matches_no_room_survives_hide_and_show_on_a_placed_mesh() {
    use classes::Actor;
    let (mut play, [actor, _]) = placed_meshes("fixed-camera-zone");
    let tag = play.sim_mut().unwrap().vm.intern("NoSuchRoom");
    for (tag, hidden, expected) in [(tag, false, Some(Some(vec![]))), (tag, true, None), (tag, false, Some(Some(vec![]))), (p2_unreal::NameId::NONE, false, Some(None))] {
        let vm = &mut play.sim_mut().unwrap().vm;
        assert!(vm.store.set(actor, Actor::ForcedVisibilityZoneTag, Value::Name(tag)));
        assert!(vm.store.set(actor, Actor::bHidden, Value::Bool(hidden)));
        let frame = update(&mut play, None);
        let [report] = &*frame.kept.spawned else { panic!("expected a changed panel") };
        assert_eq!(report.actor, actor);
        assert!(report.restyled);
        assert_eq!(report.mesh.as_ref().map(|mesh| mesh.only_from.clone()), expected);
        assert!(update(&mut play, None).kept.spawned.is_empty());
    }
}

#[test]
fn only_the_first_real_scale_change_promotes_a_placed_mesh() {
    let (mut play, [actor, _]) = placed_meshes("fixed-scale");
    for (scale, promote) in [(1.0, false), (-2.0, true), (3.0, false)] {
        let vm = &mut play.sim_mut().unwrap().vm;
        vm.call_native("SetDrawScale", Some(actor), &mut [Value::Float(scale)]).unwrap();
        let frame = update(&mut play, None);
        assert_eq!(frame.kept.spawned.len(), usize::from(promote));
        if let Some(report) = frame.kept.spawned.first() {
            assert_eq!(report.actor, actor);
            assert!(report.restyled);
            assert_eq!(report.mesh.as_ref().unwrap().scale, [scale; 3].into());
        }
    }
}

#[test]
fn a_fixed_mesh_shadow_change_alone_reaches_the_renderer() {
    let (mut play, [actor, _]) = placed_meshes("fixed-shadows");
    for cast in [true, false, true] {
        assert!(play.sim_mut().unwrap().vm.store.set(actor, classes::Actor::bShadowCast, Value::Bool(cast)));
        let frame = update(&mut play, None);
        let [report] = &*frame.kept.spawned else { panic!("expected one changed mesh for bShadowCast={cast}") };
        let mesh = report.mesh.as_ref().unwrap();
        assert_eq!(report.actor, actor);
        assert!(report.restyled && !mesh.movable);
        assert_eq!(mesh.shadow_cast, cast);
        assert!(update(&mut play, None).kept.spawned.is_empty());
    }
}

#[test]
fn a_fixed_mesh_reports_changes_to_its_saved_lighting_and_light_group() {
    use classes::Actor;
    let (mut play, [actor, _]) = placed_meshes("fixed-lighting");
    let instance = play.sim_mut().unwrap().vm.stub("Quiet.Saved", "StaticMeshInstance");
    for (field, value, saved, special_lit, baked) in [
        (Actor::StaticMeshInstance.declared().name, held(instance), Some("Quiet.Saved"), false, true),
        (Actor::bSpecialLit.declared().name, Value::Bool(true), Some("Quiet.Saved"), true, true),
        (Actor::bLightChanged.declared().name, Value::Bool(true), None, true, false),
        (Actor::bLightChanged.declared().name, Value::Bool(false), Some("Quiet.Saved"), true, true),
        (Actor::StaticMeshInstance.declared().name, Value::Object(None), None, true, true),
    ] {
        assert!(play.sim_mut().unwrap().vm.store.set(actor, field, value));
        let frame = update(&mut play, None);
        let [report] = &*frame.kept.spawned else { panic!("expected one changed mesh for {field}") };
        let mesh = report.mesh.as_ref().unwrap();
        assert!(report.restyled);
        assert_eq!((mesh.instance.as_deref(), mesh.pick.special_lit, mesh.pick.baked), (saved, special_lit, baked));
        assert!(update(&mut play, None).kept.spawned.is_empty());
    }
}

#[test]
fn a_fixed_mesh_sees_the_first_edit_to_its_placed_skin_and_drops_the_old_link() {
    use p2_render::world::level::SkinMaterial;
    let (mut play, [actor, _]) = placed_meshes("fixed-skin");
    let fade = play.sim_mut().unwrap().vm.stub("Quiet.Fade", "ColorModifier");
    for level in [37, 183] {
        assert!(play.sim_mut().unwrap().vm.store.set(fade, classes::ColorModifier::Color, grey(level)));
        let frame = update(&mut play, None);
        let [report] = &*frame.kept.spawned else { panic!("expected one changed skin for {level}") };
        assert_eq!(report.actor, actor);
        let [Some(SkinMaterial::Tinted(skin))] = &*report.mesh.as_ref().unwrap().skins else { panic!("expected a tinted panel") };
        assert_eq!(skin.color, [level; 4]);
        assert!(update(&mut play, None).kept.spawned.is_empty());
    }
    assert!(play.sim_mut().unwrap().vm.store.set(actor, classes::Actor::Skins, Value::Array(Vec::new())));
    let frame = update(&mut play, None);
    assert_eq!(frame.kept.spawned.len(), 1);
    assert!(!play.sim_mut().unwrap().actors.quiet.dependents.contains_key(&fade));
    assert!(play.sim_mut().unwrap().vm.store.set(fade, classes::ColorModifier::Color, grey(255)));
    assert!(update(&mut play, None).kept.spawned.is_empty());
}

#[test]
fn a_fixed_mesh_pivot_change_before_the_first_frame_uses_the_new_pivot() {
    let (mut play, [actor, _]) = placed_meshes("fixed-pivot");
    let pivot = Vector::new(1.0, 2.0, -3.0);
    let vm = &mut play.sim_mut().unwrap().vm;
    assert!(vm.store.set(actor, classes::Actor::PrePivot, Value::Vector(pivot)));
    let frame = update(&mut play, None);
    let [report] = &*frame.kept.spawned else { panic!("expected one changed placement") };
    assert_eq!(report.actor, actor);
    assert!(report.restyled);
    assert_eq!(report.mesh.as_ref().unwrap().pre_pivot, pivot);
    assert!(update(&mut play, None).kept.spawned.is_empty());
}

fn same_pass(fixtures: &mut [Fixture; 2], list: &[ObjectId]) -> Vec<ObjectId> {
    let [full, reduced] = fixtures;
    let (expected, got) = (pass(&mut full.sim, Scan::Full, list), pass(&mut reduced.sim, Scan::Reduced, list));
    let ids = |window: &Window| window.changes.iter().map(|&(actor, _)| actor).collect::<Vec<_>>();
    assert_eq!(ids(&got), ids(&expected));
    assert!(got.changes == expected.changes, "a sent snapshot differs from the full scan's");
    assert_eq!(got.natives, expected.natives);
    assert_eq!(got.read_at, expected.read_at);
    ids(&got)
}

fn quiet(fixtures: &[Fixture; 2], actor: ObjectId) -> bool {
    fixtures[1].sim.actors.quiet.actors.contains(&actor)
}

fn made_of(fixtures: &mut [Fixture; 2], class: &str) -> ObjectId {
    let [full, reduced] = fixtures.each_mut().map(|Fixture { sim, .. }| {
        let class = sim.vm.find_class("Quiet", class).unwrap();
        sim.vm.new_object(class, None)
    });
    assert_eq!(full, reduced);
    reduced
}

fn write(fixtures: &mut [Fixture; 2], object: ObjectId, field: impl p2_unreal::PropertyName, value: &Value) {
    for Fixture { sim, .. } in fixtures {
        assert!(sim.vm.store.set(object, field, value.clone()));
    }
}

fn grey(level: u8) -> Value {
    Value::Struct([level; 4].map(Value::Byte).to_vec())
}

fn held(object: ObjectId) -> Value {
    Value::Object(Some(object))
}

#[test]
fn a_quiet_actor_wakes_for_each_color_material_its_skin_draws() {
    use p2_unreal::classes::{Actor, ColorModifier, ConstantColor, Modifier};
    assert!(p2_unreal::ROWS.iter().any(|(field, read)| field.id() == ConstantColor::Color.id() && *read == p2_unreal::NativeRead::Drawn));
    let mut fixtures = [fixture("quiet-colors-full"), fixture("quiet-colors-reduced")];
    let actor = made(&mut fixtures);
    let [outer, inner, flat] = ["ColorModifier", "ColorModifier", "ConstantColor"].map(|class| made_of(&mut fixtures, class));
    for (object, field) in [(outer, ColorModifier::Color.erase()), (inner, ColorModifier::Color.erase()), (flat, ConstantColor::Color.erase())] {
        write(&mut fixtures, object, field, &grey(255));
    }
    write(&mut fixtures, outer, Modifier::Material, &held(inner));
    write(&mut fixtures, inner, Modifier::Material, &held(flat));
    write(&mut fixtures, actor, Actor::Skins, &Value::Array(vec![held(outer)]));
    open(&mut fixtures);
    same_pass(&mut fixtures, &[actor]);
    assert!(quiet(&fixtures, actor));

    write(&mut fixtures, outer, ColorModifier::Color, &grey(200));
    open(&mut fixtures);
    assert!(!quiet(&fixtures, actor));
    assert!(same_pass(&mut fixtures, &[actor]).is_empty());

    for (object, field, value) in [
        (inner, ColorModifier::Color.erase(), grey(100)),
        (inner, ColorModifier::AlphaBlend.erase(), Value::Bool(true)),
        (flat, ConstantColor::Color.erase(), grey(150)),
        (outer, Modifier::Material.erase(), held(flat)),
    ] {
        write(&mut fixtures, object, field, &value);
        open(&mut fixtures);
        assert!(!quiet(&fixtures, actor), "{field:?}");
        assert_eq!(same_pass(&mut fixtures, &[actor]), [actor], "{field:?}");
        assert!(quiet(&fixtures, actor), "{field:?}");
    }

    write(&mut fixtures, inner, ColorModifier::Color, &grey(50));
    open(&mut fixtures);
    assert!(quiet(&fixtures, actor));
    assert!(same_pass(&mut fixtures, &[actor]).is_empty());
}

#[test]
fn an_actor_depends_once_on_each_skin_material_and_only_while_it_draws_it() {
    use p2_unreal::classes::{Actor, Modifier};
    let mut fixtures = [fixture("quiet-links-full"), fixture("quiet-links-reduced")];
    let actor = made(&mut fixtures);
    let [outer, inner] = [(); 2].map(|()| made_of(&mut fixtures, "ColorModifier"));
    let skins = |objects: &[ObjectId]| Value::Array(objects.iter().copied().map(held).collect());
    for (from, to) in [(outer, inner), (inner, outer)] {
        write(&mut fixtures, from, Modifier::Material, &held(to));
    }
    for (objects, linked) in [(vec![outer, outer], vec![outer, inner]), (vec![inner], vec![inner, outer]), (Vec::new(), Vec::new())] {
        write(&mut fixtures, actor, Actor::Skins, &skins(&objects));
        open(&mut fixtures);
        same_pass(&mut fixtures, &[actor]);
        let reads = &fixtures[1].sim.actors;
        assert_eq!(reads.sent[&actor].others, linked);
        assert_eq!(reads.quiet.dependents.len(), linked.len());
        assert!(linked.iter().all(|other| reads.quiet.dependents[other] == [actor]));
    }
}

#[test]
fn a_read_leaves_a_packaged_color_material_unloaded_and_wakes_when_a_script_loads_it() {
    use p2_unreal::classes::{Actor, ColorModifier, Modifier};
    const FADE: &str = "Quiet.Fade";
    let mut fixtures = [fixture("quiet-load-full"), fixture("quiet-load-reduced")];
    let actor = made(&mut fixtures);
    let outer = made_of(&mut fixtures, "ColorModifier");
    let [fade, _] = fixtures.each_mut().map(|Fixture { sim, .. }| sim.vm.stub(FADE, "ColorModifier"));
    write(&mut fixtures, outer, ColorModifier::Color, &grey(200));
    write(&mut fixtures, outer, Modifier::Material, &held(fade));
    write(&mut fixtures, actor, Actor::Skins, &Value::Array(vec![held(outer)]));
    open(&mut fixtures);
    same_pass(&mut fixtures, &[actor]);
    assert!(quiet(&fixtures, actor));
    for Fixture { sim, .. } in &mut fixtures {
        assert!(sim.vm.store.object(fade).class.is_none());
        let (package, export) = sim.vm.loader().loaded_export_by_path(FADE).unwrap();
        assert_eq!(sim.vm.load_object(package, export).unwrap(), fade);
    }
    open(&mut fixtures);
    assert!(!quiet(&fixtures, actor));
    assert_eq!(same_pass(&mut fixtures, &[actor]), [actor]);
}

#[test]
#[ignore = "CPU throughput probe"]
fn steady_emitter_read_throughput() {
    let Fixture { mut sim, class } = fixture("steady-emitter-reads");
    let actors: Vec<_> = (0..1000).map(|_| {
        let actor = sim.vm.new_object(class, None);
        let child = sim.vm.new_object(class, None);
        assert!(sim.vm.store.set(actor, classes::Emitter::Emitters, Value::Array(vec![Value::Object(Some(child))])));
        actor
    }).collect();
    let mut frame = VmFrame::default();
    let mut samples = [0; 301];
    for sample in &mut samples {
        let photo = photo::PhotoMode::read(&mut sim.vm);
        sim.begin_reads(photo);
        sim.prepare_actor_batch(&mut frame);
        let start = Instant::now();
        for &actor in &actors {
            sim.pass_actor(actor, &mut frame);
        }
        *sample = start.elapsed().as_nanos();
    }
    assert_eq!(frame.actor_changes.len(), actors.len());
    assert_eq!(frame.actor_changes[0].1.emitters_disabled, [crate::actors::EmitterDisabled { disabled: false, revision: 0 }]);
    samples.sort_unstable();
    eprintln!("1000 steady emitter reads median={} ns p95={} ns", samples[150], samples[285]);
}

#[test]
fn a_disable_a_script_undoes_before_the_read_is_sent_once() {
    use crate::actors::EmitterDisabled;
    use p2_unreal::emitter::{EmitterReport, ParticleReport};
    let Fixture { mut sim, .. } = fixture("undone-emitter-disable");
    let class = sim.vm.find_class("Quiet", "ParticleEmitter").unwrap();
    let emitter = sim.vm.find_class("Quiet", "Emitter").unwrap();
    let (actor, child) = (sim.vm.new_object(emitter, None), sim.vm.new_object(class, None));
    assert!(sim.vm.store.set(actor, classes::Emitter::Emitters, Value::Array(vec![Value::Object(Some(child))])));
    let sent = |sim: &mut Simulation| {
        let changes = read_one(sim, actor).changes;
        assert!(sim.actors.quiet.actors.contains(&actor));
        changes.into_iter().flat_map(|(_, now)| now.emitters_disabled).collect::<Vec<_>>()
    };
    assert_eq!(sent(&mut sim), [EmitterDisabled { disabled: false, revision: 0 }]);
    for revision in [0, 2] {
        let global_offset = Vector::ZERO;
        let ended = ParticleReport { emitter: child, inactive: false, inactive_time: 0.0, initial_delay: 0.0, time_till_reset: 0.0, warmed_up: false, all_particles_dead: true, auto_disabled: Some(revision), global_offset, active_particles: 0, particle_index: 0 };
        let tick = |sim: &mut Simulation| {
            let report = EmitterReport { actor, finished: false, cylinder: None, bounding_box: None, global_offset, time_till_reset: 0.0, emitters: vec![ended] };
            sim.vm.replace_emitter_reports(vec![report]);
            sim.vm.tick_actor(actor, 0.1).unwrap();
            sim.vm.store.read_or(child, classes::ParticleEmitter::Disabled, false)
        };
        assert!(tick(&mut sim));
        assert!(sim.vm.store.set(child, classes::ParticleEmitter::Disabled, Value::Bool(false)));
        assert_eq!(sent(&mut sim), [EmitterDisabled { disabled: false, revision: revision + 2 }]);
        assert!(!tick(&mut sim));
        assert!(sent(&mut sim).is_empty(), "a repeated report changes nothing");
    }
}

#[test]
fn stable_emitters_wake_for_child_changes_and_slow_motion() {
    let mut fixtures = [fixture("quiet-emitter-full"), fixture("quiet-emitter-reduced")];
    let actor = made(&mut fixtures);
    let child = made(&mut fixtures);
    for f in &mut fixtures {
        assert!(f.sim.vm.store.set(actor, classes::Emitter::Emitters, Value::Array(vec![Value::Object(Some(child))])));
    }
    open(&mut fixtures);
    same_pass(&mut fixtures, &[actor]);
    assert!(quiet(&fixtures, actor));
    for f in &mut fixtures {
        assert!(f.sim.vm.store.set(child, classes::ParticleEmitter::Disabled, Value::Bool(true)));
    }
    open(&mut fixtures);
    assert_eq!(same_pass(&mut fixtures, &[actor]), [actor]);
    assert!(quiet(&fixtures, actor));
    for f in &mut fixtures {
        f.sim.set_read_dilation(0.25f32.to_bits());
    }
    assert!(!quiet(&fixtures, actor));
    same_pass(&mut fixtures, &[actor]);
    assert!(!quiet(&fixtures, actor));
    open(&mut fixtures);
    same_pass(&mut fixtures, &[actor]);
    assert!(quiet(&fixtures, actor));
}

#[test]
fn changing_dilation_keeps_non_emitters_quiet() {
    let Fixture { mut sim, class } = fixture("quiet-dilation");
    let actor = sim.vm.new_object(class, None);
    let photo = photo::PhotoMode::read(&mut sim.vm);
    sim.begin_reads(photo);
    pass(&mut sim, Scan::Reduced, &[actor]);
    for scale in [0.25f32, 0.75, 1.0] {
        sim.set_read_dilation(scale.to_bits());
        let before = sim.diagnostics.reads;
        let window = pass(&mut sim, Scan::Reduced, &[actor]);
        assert!(window.changes.is_empty());
        assert!(sim.actors.quiet.actors.contains(&actor));
        assert_eq!(sim.diagnostics.reads, [before[0] + 1, before[1], before[2]]);
    }
}

#[test]
fn a_pass_that_skips_quiet_actors_sends_what_the_full_scan_sends() {
    let mut fixtures = [fixture("quiet-pass-full"), fixture("quiet-pass-reduced")];
    let [still, moved, written, skinned, skin, culled, owned] = std::array::from_fn(|_| made(&mut fixtures));
    for Fixture { sim, .. } in &mut fixtures {
        let store = &mut sim.vm.store;
        assert!(store.set(skinned, classes::Actor::Skins, Value::Array(vec![Value::Object(Some(skin))])));
        assert!(store.set(culled, classes::Actor::CullDistance, Value::Float(500.0)));
        assert!(store.set(owned, classes::Actor::bOwnerNoSee, Value::Bool(true)));
    }
    open(&mut fixtures);
    same_pass(&mut fixtures, &[still, moved, written, skinned, skin, culled, owned, moved, still]);

    for Fixture { sim, .. } in &mut fixtures {
        let store = &mut sim.vm.store;
        assert!(store.set(moved, classes::Actor::Location, Value::Vector([1.0, 0.0, 0.0].into())));
        assert!(store.set(written, classes::Actor::TimerCounter, Value::Float(2.0)));
        assert!(store.set(skin, classes::Actor::Location, Value::Vector([0.0, 1.0, 0.0].into())));
    }
    let fresh = made(&mut fixtures);
    let list = [still, moved, written, skinned, skin, culled, owned, fresh, moved, still];
    open(&mut fixtures);
    assert!(quiet(&fixtures, still));
    assert!([moved, written, skinned, skin, culled, owned, fresh].into_iter().all(|actor| !quiet(&fixtures, actor)));
    let sent = same_pass(&mut fixtures, &list);
    assert!([moved, skin, fresh].iter().all(|actor| sent.contains(actor)));

    open(&mut fixtures);
    for Fixture { sim, .. } in &mut fixtures {
        sim.actors.view_key.behind = true;
    }
    same_pass(&mut fixtures, &list);

    open(&mut fixtures);
    for Fixture { sim, .. } in &mut fixtures {
        assert!(sim.vm.store.set(moved, classes::Actor::Location, Value::Vector([2.0, 0.0, 0.0].into())));
    }
    assert!(same_pass(&mut fixtures, &list).contains(&moved));

    open(&mut fixtures);
    assert!(quiet(&fixtures, still) && quiet(&fixtures, written) && !quiet(&fixtures, moved));
    same_pass(&mut fixtures, &list);

    for Fixture { sim, .. } in &mut fixtures {
        let store = &mut sim.vm.store;
        assert!(store.set(skin, classes::Actor::TimerCounter, Value::Float(1.0)));
        assert!(store.set(written, classes::Actor::Location, Value::Vector([0.0; 3].into())));
    }
    open(&mut fixtures);
    assert!(quiet(&fixtures, skinned) && !quiet(&fixtures, skin) && !quiet(&fixtures, written));
    same_pass(&mut fixtures, &list);
}
