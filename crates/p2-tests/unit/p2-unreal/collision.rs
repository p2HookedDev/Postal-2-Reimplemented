use super::*;
use crate::Value;
use crate::classes::Actor;
use p2_test_package::{PackageBuilder, PropertyType as Ty};

const UNROTATED: [Vector; 3] = [Vector::new(1.0, 0.0, 0.0), Vector::new(0.0, 1.0, 0.0), Vector::new(0.0, 0.0, 1.0)];

#[test]
fn matching_mesh_triangles_keep_the_line_and_box_materials_after_moving() {
    let model = Model {
        points: vec![[-2.0, -2.0, 0.0], [2.0, -2.0, 0.0], [0.0, 2.0, 0.0]],
        verts: (0..3).map(|point| p2_assets::Vert { point, side: None }).collect(),
        nodes: vec![p2_assets::BspNode {
            plane: [0.0, 0.0, 1.0, 0.0], node_flags: 0, vert_pool: 0, surface: 0, back: None, front: None,
            coplanar: None, collision_bound: None, render_bound: None, zones: [0; 2], num_vertices: 3,
            leaves: [-1; 2], section: None, first_vertex: 0, light_map: None,
        }],
        ..Model::default()
    };
    let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
    let mut vm = Vm::new(&loader);
    for (i, (simple_box, simple_line)) in [(true, false), (false, true), (true, true), (false, false)].into_iter().enumerate() {
        let mesh = p2_assets::StaticMesh {
            positions: model.points.clone(), collision_nodes: 1, collision_triangles: vec![[0, 1, 2]], collision_materials: vec![3],
            use_simple_box_collision: simple_box, use_simple_line_collision: simple_line, ..p2_assets::StaticMesh::default()
        };
        let primitive = vm.stub(&format!("Test.Mesh{i}"), crate::bones::STATIC_MESH);
        let actor = vm.stub(&format!("Test.Floor{i}"), "StaticMeshActor");
        let local = LocalShape::from_mesh(&mesh, Some(&model));
        vm.world.primitives.local.insert(primitive, Some(Arc::new(local)));
        for x in [0.0, 64.0] {
            let location = Vector::new(x, 0.0, 0.0);
            let at = Placement { location, rotation: Rotator::ZERO, scale: Vector::new(1.0, 1.0, 1.0), pre_pivot: Vector::ZERO };
            vm.fill_shape_at(actor, (primitive, false, at)).unwrap();
            let shape = vm.placed_shape(actor, &at).unwrap();
            let up = Vector::new(0.0, 0.0, 8.0);
            let (_, _, face) = p2_collision::mesh_line_check_at([&*shape.lines], location + up, location - up).unwrap();
            assert_eq!(shape.lines.slot(face), (!simple_line).then_some(3));
            let extent = Vector::new(0.5, 0.5, 0.5);
            let (hit, face) = p2_collision::mesh_box_check_at(&shape.boxes, location + up, location - up, extent).unwrap();
            assert_eq!(shape.boxes.slot(face), (!simple_box).then_some(3));
            assert_eq!(hit.normal, Vector::new(0.0, 0.0, 1.0));
            assert_eq!(hit.location, location + Vector::new(0.0, 0.0, 0.5));
            assert_eq!(Arc::ptr_eq(&shape.lines, &shape.boxes), simple_box == simple_line);
        }
    }
}

#[test]
fn encompasses_tests_the_actor_centre_against_the_current_brush() {
    let mut p = PackageBuilder::new("Fixture");
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let actor = p.class("Actor", None);
    p.property(actor, "Location", Ty::Struct(vector), 0);
    p.property(actor, "CollisionRadius", Ty::Float, 0);
    let volume = p.class("Volume", Some(actor));
    p.property(volume, "Brush", Ty::Object, 0);
    p.property(volume, "DrawScale", Ty::Float, 0);
    p.property(volume, "DrawScale3D", Ty::Struct(vector), 0);
    let dir = p.write_to_temp("volume-centre").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [volume, other] = ["Volume", "Actor"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    let inside = |vm: &mut Vm<Arc<p2_package::Loader>>, target| {
        vm.call_native("Encompasses", Some(volume), &mut [Value::Object(target)]).unwrap().unwrap()
    };
    assert_eq!(inside(&mut vm, Some(other)), Value::Bool(false));
    let brush = vm.stub("Fixture.Box", crate::bones::MODEL);
    let nodes = (0..6).map(|i| {
        let mut plane = [0.0, 0.0, 0.0, 1.0];
        plane[i / 2] = if i % 2 == 0 { 1.0 } else { -1.0 };
        p2_assets::BspNode {
            plane, node_flags: 0, vert_pool: 0, surface: 0, back: (i < 5).then_some(i + 1), front: None,
            coplanar: None, collision_bound: None, render_bound: None, zones: [0; 2], num_vertices: 4,
            leaves: [-1; 2], section: None, first_vertex: 0, light_map: None,
        }
    }).collect();
    let model = Model { root_outside: true, points: vec![[-1.0; 3], [1.0; 3]], nodes, ..Model::default() };
    vm.world.primitives.models.insert(brush, Some(Arc::new(model)));
    assert!(vm.store.set(volume, Actor::Brush, Value::Object(Some(brush))));
    assert!(vm.store.set(volume, Actor::DrawScale, Value::Float(2.0)));
    assert!(vm.store.set(volume, Actor::DrawScale3D, Value::Vector(Vector::new(2.0, 1.0, 1.0))));
    assert!(vm.store.set(volume, Actor::Location, Value::Vector(Vector::new(10.0, 0.0, 0.0))));
    assert!(vm.store.set(other, Actor::CollisionRadius, Value::Float(100.0)));
    assert_eq!(inside(&mut vm, None), Value::Bool(false));
    for (x, expected) in [(10.0, true), (14.1, false), (14.0, true), (6.0, true), (13.0, true)] {
        assert!(vm.store.set(other, Actor::Location, Value::Vector(Vector::new(x, 0.0, 0.0))));
        assert_eq!(inside(&mut vm, Some(other)), Value::Bool(expected), "x = {x}");
    }
    vm.call_native("SetDrawScale", Some(volume), &mut [Value::Float(1.0)]).unwrap();
    assert_eq!(inside(&mut vm, Some(other)), Value::Bool(false));
}

#[test]
fn cylinder_meets_box_takes_x_as_radius_and_z_as_height() {
    let at = Vector::new(0.0, 0.0, 0.0);
    let extent = Vector::new(10.0, 500.0, 20.0);
    assert!(cylinder_meets_box(at, 25.0, 40.0, Vector::new(34.0, 0.0, 59.0), extent));
    assert!(!cylinder_meets_box(at, 25.0, 40.0, Vector::new(35.0, 0.0, 0.0), extent));
    assert!(!cylinder_meets_box(at, 25.0, 40.0, Vector::new(0.0, 0.0, 60.0), extent));
    assert!(!cylinder_meets_box(at, 25.0, 40.0, Vector::new(0.0, 36.0, 0.0), extent));
}

#[test]
fn a_line_hits_the_fluid_plane_anywhere_on_the_grid_from_both_sides() {
    let bounds = fluid_box(Vector::new(100.0, 0.0, 50.0), [33.0, 33.0], 32.0, false);
    for (from, to) in [(60.0, 40.0), (40.0, 60.0)] {
        let hit = fluid_line_check(bounds, 50.0, Vector::new(600.0, 300.0, from), Vector::new(600.0, 300.0, to), Vector::ZERO).expect("a hit");
        assert_eq!((hit.time, hit.location, hit.normal), (0.5, Vector::new(600.0, 300.0, 50.0), Vector::new(0.0, 0.0, 1.0)));
    }
    assert!(fluid_line_check(bounds, 50.0, Vector::new(700.0, 0.0, 60.0), Vector::new(700.0, 0.0, 40.0), Vector::ZERO).is_none());
    assert!(fluid_line_check(bounds, 50.0, Vector::new(600.0, 0.0, 90.0), Vector::new(600.0, 0.0, 60.0), Vector::ZERO).is_none());
    assert!(fluid_line_check(bounds, 50.0, Vector::new(600.0, 0.0, 60.0), Vector::new(800.0, 0.0, 60.0), Vector::ZERO).is_none());
}

#[test]
fn a_box_sweep_hits_the_fluid_box_where_the_extent_first_reaches_it() {
    let bounds = fluid_box(Vector::ZERO, [11.0, 11.0], 10.0, false);
    let extent = Vector::new(10.0, 10.0, 10.0);
    let hit = fluid_line_check(bounds, 0.0, Vector::new(100.0, 0.0, 0.0), Vector::new(0.0, 0.0, 0.0), extent).expect("a hit");
    assert_eq!((hit.time, hit.normal), (0.4, Vector::new(1.0, 0.0, 0.0)));
    assert!(fluid_line_check(bounds, 0.0, Vector::new(100.0, 100.0, 0.0), Vector::new(70.0, 100.0, 0.0), extent).is_none());
}

#[test]
fn fluid_reach_covers_the_grid_corners() {
    let bounds = fluid_box(Vector::ZERO, [33.0, 41.0], 32.0, true);
    let corner = bounds[1][0].hypot(bounds[1][1]);
    assert!((fluid_reach(bounds) - corner).abs() < 1e-3);
    assert!(fluid_reach(bounds) > 500.0);
}

#[test]
fn fluid_box_spans_the_grid_and_five_units_of_height() {
    let at = Vector::new(100.0, 200.0, 300.0);
    let [min, max] = fluid_box(at, [11.0, 5.0], 20.0, false);
    assert_eq!((min, max), (Vector::new(0.0, 160.0, 295.0), Vector::new(200.0, 240.0, 305.0)));
    let [min, max] = fluid_box(at, [300.0, 5.0], 2.0, true);
    assert_eq!((min[0], max[0]), (-155.0, 355.0));
    assert!((max[1] - 200.0 - 4.0 * 0.866_025).abs() < 1e-3);
    let [min, max] = fluid_box(at, [0.0, 1.0], 20.0, false);
    assert_eq!((min[0], max[0], min[1], max[1]), (90.0, 110.0, 200.0, 200.0));
}

#[test]
fn boxes_meet_counts_touching_edges() {
    let bounds = [Vector::new(0.0, 0.0, 0.0), Vector::new(10.0, 10.0, 10.0)];
    let extent = Vector::new(2.0, 2.0, 2.0);
    assert!(boxes_meet(bounds, Vector::new(12.0, 5.0, 5.0), extent));
    assert!(boxes_meet(bounds, Vector::new(5.0, -2.0, 12.0), extent));
    assert!(!boxes_meet(bounds, Vector::new(12.5, 5.0, 5.0), extent));
    assert!(!boxes_meet(bounds, Vector::new(5.0, 5.0, -2.5), extent));
}

#[test]
fn local_extent_unrotated_unscaled_is_the_box() {
    let extent = Vector::new(10.0, 20.0, 30.0);
    assert_eq!(local_extent(extent, &UNROTATED, Vector::new(1.0, 1.0, 1.0)), extent);
}

#[test]
fn local_extent_follows_rotation_and_scale() {
    let axes = [Vector::new(0.0, 1.0, 0.0), Vector::new(-1.0, 0.0, 0.0), Vector::new(0.0, 0.0, 1.0)];
    let extent = Vector::new(10.0, 20.0, 30.0);
    assert_eq!(local_extent(extent, &axes, Vector::new(1.0, 1.0, 1.0)), Vector::new(20.0, 10.0, 30.0));
    assert_eq!(local_extent(extent, &UNROTATED, Vector::new(2.0, -4.0, 0.5)), Vector::new(5.0, 5.0, 60.0));
}
