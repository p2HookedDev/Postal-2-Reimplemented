use super::*;
use p2_assets::EDrawType;
use p2_test_package::PropertyType as Ty;

const DISABLE: &str = "DisablePanel";
const ENABLE: &str = "EnablePanel";
const PASS: &str = "PassActors";
const KEEP: &str = "KeepFlags";
const DRAW: &str = "DrawAs";
const SWAP: &str = "ReplacePanel";
const RESIZE: &str = "ResizePanel";
const STRETCH: &str = "StretchPanel";
const LINK: &str = "LinkPanel";
const SET_LOD: &str = "SetLodStaticMesh";
const EXT: Vector = Vector::new(1.0, 1.0, 1.0);
const SECTIONS: [f32; 2] = [64.0, 256.0];

struct Panel {
    vm: Vm<Arc<Loader>>,
    class: ClassId,
    caller: ObjectId,
    wall: ObjectId,
    mesh: ObjectId,
    paint: [ObjectId; 2],
    up: Vector,
}

impl Panel {
    fn new(tag: &str) -> Self {
        let (mut p, actor, class, vec) = mesh_trace_package();
        let rotation = structure(&mut p, "Rotator", &["Pitch", "Yaw", "Roll"], Ty::Int);
        p.property(actor, Actor::Rotation.declared().name, rotation, 0);
        for field in [Actor::bHidden, Actor::bBlockPlayers, Actor::bBlockActors, Actor::bCollideWorld, Actor::bMovable] {
            p.property(actor, field.declared().name, Ty::Bool, 0);
        }
        p.property(actor, "DrawType", Ty::Byte, 0);
        let lod = p.struct_type("LodSM");
        p.property(lod, "Distance", Ty::Float, 0);
        p.property(lod, crate::bones::STATIC_MESH, Ty::Object, 0);
        p.array_property(actor, "StaticMeshLOD", Ty::Struct(lod), 0);
        let material = p.class("Material", None);
        let texture = p.class(TEXTURE, Some(material));
        for flag in [crate::classes::Texture::bMasked, crate::classes::Texture::bAlphaTexture] {
            p.property(texture, flag.declared().name, Ty::Bool, 0);
        }
        let exports = ["Copper", "Tin"].map(|name| p.object(texture, name));
        let set = p.native_function(actor, "SetCollision", 262);
        for field in ["Collide", "Actors", "Players"] {
            p.property(set, field, Ty::Bool, OPTIONAL);
        }
        for (name, args) in [
            (DISABLE, &[Token::False][..]),
            (ENABLE, &[Token::True]),
            (PASS, &[Token::Nothing, Token::False, Token::Nothing]),
            (KEEP, &[]),
        ] {
            let f = p.function(class, name, 0);
            let code = args.iter().copied().fold(Script::new().native(262), Script::token);
            p.script(f, code.token(Token::EndFunctionParms).return_void());
        }
        mesh_setter(&mut p, actor, class, "SetDrawType", DRAW, Ty::Byte);
        mesh_setter(&mut p, actor, class, "SetStaticMesh", SWAP, Ty::Object);
        mesh_setter(&mut p, actor, class, "SetDrawScale", RESIZE, Ty::Float);
        mesh_setter(&mut p, actor, class, "SetDrawScale3D", STRETCH, vec);
        p.property(actor, Actor::Mesh.declared().name, Ty::Object, 0);
        mesh_setter(&mut p, actor, class, "LinkMesh", LINK, Ty::Object);
        let (mut vm, class, caller) = fixture(p, tag);
        let package = vm.store.class(class).package;
        let paint = exports.map(|index| vm.load_object(package, index as usize - 1).unwrap());
        let wall = mesh_wall(&mut vm, class);
        let mesh = vm.stub("Panel", crate::bones::STATIC_MESH);
        assert!(vm.store.set(wall, Actor::StaticMesh, Object(Some(mesh))));
        assert!(vm.store.set(wall, Actor::DrawType, Byte(EDrawType::StaticMesh as u8)));
        for flag in [Actor::bBlockActors, Actor::bBlockPlayers] {
            assert!(vm.store.set(wall, flag, Bool(true)));
        }
        vm.world.primitives.seed_mesh(mesh, SECTIONS[0], SECTIONS[1], 1);
        vm.world.set_test_materials(mesh, package, exports);
        Self { vm, class, caller, wall, mesh, paint, up: Vector::new(0.0, 0.0, 64.0) }
    }

    fn set(&mut self, name: &str, args: impl IntoIterator<Item = Value>) {
        let f = self.vm.find_function(self.class, name).unwrap().unwrap();
        assert!(self.vm.store.set(self.wall, Actor::bNetDirty, Bool(false)));
        assert_eq!(self.vm.call(&f, Some(self.wall), self.class, args).unwrap(), None);
        assert_eq!(self.vm.store.get(self.wall, Actor::bNetDirty), Some(Bool(true)));
    }

    fn line(&mut self, x: f32, surface: Option<ObjectId>) {
        let vm = &mut self.vm;
        let at = Vector::new(x, 0.0, 0.0);
        assert!(vm.store.set(self.caller, Actor::Location, Value::Vector(at + self.up)));
        assert!(vm.store.set(self.caller, END, Value::Vector(at - self.up)));
        assert!(vm.store.set(self.caller, SURFACE, Object(Some(self.wall))));
        for (entry, expected) in [(SEPARATE, Object(surface.map(|_| self.wall))), (CLEAR_RAY, Bool(surface.is_none()))] {
            let f = vm.find_function(self.class, entry).unwrap().unwrap();
            assert_eq!(vm.call(&f, Some(self.caller), self.class, []).unwrap(), Some(expected), "{entry} at {x}");
        }
        assert_eq!(vm.store.get(self.caller, SURFACE), Some(Object(surface)));
        let hit = vm.store.vector(self.caller, HIT);
        let normal = vm.store.vector(self.caller, NORMAL);
        if surface.is_some() {
            assert_eq!((hit.x, hit.y), (x, 0.0));
            assert!((hit.z - 1.0).abs() < 0.001, "{hit:?}");
            assert_eq!(normal, Vector::new(0.0, 0.0, 1.0));
        } else {
            assert_eq!((hit, normal), (Vector::ZERO, Vector::ZERO));
        }
    }

    fn sweep(&mut self, x: f32, expected: Option<ObjectId>) {
        let at = Vector::new(x, 0.0, 0.0);
        let hits = self.vm.line_check(at + self.up, at - self.up, EXT, None, crate::world::trace::WORLD);
        assert_eq!(hits.iter().filter_map(|hit| hit.0).collect::<Vec<_>>(), expected.as_slice(), "sweep at {x}");
        assert_eq!(self.vm.world_encroached(at, EXT, None), expected.is_some(), "overlap at {x}");
    }

    fn mover(&mut self) -> ObjectId {
        let mover = self.vm.new_object(self.class, None);
        for flag in [Actor::bCollideActors, Actor::bCollideWorld, Actor::bMovable] {
            assert!(self.vm.store.set(mover, flag, Bool(true)));
        }
        mover
    }

    fn check_move(&mut self, mover: ObjectId, x: f32, extent: Vector, pull_back: Option<f32>, case: &str) {
        let case = format!("{case}, size {extent:?} at {x}");
        let at = Vector::new(x, 0.0, 0.0);
        let (start, end) = (at + self.up, at - self.up);
        self.vm.set_collision_size(mover, (extent.x, extent.z));
        let moved = self.vm.move_check(mover, start, end - start);
        let traced = self.vm.line_check(start, end, extent, None, crate::world::trace::WORLD);
        assert_eq!(traced.len(), usize::from(pull_back.is_some()), "{case}: trace hits");
        let traced = traced.first().map(|(actor, hit)| (hit.time, hit.normal, *actor));
        let expected = pull_back.map(|_| (Vector::new(0.0, 0.0, 1.0), Some(self.wall)));
        for (query, found) in [("trace", traced), ("move", moved)] {
            assert_eq!(found.map(|(_, normal, actor)| (normal, actor)), expected, "{case}: {query}");
            if let (Some((time, ..)), Some(units)) = (found, pull_back) {
                let actual = start.lerp(end, time).z - extent.z;
                assert!((actual - units).abs() < 0.001, "{case}: {query} pulled back {actual}, expected {units} (time {time})");
            }
        }
        assert!(self.vm.store.set(mover, Actor::Location, Value::Vector(start)));
        self.vm.relocate(mover);
        let hit = self.vm.move_actor(mover, end - start, crate::physics::Bases::Block).unwrap();
        assert_eq!(hit.actor.map(|actor| (hit.normal, Some(actor))), expected, "{case}: actor");
        let stop = self.vm.store.vector(mover, Actor::Location);
        let rest = Vector::new(x, 0.0, pull_back.map_or(end.z, |units| 2.0 + units + extent.z));
        assert!((stop - rest).size() < 0.001, "{case}: actor stopped at {stop:?}, expected {rest:?}");
    }
}

#[test]
fn travel_rebuilds_the_first_mesh_trace_when_returning_to_the_same_location() {
    let mut p = Panel::new("panel-travel");
    let [near, far] = SECTIONS;
    let shared = 160.0;
    let first = ("First", near, far);
    for (map, x, empty) in [first, ("Second", far, near), first] {
        let old = p.wall;
        p.vm.leave_level(map).unwrap();
        assert!(p.vm.store.is_deleted(old));
        p.vm.set_loader(Arc::new(Loader::clone(p.vm.loader())));
        p.vm.level_url = crate::TravelUrl::parse(map);
        p.caller = p.vm.new_object(p.class, None);
        p.wall = mesh_wall(&mut p.vm, p.class);
        assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(true)));
        assert!(p.vm.store.set(p.wall, Actor::StaticMesh, Object(Some(p.mesh))));
        p.vm.world.primitives.seed_sections(p.mesh, [shared, x]);
        let surface = p.paint[usize::from(x == far)];
        assert!(p.vm.store.set(p.wall, Actor::Skins, Value::Array(vec![Object(Some(surface)); 2])));
        p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        p.line(shared, Some(surface));
        p.sweep(shared, Some(p.wall));
        p.line(x, Some(surface));
        p.line(empty, None);
        p.sweep(x, Some(p.wall));
        p.sweep(empty, None);
    }
}

#[test]
fn detailed_box_trace_keeps_the_struck_section_after_mirroring() {
    for fixed in [false, true] {
        let mut p = Panel::new("mesh-box-material");
        assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(fixed)));
        p.vm.world.primitives.seed_sections(p.mesh, SECTIONS);
        p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        for (scale, yaw) in [(1.0, 0), (-2.0, 16384), (0.5, 0), (0.5, 16384)] {
            assert!(p.vm.store.set(p.wall, Actor::Rotation, rot(0, yaw, 0)));
            p.set(RESIZE, [Float(scale)]);
            for (x, paint) in SECTIONS.into_iter().zip(p.paint) {
                let center = if yaw == 0 { Vector::new(x * scale, 0.0, 0.0) } else { Vector::new(0.0, x * scale, 0.0) };
                let start = center + p.up;
                let end = center - p.up;
                let mut args = [Value::Map, Value::Map, Value::Vector(end), Value::Vector(start), Value::Map, Value::Vector(EXT), Object(None)];
                let hit = p.vm.trace_native(crate::native_id::group::Trace::Trace, None, &mut args).unwrap();
                assert_eq!(hit, Some(Object(Some(p.wall))));
                assert_eq!(args[6], Object(Some(paint)), "fixed={fixed} scale={scale} x={x}");
                assert_eq!(args[1], vector(0.0, 0.0, 1.0));
                assert_eq!(args[0], vector(center.x, center.y, 2.0));
            }
        }
    }
}

#[test]
fn mesh_alpha_changes_surface_identity_without_opening_a_hole() {
    use crate::classes::Texture;
    let mut p = Panel::new("panel-alpha");
    p.vm.world.primitives.seed_sections(p.mesh, SECTIONS);
    assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(true)));
    p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
    for (masked, translucent) in [(false, false), (true, false), (false, true), (true, true)] {
        let surface = p.paint[usize::from(masked)];
        assert!(p.vm.store.set(surface, Texture::bMasked, Bool(masked)));
        assert!(p.vm.store.set(surface, Texture::bAlphaTexture, Bool(translucent)));
        assert!(p.vm.store.set(p.wall, Actor::Skins, Value::Array(vec![Object(Some(surface)); 2])));
        for x in SECTIONS {
            p.line(x, Some(surface));
            p.sweep(x, Some(p.wall));
        }
    }
}

#[test]
fn mesh_flags_set_collision_preserves_omitted_flags_and_relinks_fixed_shapes() {
    for (fixed, enabled, edited) in [(true, true, false), (true, true, true), (true, false, false), (false, true, false)] {
        let mut p = Panel::new("panel-toggle");
        assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(fixed)));
        assert!(p.vm.store.set(p.wall, Actor::bCollideActors, Bool(enabled)));
        p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        let [mut bx, mut lx] = SECTIONS;
        p.line(lx, enabled.then_some(p.paint[1]));
        p.sweep(bx, enabled.then_some(p.wall));
        if edited {
            p.set(RESIZE, [Float(2.0)]);
            p.line(lx, None);
            p.sweep(bx, None);
            bx *= 2.0;
            lx *= 2.0;
        }
        for (name, collide, block) in [(KEEP, enabled, true), (PASS, enabled, false), (DISABLE, false, false), (ENABLE, true, false), (KEEP, true, false)] {
            p.set(name, []);
            let flags = [Actor::bCollideActors, Actor::bBlockActors, Actor::bBlockPlayers].map(|field| p.vm.store.read_or(p.wall, field, false));
            assert_eq!(flags, [collide, block, true], "{name}");
            p.line(lx, collide.then_some(p.paint[1]));
            p.sweep(bx, collide.then_some(p.wall));
        }
    }
}

#[test]
fn mesh_flags_fixed_edits_place_the_same_exact_entry_as_a_cold_build() {
    use crate::hash::Gather;
    const SIZE: &str = "SetCollisionSize";
    const PROBES: [f32; 4] = [-800.0, -400.0, 0.0, 800.0];
    let [none, near, wide, everywhere] = [[false; 4], [false, false, true, false], [false, true, true, false], [true; 4]];
    for (geometry, rebuild) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut p = Panel::new("panel-hash");
        let wall = p.wall;
        assert!(p.vm.store.set(wall, Actor::bStatic, Bool(true)));
        assert!(p.vm.store.set(wall, Actor::bWorldGeometry, Bool(geometry)));
        let long = p.vm.stub("LongPanel", crate::bones::STATIC_MESH);
        p.vm.world.primitives.seed_mesh(p.mesh, 32.0, 96.0, 1);
        p.vm.world.primitives.seed_mesh(long, 32.0, 432.0, 1);
        p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        let found = |vm: &mut Vm<Arc<Loader>>| [Gather::All, Gather::Traced].map(|gather| PROBES.map(|x| {
            let entries = vm.entries_near([x, 0.0], [x, 0.0], 0.0, gather);
            let held = entries.iter().any(|entry| entry.actor == wall);
            vm.give_entries(entries);
            held
        }));
        let mut traced = !geometry;
        assert_eq!(found(&mut p.vm), [near, if traced { near } else { none }]);
        for (edit, value, expected) in [
            (SIZE, Float(300.0), wide),
            (SIZE, Float(5000.0), everywhere),
            (SIZE, Float(0.0), near),
            (RESIZE, Float(2.0), near),
            (RESIZE, Float(4.0), wide),
            (RESIZE, Float(1.0), near),
            (SWAP, Object(Some(long)), wide),
        ] {
            let case = format!("geometry={geometry} rebuild={rebuild} {edit} {value:?}");
            if edit == SIZE {
                p.vm.call_native(SIZE, Some(wall), &mut [value]).unwrap();
            } else {
                p.set(edit, [value]);
                traced = true;
            }
            assert!(p.vm.hash.built, "{case}");
            if rebuild {
                p.vm.hash.built = false;
            }
            assert_eq!(found(&mut p.vm), [expected, if traced { expected } else { none }], "{case}");
        }
    }
}

#[test]
fn mesh_flags_visibility_and_extent_filters_are_independent() {
    for (fixed, initial_lines, initial_boxes) in [(true, true, true), (true, true, false), (true, false, true), (true, false, false), (false, true, true)] {
        let mut p = Panel::new("panel-filter");
        let lines = Actor::bBlockZeroExtentTraces;
        let boxes = Actor::bBlockNonZeroExtentTraces;
        assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(fixed)));
        assert!(p.vm.store.set(p.wall, lines, Bool(initial_lines)));
        assert!(p.vm.store.set(p.wall, boxes, Bool(initial_boxes)));
        p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        for hidden in [false, true, false] {
            assert!(p.vm.store.set(p.wall, Actor::bHidden, Bool(hidden)));
            for (line, sweep) in [(true, false), (false, true), (false, false), (true, true)] {
                assert!(p.vm.store.set(p.wall, lines, Bool(line)));
                assert!(p.vm.store.set(p.wall, boxes, Bool(sweep)));
                p.line(SECTIONS[1], line.then_some(p.paint[1]));
                p.sweep(SECTIONS[0], sweep.then_some(p.wall));
            }
        }
    }
}

#[test]
fn mesh_flags_skins_and_lods_leave_section_identity_and_collision_intact() {
    for fixed in [false, true] {
        let mut p = Panel::new("panel-skins");
        assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(fixed)));
        p.vm.world.primitives.seed_sections(p.mesh, SECTIONS);
        p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        let placement = p.vm.placement(p.wall);
        let original = Arc::clone(&p.vm.placed_shape(p.wall, &placement).unwrap().lines);
        let [a, b] = ["A", "B"].map(|name| p.vm.stub(name, TEXTURE));
        let far = p.vm.stub("FarPanel", crate::bones::STATIC_MESH);
        p.vm.world.primitives.seed_mesh(far, 512.0, 512.0, 0);
        for (distance, overrides, expected) in [
            (500.0, vec![None, Some(a)], [p.paint[0], a]),
            (1000.0, vec![Some(b), Some(a)], [b, a]),
            (500.0, vec![Some(b)], [b, p.paint[1]]),
            (250.0, vec![], p.paint),
        ] {
            let skins = overrides.into_iter().map(Object).collect();
            assert!(p.vm.store.set(p.wall, Actor::Skins, Value::Array(skins)));
            p.vm.call_native(SET_LOD, Some(p.wall), &mut [Float(distance), Object(Some(far))]).unwrap();
            assert!(p.vm.static_mesh_lods(p.wall).contains(&(distance, Some(far))));
            for eye_distance in [499.0_f32, 500.0, 1000.0, 999.0, 499.0] {
                for (x, material) in SECTIONS.into_iter().zip(expected) {
                    p.up.z = (eye_distance * eye_distance - x * x).sqrt();
                    p.line(x, Some(material));
                    p.sweep(x, Some(p.wall));
                }
            }
            p.line(512.0, None);
            p.sweep(512.0, None);
            let shape = p.vm.placed_shape(p.wall, &placement).unwrap();
            assert!(Arc::ptr_eq(&original, &shape.lines));
            for part in [&shape.lines, &shape.boxes] {
                assert_eq!([part.slot(0), part.slot(1)], [Some(0), Some(1)]);
            }
        }
    }
}

#[test]
fn mesh_flags_draw_type_and_mesh_lifetime_choose_the_live_primitive() {
    let mut p = Panel::new("panel-draw");
    assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(true)));
    p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
    let replacement = p.vm.stub("SecondPanel", crate::bones::STATIC_MESH);
    p.vm.world.primitives.seed_mesh(replacement, 512.0, 768.0, 0);
    assert!(p.vm.store.set(p.wall, Actor::Skins, Value::Array(vec![Object(Some(p.paint[0]))])));
    let disabled = 0;
    for draw in [disabled, EDrawType::Sprite as u8, EDrawType::StaticMesh as u8] {
        p.set(DRAW, [Byte(draw)]);
        assert_eq!(p.vm.store.get(p.wall, Actor::DrawType), Some(Byte(draw)));
        assert_eq!(p.vm.store.get(p.wall, Actor::StaticMesh), Some(Object(Some(p.mesh))));
        p.line(SECTIONS[1], Some(p.paint[1]));
        p.sweep(SECTIONS[0], Some(p.wall));
    }
    p.set(SWAP, [Object(Some(replacement))]);
    p.set(DRAW, [Byte(disabled)]);
    p.line(SECTIONS[1], None);
    p.line(768.0, Some(p.paint[0]));
    p.sweep(512.0, Some(p.wall));
    p.set(SWAP, [Object(None)]);
    p.line(768.0, None);
    p.sweep(512.0, None);
}

#[test]
fn mesh_flags_a_linked_mesh_replaces_the_static_mesh_until_it_is_cleared() {
    let [bx, lx] = [600.0, 900.0];
    let near = |vm: &mut Vm<Arc<Loader>>| vm.radius_actors(Vector::ZERO, 1000.0, |_, id| Some(id));
    for (fixed, starts_linked) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut p = Panel::new("panel-link");
        let wall = p.wall;
        let [rig, other] = ["Rig", "OtherRig"].map(|name| p.vm.stub(name, p2_assets::SKELETAL_MESH_CLASS));
        let twin = mesh_wall(&mut p.vm, p.class);
        for actor in [wall, twin] {
            assert!(p.vm.store.set(actor, Actor::bStatic, Bool(fixed)));
            assert!(p.vm.store.set(actor, Actor::StaticMesh, Object(Some(p.mesh))));
            assert!(p.vm.store.set(actor, Actor::Mesh, Object(starts_linked.then_some(rig))));
            for size in [Actor::CollisionRadius, Actor::CollisionHeight] {
                assert!(p.vm.store.set(actor, size, Float(8.0)));
            }
        }
        for flag in [Actor::bBlockZeroExtentTraces, Actor::bBlockNonZeroExtentTraces] {
            assert!(p.vm.store.set(twin, flag, Bool(false)));
        }
        p.vm.world.primitives.seed_mesh(p.mesh, bx, lx, 1);
        p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        assert_eq!(p.vm.static_line_cached(wall), fixed);
        p.line(lx, (!starts_linked).then_some(p.paint[1]));
        p.sweep(bx, (!starts_linked).then_some(wall));
        assert_eq!(near(&mut p.vm), [wall, twin]);
        let link = p.vm.find_function(p.class, LINK).unwrap().unwrap();
        let mut replaced = fixed && starts_linked;
        for mesh in [None, Some(rig), Some(rig), Some(other), None, None, Some(other), None] {
            assert!(p.vm.store.set(wall, Actor::bNetDirty, Bool(false)));
            assert_eq!(p.vm.call(&link, Some(wall), p.class, [Object(mesh)]).unwrap(), None);
            assert_eq!(p.vm.store.get(wall, Actor::Mesh), Some(Object(mesh)));
            assert_eq!(p.vm.store.get(wall, Actor::StaticMesh), Some(Object(Some(p.mesh))));
            assert_eq!(p.vm.store.get(wall, Actor::bNetDirty), Some(Bool(false)));
            assert!(p.vm.hash.built);
            replaced |= fixed && mesh.is_some();
            let shown = mesh.is_none();
            p.line(lx, shown.then_some(p.paint[1]));
            p.sweep(bx, shown.then_some(wall));
            p.sweep(0.0, (!shown).then_some(wall));
            assert_eq!(p.vm.static_shape_replaced(wall), replaced);
            assert_eq!(near(&mut p.vm), [wall, twin], "fixed={fixed} starts_linked={starts_linked} {mesh:?}");
        }
        if !starts_linked {
            p.vm.relocate(wall);
            assert_eq!(near(&mut p.vm), [twin, wall]);
        }
    }
}

#[test]
fn simple_collision_uses_the_model_pull_back_for_lines_and_boxes_independently() {
    let model = crate::collision::floor_model();
    let choices = [(false, false), (false, true), (true, false), (true, true)];
    for fixed in [false, true] {
        for collision_model in [Some(&model), None] {
            for (simple_box, simple_line) in choices {
                let case = format!("fixed={fixed} model={} box={simple_box} line={simple_line}", collision_model.is_some());
                let mut p = Panel::new("panel-pull-back");
                assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(fixed)));
                p.vm.world.primitives.seed_saved_mesh(p.mesh, &crate::collision::floor_mesh(&model, simple_box, simple_line), collision_model);
                let mover = p.mover();
                p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
                assert_eq!(p.vm.static_line_cached(p.wall), fixed, "{case}");
                let line = if collision_model.is_some() && simple_line { 0.5 } else { 1.0 };
                let boxed = if collision_model.is_some() && simple_box { 4.0 } else { 1.0 };
                for (extent, units) in [(Vector::ZERO, line), (EXT, boxed)] {
                    p.check_move(mover, 0.0, extent, Some(units), &case);
                    p.check_move(mover, 32.0, extent, None, &case);
                }
                let live = if fixed { None } else { p.vm.line_shape(p.wall) };
                let overlay = p2_collision::LineOverlay::new(Default::default(), live.into_iter().collect(), Default::default());
                let hit = p.vm.static_world().line_now(p.up, -p.up, &overlay, None).unwrap();
                assert_eq!(hit.normal, Vector::new(0.0, 0.0, 1.0), "{case}: overlay");
                assert!((hit.location.z - line).abs() < 0.001, "{case}: overlay pulled back {}, expected {line}", hit.location.z);
                let placement = p.vm.placement(p.wall);
                let shape = p.vm.placed_shape(p.wall, &placement).unwrap();
                assert_eq!(Arc::ptr_eq(&shape.lines, &shape.boxes), collision_model.is_none() || simple_box == simple_line, "{case}");

                let replacement = p.vm.stub("OtherFloor", crate::bones::STATIC_MESH);
                let swapped = crate::collision::floor_mesh(&model, !simple_box, !simple_line);
                p.vm.world.primitives.seed_saved_mesh(replacement, &swapped, Some(&model));
                p.set(SWAP, [Object(Some(replacement))]);
                for (extent, units) in [(Vector::ZERO, if simple_line { 1.0 } else { 0.5 }), (EXT, if simple_box { 1.0 } else { 4.0 })] {
                    p.check_move(mover, 0.0, extent, Some(units), &case);
                }
                assert!(p.vm.store.set(p.wall, Actor::Rotation, rot(0, 16384, 0)));
                p.set(RESIZE, [Float(-2.0)]);
                p.set(SWAP, [Object(Some(p.mesh))]);
                p.check_move(mover, 0.0, Vector::ZERO, Some(line), &case);
                p.check_move(mover, 0.0, EXT, Some(boxed), &case);
            }
        }
    }
}

#[test]
fn zero_size_moves_hit_the_line_shape_and_sized_moves_the_box() {
    let swapped = [512.0, 768.0];
    let mirrored = swapped.map(|x: f32| -x);
    let everywhere = [SECTIONS, swapped, mirrored].concat();
    for fixed in [false, true] {
        for sizes in [[Vector::ZERO, EXT], [EXT, Vector::ZERO]] {
            let mut p = Panel::new("panel-move");
            assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(fixed)));
            assert!(p.vm.store.set(p.wall, Actor::Skins, Value::Array(vec![Object(Some(p.paint[0]))])));
            let replacement = p.vm.stub("SecondPanel", crate::bones::STATIC_MESH);
            p.vm.world.primitives.seed_mesh(replacement, swapped[0], swapped[1], 0);
            let mover = p.mover();
            let case = format!("fixed={fixed}, first size {:?}", sizes[0]);
            p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
            for (change, shown) in [
                (None, Some((SECTIONS, p.paint[1]))),
                (Some((SWAP, Object(Some(replacement)))), Some((swapped, p.paint[0]))),
                (Some((RESIZE, Float(-1.0))), Some((mirrored, p.paint[0]))),
                (Some((SWAP, Object(None))), None),
            ] {
                if let Some((name, value)) = change {
                    p.set(name, [value]);
                }
                for extent in sizes.into_iter().chain([Vector::new(1.0, 1.0, 0.0), Vector::new(0.0, 0.0, 1.0)]) {
                    let target = shown.map(|([bx, lx], _)| if extent == Vector::ZERO { lx } else { bx });
                    for x in target.into_iter().chain(everywhere.iter().copied().filter(|&x| Some(x) != target)) {
                        p.check_move(mover, x, extent, (Some(x) == target).then_some(1.0), &case);
                    }
                }
                for &x in &everywhere {
                    p.line(x, shown.filter(|([_, lx], _)| *lx == x).map(|(_, paint)| paint));
                }
            }
        }
    }
}

#[test]
fn pivoted_mesh_blocks_on_its_drawn_faces_after_stretching_and_swapping() {
    const PIVOT: Vector = Vector::new(32.0, -16.0, 8.0);
    const AT: Vector = Vector::new(512.0, -256.0, 128.0);
    const PAWN: Vector = Vector::new(6.0, 6.0, 10.0);
    const REACH: f32 = 48.0;
    const SIMPLE: usize = 2;
    let v = Vector::new;
    let r = std::f32::consts::FRAC_1_SQRT_2;
    let faces = [
        [[128.0, -48.0, 104.0], [192.0, -48.0, 40.0], [160.0, 48.0, 72.0]],
        [[-112.0, 80.0, -56.0], [-80.0, 16.0, -56.0], [-96.0, 48.0, 136.0]],
        [[0.0, -160.0, -88.0], [0.0, -128.0, -152.0], [96.0, -144.0, -120.0]],
    ];
    let scales = [
        (v(-1.0, 2.0, 0.5), [(v(-128.0, 0.0, 32.0), v(-1.0, 0.0, 2.0)), (v(128.0, 128.0, 0.0), v(-4.0, 1.0, 0.0)), (v(0.0, -256.0, -64.0), v(0.0, 1.0, 2.0))]),
        (v(1.0, -1.0, -2.0), [(v(128.0, 0.0, -128.0), v(2.0, 0.0, -1.0)), (v(-128.0, -64.0, 0.0), v(2.0, -1.0, 0.0)), (v(0.0, 128.0, 256.0), v(0.0, -4.0, -1.0))]),
    ];
    let poses = [
        (rot(0, 8192, 16384), [v(r, r, 0.0), v(0.0, 0.0, -1.0), v(-r, r, 0.0)]),
        (rot(8192, 16384, 0), [v(0.0, r, r), v(-1.0, 0.0, 0.0), v(0.0, -r, r)]),
    ];
    let simple = p2_assets::Model { points: faces[SIMPLE].to_vec(), ..crate::collision::floor_model() };
    let saved = [true, false].map(|simple_box| {
        let slots = if simple_box { [0u16, 1] } else { [1, 0] };
        let sections = slots.map(|slot| p2_assets::MeshSection {
            is_strip: false, first_index: 3 * slot, min_vertex_index: 3 * slot, max_vertex_index: 3 * slot + 2, num_triangles: 1, num_primitives: 1,
        });
        p2_assets::StaticMesh {
            sections: sections.to_vec(), indices: (0..6).collect(), positions: faces[..SIMPLE].concat(),
            collision_triangles: vec![[0, 1, 2], [3, 4, 5]], collision_materials: slots.map(u32::from).to_vec(),
            ..crate::collision::floor_mesh(&simple, simple_box, !simple_box)
        }
    });
    for fixed in [false, true] {
        for (rotation, [x, y, z]) in &poses {
            let mut p = Panel::new("panel-pivot");
            let other = p.vm.stub("OtherPanel", crate::bones::STATIC_MESH);
            for (mesh, geometry) in [p.mesh, other].into_iter().zip(&saved) {
                p.vm.world.primitives.seed_saved_mesh(mesh, geometry, Some(&simple));
            }
            for (field, value) in [(Actor::Location, AT), (Actor::PrePivot, PIVOT), (Actor::DrawScale3D, scales[0].0)] {
                assert!(p.vm.store.set(p.wall, field, Value::Vector(value)));
            }
            assert!(p.vm.store.set(p.wall, Actor::Rotation, rotation.clone()));
            assert!(p.vm.store.set(p.wall, Actor::bStatic, Bool(fixed)));
            assert!(p.vm.store.set(p.wall, Actor::Skins, Value::Array(p.paint.map(|paint| Object(Some(paint))).to_vec())));
            let mover = p.mover();
            p.vm.cache_world_shapes(p2_collision::StaticWorld::default());
            let turned = |body: Vector| *x * body.x + *y * body.y + *z * body.z;
            for (edit, live, simple_box) in [
                (None, 0, true),
                (Some((SWAP, Object(Some(other)))), 0, false),
                (Some((STRETCH, Value::Vector(scales[1].0))), 1, false),
                (Some((SWAP, Object(Some(p.mesh)))), 1, true),
            ] {
                if let Some((name, value)) = edit {
                    p.set(name, [value]);
                }
                let drawn = p.vm.drawn_placement(p.wall);
                let drawn = p2_assets::pose::actor_to_world(drawn.location, drawn.rotation, drawn.scale, drawn.pre_pivot);
                let mesh = &saved[usize::from(!simple_box)];
                let mut materials = [None; 3];
                for (slot, &section) in mesh.sections.iter().enumerate() {
                    let triangle = mesh.section_triangles(section).next().unwrap();
                    let [a, b, c] = triangle.map(|index| Vector::from(drawn.transform_point(mesh.positions[usize::from(index)])));
                    let face = if simple_box { slot } else { 1 - slot };
                    let (offset, normal) = scales[live].1[face];
                    let center = AT + turned(offset);
                    assert!(((a + b + c) * (1.0 / 3.0) - center).size() < 0.01, "{rotation:?} section {slot} center");
                    assert!((b - a).cross(c - a).normalize().dot(turned(normal).normalize()).abs() > 0.9999, "{rotation:?} section {slot} normal");
                    materials[face] = Some(p.paint[slot]);
                }
                for (scale, (_, placed)) in scales.iter().enumerate() {
                    for (face, &(center, normal)) in placed.iter().enumerate() {
                        let (center, normal) = (AT + turned(center), turned(normal).normalize());
                        let (start, end) = (center + normal * REACH, center - normal * REACH);
                        for (extent, uses_simple, simple_units) in [(Vector::ZERO, !simple_box, 0.5), (PAWN, simple_box, 4.0)] {
                            let case = format!("fixed={fixed} {rotation:?} live={live} simple_box={simple_box} scale={scale} face={face} size={extent:?}");
                            let struck = scale == live && (face == SIMPLE) == uses_simple;
                            let mut args = [Value::Map, Value::Map, Value::Vector(end), Value::Vector(start), Value::Map, Value::Vector(extent), Object(None)];
                            let traced = p.vm.trace_native(crate::native_id::group::Trace::Trace, None, &mut args).unwrap();
                            assert_eq!(traced, Some(Object(struck.then_some(p.wall))), "{case}: trace");
                            assert_eq!(args[6], Object(materials[face].filter(|_| struck)), "{case}: material");
                            p.vm.set_collision_size(mover, (extent.x, extent.z));
                            let moved = p.vm.move_check(mover, start, end - start);
                            assert_eq!(moved.map(|(.., actor)| actor), struck.then_some(Some(p.wall)), "{case}: move");
                            let Some((time, move_normal, _)) = moved else { continue };
                            let [Value::Vector(trace_at), Value::Vector(trace_normal), ..] = args else { panic!("{case}") };
                            let gap = normal.map(f32::abs).dot(extent) + if uses_simple { simple_units } else { 1.0 };
                            let rest = center + normal * gap;
                            for (query, at, facing) in [("trace", trace_at, trace_normal), ("move", start.lerp(end, time), move_normal)] {
                                assert!((at - rest).size() < 0.01, "{case}: {query} stopped at {at:?}, expected {rest:?}");
                                assert!((facing - normal).size() < 0.001, "{case}: {query} normal {facing:?}, expected {normal:?}");
                            }
                        }
                    }
                }
            }
        }
    }
}
