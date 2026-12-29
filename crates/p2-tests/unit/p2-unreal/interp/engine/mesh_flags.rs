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
        let (mut p, actor, class, _) = mesh_trace_package();
        let rotation = structure(&mut p, "Rotator", &["Pitch", "Yaw", "Roll"], Ty::Int);
        p.property(actor, Actor::Rotation.declared().name, rotation, 0);
        for field in [Actor::bHidden, Actor::bBlockPlayers, Actor::bBlockActors] {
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
