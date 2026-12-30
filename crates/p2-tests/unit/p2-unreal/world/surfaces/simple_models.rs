use super::*;
use classes::Actor;
use p2_package::{NAME_CLASS, NAME_CORE};
use p2_test_package::compact;

const SHAPES: &str = "Shapes";
const HULLS: &str = "Hulls";
const HULL: &str = "Collision";
const PAINT: &str = "Paint";
const BRUSH: &str = "Brush";
const SIMPLE_LINE: &str = "UseSimpleLineCollision";
const PRIMITIVE_SIZE: usize = 41;
const NONE: i32 = -1;
const UP: [f32; 3] = [0.0, 0.0, 1.0];
const FLAT: [f32; 4] = [0.0, 0.0, 1.0, 0.0];
const SLANT: f32 = 10.0;
const PAWN_EXTENT: Vector = Vector::new(1.0, 1.0, 1.0);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Geometry {
    Static,
    Movable,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Lines {
    Simple,
    Detailed,
    Imported,
    Brush,
}

fn put_floats(out: &mut Vec<u8>, values: &[f32]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn put_ints(out: &mut Vec<u8>, values: &[i32]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn put_compacts(out: &mut Vec<u8>, values: &[i32]) {
    for &value in values {
        compact(out, value);
    }
}

fn painted_and_bare_model(paint: i32) -> Vec<u8> {
    const UNREAD_NODE_BYTES: usize = 32;
    let points = [[-8.0, -8.0, 0.0], [0.0, -8.0, 0.0], [8.0, -8.0, 0.0], [-8.0, 8.0, 0.0], [0.0, 8.0, 0.0], [8.0, 8.0, 0.0]];
    let (painted, bare) = ([0, 1, 4, 3], [1, 2, 5, 4]);

    let mut out = vec![0; PRIMITIVE_SIZE];
    compact(&mut out, 1);
    put_floats(&mut out, &UP);
    compact(&mut out, points.len() as i32);
    put_floats(&mut out, points.as_flattened());

    let nodes = [(0, 0, 1), (4, 1, NONE)];
    compact(&mut out, nodes.len() as i32);
    for (vert_pool, surface, coplanar) in nodes {
        put_floats(&mut out, &FLAT);
        let (zone_set_size, flags, num_vertices) = (0, 0, 4);
        put_ints(&mut out, &[zone_set_size]);
        out.push(flags);
        let (back, front, collision_bound, render_bound) = (NONE, NONE, NONE, NONE);
        put_compacts(&mut out, &[vert_pool, surface, back, front, coplanar, collision_bound, render_bound]);
        out.extend([0; UNREAD_NODE_BYTES]);
        let zones = [0; 2];
        out.extend(zones);
        out.push(num_vertices);
        let (leaves, section, first_vertex, light_map) = ([NONE; 2], NONE, 0, NONE);
        put_ints(&mut out, &[leaves[0], leaves[1], section, first_vertex, light_map]);
    }

    let materials = [paint, 0];
    compact(&mut out, materials.len() as i32);
    for material in materials {
        compact(&mut out, material);
        let poly_flags = 0;
        put_ints(&mut out, &[poly_flags]);
        let (base, normal, texture_u, texture_v, brush_poly, actor) = (0, 0, 0, 0, NONE, 0);
        put_compacts(&mut out, &[base, normal, texture_u, texture_v, brush_poly, actor]);
        put_floats(&mut out, &FLAT);
        let light_map_scale = 32.0;
        put_floats(&mut out, &[light_map_scale]);
    }

    compact(&mut out, (painted.len() + bare.len()) as i32);
    for point in painted.into_iter().chain(bare) {
        let side = NONE;
        put_compacts(&mut out, &[point, side]);
    }
    let (shared_sides, zones) = (0, 0);
    put_ints(&mut out, &[shared_sides, zones]);
    let (polys, bounds, leaf_hulls, leaves, lights) = (0, 0, 0, 0, 0);
    put_compacts(&mut out, &[polys, bounds, leaf_hulls, leaves, lights]);
    let (root_outside, linked) = (1, 0);
    put_ints(&mut out, &[root_outside, linked]);
    let (sections, light_maps, light_map_textures) = (0, 0, 0);
    put_compacts(&mut out, &[sections, light_maps, light_map_textures]);
    out
}

fn mesh_with_model(model: i32, start_in_file: usize) -> Vec<u8> {
    const BOX_SIZE: usize = 25;
    const PLANES_SIZE: usize = 64;
    let corners = [[-16.0, -16.0, 0.0], [16.0, -16.0, 0.0], [0.0, 16.0, 0.0]];
    let (empty, revision) = (0, 0);

    let mut out = vec![0; PRIMITIVE_SIZE];
    let sections = empty;
    compact(&mut out, sections);
    out.extend([0; BOX_SIZE]);
    compact(&mut out, corners.len() as i32);
    for corner in corners {
        put_floats(&mut out, &corner);
        put_floats(&mut out, &UP);
    }
    put_ints(&mut out, &[revision]);
    for _colors_then_alphas in 0..2 {
        compact(&mut out, empty);
        put_ints(&mut out, &[revision]);
    }
    let uv_streams = empty;
    compact(&mut out, uv_streams);
    for _indices_then_wireframe in 0..2 {
        compact(&mut out, empty);
        put_ints(&mut out, &[revision]);
    }

    let (triangles, slot) = (1, 0);
    put_compacts(&mut out, &[model, triangles]);
    out.extend([0; PLANES_SIZE]);
    put_compacts(&mut out, &[0, 1, 2, slot]);
    let (nodes, triangle, coplanar, children) = (1, 0, NONE, [NONE; 2]);
    put_compacts(&mut out, &[nodes, triangle, coplanar, children[0], children[1]]);
    out.extend([0; BOX_SIZE]);

    let raw_triangles = [0];
    let raw_end = start_in_file + out.len() + size_of::<i32>() + raw_triangles.len();
    put_ints(&mut out, &[raw_end as i32]);
    out.extend(raw_triangles);
    let (version, physics_props) = (0, 0);
    put_ints(&mut out, &[version]);
    compact(&mut out, physics_props);
    out
}

struct Floor {
    vm: Vm<Arc<Loader>>,
    actor: ObjectId,
    paint: ObjectId,
    skin: ObjectId,
}

impl Floor {
    fn new(tag: &str, lines: Lines, geometry: Geometry, location: Vector) -> Self {
        let tag = format!("{tag}-{lines:?}-{geometry:?}");
        let mut shapes = PackageBuilder::new(SHAPES);
        let [mesh, model, material] = [crate::bones::STATIC_MESH, crate::bones::MODEL, MATERIAL].map(|class| shapes.import(ENGINE, (NAME_CORE, NAME_CLASS), class));
        let paint = shapes.object(material, PAINT);
        let model = if lines == Lines::Imported {
            let mut hulls = PackageBuilder::new(HULLS);
            let class = hulls.import(ENGINE, (NAME_CORE, NAME_CLASS), crate::bones::MODEL);
            let hull = hulls.object(class, HULL);
            let paint = hulls.import(SHAPES, (ENGINE, MATERIAL), PAINT);
            hulls.native_data(hull, painted_and_bare_model(paint));
            hulls.write_to_temp(&tag).unwrap();
            shapes.import(HULLS, (ENGINE, crate::bones::MODEL), HULL)
        } else {
            let hull = shapes.object(model, HULL);
            shapes.native_data(hull, painted_and_bare_model(paint));
            hull
        };
        let mesh = shapes.object(mesh, "Panel");
        shapes.default_value(mesh, SIMPLE_LINE, DefaultValue::Bool(lines != Lines::Detailed));
        let unplaced = mesh_with_model(model, 0);
        shapes.native_data(mesh, unplaced.clone());
        let start = shapes.bytes().windows(unplaced.len()).position(|bytes| bytes == unplaced).unwrap();
        shapes.native_data(mesh, mesh_with_model(model, start));
        shapes.write_to_temp(&tag).unwrap();

        let mut package = PackageBuilder::new(ENGINE);
        let vector = package.struct_type("Vector");
        for axis in ["X", "Y", "Z"] {
            package.property(vector, axis, PropertyType::Float, 0);
        }
        let base = package.class(ACTOR, None);
        for field in [Actor::Location, Actor::DrawScale3D] {
            package.property(base, field.declared().name, PropertyType::Struct(vector), 0);
        }
        package.default_value(base, Actor::DrawScale3D.declared().name, DefaultValue::Vector([1.0; 3]));
        package.property(base, Actor::DrawScale.declared().name, PropertyType::Float, 0);
        package.default_value(base, Actor::DrawScale.declared().name, DefaultValue::Float(1.0));
        let solid = [Actor::bWorldGeometry, Actor::bCollideActors, Actor::bBlockZeroExtentTraces, Actor::bBlockNonZeroExtentTraces];
        for flag in solid {
            package.property(base, flag.declared().name, PropertyType::Bool, 0);
            package.default_value(base, flag.declared().name, DefaultValue::Bool(true));
        }
        package.property(base, Actor::bStatic.declared().name, PropertyType::Bool, 0);
        for shape in [Actor::StaticMesh, Actor::Brush] {
            package.property(base, shape.declared().name, PropertyType::Object, 0);
        }
        package.array_property(base, Actor::Skins.declared().name, PropertyType::Object, 0);
        package.class(BRUSH, Some(base));
        let mesh_class = package.class(crate::bones::STATIC_MESH, None);
        package.property(mesh_class, SIMPLE_LINE, PropertyType::Bool, 0);
        package.class(crate::bones::MODEL, None);
        package.class(MATERIAL, None);

        let mut vm = surface_vm(&package, &tag);
        let shapes = vm.loader.loaded_id(SHAPES).unwrap();
        let [paint, mesh] = [paint, mesh].map(|export| vm.load_object(shapes, export as usize - 1).unwrap());
        let owner = if lines == Lines::Brush { BRUSH } else { ACTOR };
        let [actor, skin] = [owner, MATERIAL].map(|name| {
            let class = vm.find_class(ENGINE, name).unwrap();
            vm.new_object(class, None)
        });
        vm.store.set_vector(actor, Actor::Location, location);
        assert!(vm.store.set(actor, Actor::bStatic, Value::Bool(geometry == Geometry::Static)));
        assert!(vm.store.set(actor, Actor::StaticMesh, Value::Object(Some(mesh))));
        if lines == Lines::Brush {
            let brush = vm.load_object(shapes, model as usize - 1).unwrap();
            assert!(vm.store.set(actor, Actor::Brush, Value::Object(Some(brush))));
        }
        assert!(vm.store.set(actor, Actor::Skins, Value::Array(vec![Value::Object(Some(skin))])));
        vm.cache_world_shapes(StaticWorld::default());
        assert_eq!(vm.static_line_cached(actor), geometry == Geometry::Static);
        Self { vm, actor, paint, skin }
    }

    fn check(&mut self, (x, delta): (f32, f32), extent: Vector, expected: Option<ObjectId>) -> Vector {
        let (hit, location, material) = trace(&mut self.vm, x, delta, extent);
        let case = format!("static {}, x {x}, delta {delta}, extent {extent:?}, stopped at {location:?}", self.vm.static_line_cached(self.actor));
        assert_eq!(hit, Value::Object(Some(self.actor)), "{case}");
        assert_eq!(material, Value::Object(expected), "{case}");
        let Value::Vector(location) = location else { panic!("{case}") };
        location
    }

    fn check_painted_polygon(&mut self) {
        let paint = Some(self.paint);
        for line in [(-4.0, 0.0), (0.2, SLANT)] {
            let stopped = self.check(line, Vector::ZERO, paint);
            assert!(stopped.x < 0.0, "{line:?} stopped at {stopped:?}");
        }
    }

    fn check_bare_and_outside(&mut self) {
        for line in [(4.0, 0.0), (-0.2, -SLANT), (-7.9, SLANT)] {
            self.check(line, Vector::ZERO, None);
        }
    }
}

fn check_model_polygons(tag: &str, lines: Lines) {
    for geometry in [Geometry::Static, Geometry::Movable] {
        let mut floor = Floor::new(tag, lines, geometry, Vector::ZERO);
        floor.check_painted_polygon();
        floor.check_bare_and_outside();
        floor.check((-4.0, 0.0), PAWN_EXTENT, None);
    }
}

#[test]
fn a_simple_line_on_a_static_mesh_reports_the_model_material_under_the_backed_off_hit() {
    Floor::new("simple-line-paint", Lines::Simple, Geometry::Static, Vector::ZERO).check_painted_polygon();
}

#[test]
fn a_simple_line_on_a_movable_mesh_reports_the_model_material_under_the_backed_off_hit() {
    Floor::new("simple-line-paint", Lines::Simple, Geometry::Movable, Vector::ZERO).check_painted_polygon();
}

#[test]
fn a_simple_line_reports_no_material_on_a_bare_polygon_or_outside_the_stored_ones() {
    for geometry in [Geometry::Static, Geometry::Movable] {
        let mut floor = Floor::new("simple-line-bare", Lines::Simple, geometry, Vector::ZERO);
        floor.check_bare_and_outside();
        let mut moved = Floor::new("simple-line-bare", Lines::Simple, geometry, Vector::new(64.0, 0.0, 0.0));
        moved.check((60.0, 0.0), Vector::ZERO, None);
    }
}

#[test]
fn a_simple_line_resolves_a_model_and_material_imported_across_packages() {
    check_model_polygons("simple-line-imported", Lines::Imported);
}

#[test]
fn a_line_on_a_brush_reports_its_model_material_and_never_the_actor_skin() {
    check_model_polygons("brush-line", Lines::Brush);
}

#[test]
fn detailed_lines_keep_the_actor_skin_and_simple_boxes_report_no_material() {
    for geometry in [Geometry::Static, Geometry::Movable] {
        for lines in [Lines::Simple, Lines::Detailed] {
            let mut floor = Floor::new("simple-line-controls", lines, geometry, Vector::ZERO);
            floor.check((-4.0, 0.0), PAWN_EXTENT, None);
            if lines == Lines::Detailed {
                let skin = Some(floor.skin);
                for line in [(-4.0, 0.0), (0.2, SLANT), (4.0, 0.0), (-7.9, SLANT)] {
                    floor.check(line, Vector::ZERO, skin);
                }
            }
        }
    }
}
