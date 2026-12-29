use super::*;
use crate::tests::{at, test_terrain};
use p2_math::Rotator;

#[test]
fn near_segment_once_each_ascending() {
    let mut grid = ShapeGrid { wide: vec![4], count: 6, ..ShapeGrid::default() };
    for (cell, shapes) in [((0, 0), vec![1, 2]), ((1, 0), vec![2, 3, 4]), ((40, 40), vec![5])] {
        grid.cells.insert(cell, shapes);
    }
    let other = ShapeGrid { wide: vec![2, 0, 1], count: 3, ..ShapeGrid::default() };
    let mut scratch = NearScratch::default();
    let (start, end) = (Vector::new(10.0, 10.0, 0.0), Vector::new(600.0, 10.0, 0.0));
    for _ in 0..3 {
        grid.near_segment(start, end, 0.0, &mut scratch);
        assert_eq!(scratch.found, [1, 2, 3, 4]);
        other.near_segment(start, end, 0.0, &mut scratch);
        assert_eq!(scratch.found, [0, 1, 2]);
    }
    scratch.query = u32::MAX;
    grid.near_segment(start, end, 0.0, &mut scratch);
    assert_eq!(scratch.found, [1, 2, 3, 4]);
}

#[test]
fn a_terrain_collides_only_in_its_own_zone_and_when_that_zone_holds_terrain() {
    let (above, below) = (at(2.5, 1.5, 400.0), at(2.5, 1.5, -400.0));
    let struck = |zone_owners: Vec<Option<u32>>, holds: bool| {
        let world = StaticWorld::new(None, zone_owners, Some(1)).with_terrains([(test_terrain(), 9)], |zone| holds && zone == 7);
        world.trace(above, below, Vector::ZERO, |_| true).map(|(struck, ..)| struck)
    };
    assert_eq!(struck(vec![Some(7)], true), Some(Struck::Actor(9)));
    assert_eq!(struck(vec![Some(7)], false), None);
    assert_eq!(struck(Vec::new(), true), None);
}

fn slab(x: f32, y: f32, z: f32) -> Arc<MeshCollision> {
    Arc::new(MeshCollision::placed([[[x - 50.0, y - 50.0, z], [x + 50.0, y - 50.0, z], [x, y + 50.0, z]]], Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO))
}

#[test]
fn lines_see_only_the_line_shapes_and_boxes_only_the_box_shapes() {
    let line = StaticShape { shape: slab(0.0, 0.0, -5.0), primitive: Primitive::StaticMesh, owner: 3 };
    let boxed = StaticShape { shape: slab(0.0, 0.0, 5.0), primitive: Primitive::StaticMesh, owner: 4 };
    let world = StaticWorld::new(None, Vec::new(), None).with_shapes(vec![line], vec![boxed]);
    let (from, to) = (Vector::new(0.0, 0.0, 20.0), Vector::new(0.0, 0.0, -20.0));
    let (struck, hit, _) = world.trace(from, to, Vector::ZERO, |_| true).expect("the line shape");
    assert!(struck == Struck::Actor(3) && hit.location.z < 0.0, "{struck:?} {hit:?}");
    let (struck, hit, _) = world.trace(from, to, Vector::new(1.0, 1.0, 1.0), |_| true).expect("the box shape");
    assert!(struck == Struck::Actor(4) && hit.location.z > 0.0, "{struck:?} {hit:?}");
    assert_eq!(world.box_owners().collect::<Vec<_>>(), [4]);
    assert_eq!(world.line_owners().collect::<Vec<_>>(), [3]);
    assert!(world.trace(from, to, Vector::ZERO, |owner| owner != 3).is_none());
}

#[test]
fn a_cached_line_takes_the_earliest_face_after_each_primitive_pulls_back() {
    let shape = |&(z, primitive, owner): &(f32, Primitive, u32)| {
        let face = |z: f32| [[-50.0, -50.0, z], [50.0, -50.0, z], [0.0, 50.0, z]];
        let mesh = MeshCollision::placed([face(z - 20.0), face(z)], Vector::ZERO, Rotator::ZERO, Vector::new(1.0, 1.0, 1.0), Vector::ZERO);
        StaticShape { shape: Arc::new(mesh.with_slots(vec![99, owner + 10])), primitive, owner }
    };
    let contact = |half: f32, faces: [(f32, Primitive, u32); 2], skipped: u32| {
        let world = StaticWorld::new(None, Vec::new(), None).with_shapes(faces.iter().map(shape).collect(), Vec::new());
        let (from, to) = (Vector::new(0.0, 0.0, half), Vector::new(0.0, 0.0, -half));
        let (owner, hit, surface) = world.mesh_contact(from, to, Vector::ZERO, |owner| owner != skipped).expect("a face");
        let overlay = LineOverlay::new([skipped].into_iter().collect(), Vec::new(), FxHashMap::default());
        assert_eq!(world.line_now(from, to, &overlay, None), Some(hit));
        assert_eq!(hit.normal, Vector::new(0.0, 0.0, 1.0));
        (owner, surface, hit.location.z)
    };
    let struck = |owner: u32, z: f32| (owner, Some(HitSurface::Mesh(owner + 10)), z);
    let (brush, mesh) = ((0.25, Primitive::Brush, 3), (0.0, Primitive::StaticMesh, 4));
    for faces in [[brush, mesh], [mesh, brush]] {
        assert_eq!(contact(64.0, faces, 0), struck(4, 1.0));
        assert_eq!(contact(64.0, faces, 4), struck(3, 0.75));
        assert_eq!(contact(64.0, faces, 3), struck(4, 1.0));
    }
    let level = (0.5, Primitive::Brush, 3);
    assert_eq!(contact(64.0, [level, mesh], 0), struck(3, 1.0));
    assert_eq!(contact(64.0, [mesh, level], 0), struck(4, 1.0));
    let touching = [(63.5, Primitive::StaticMesh, 5), (63.75, Primitive::StaticMesh, 6)];
    assert_eq!(contact(64.0, touching, 0), struck(5, 64.0));
    let (close, far) = ((0.1, Primitive::StaticMesh, 4), (0.0, Primitive::Brush, 3));
    for faces in [[close, far], [far, close]] {
        assert_eq!(contact(1.0, faces, 0), struck(3, 0.5));
    }
    let (behind, ahead) = ((0.0, Primitive::Brush, 3), (1e-7, Primitive::StaticMesh, 4));
    for faces in [[behind, ahead], [ahead, behind]] {
        assert_eq!(contact(2.5e-7, faces, 0).0, 4);
    }
    let world = StaticWorld::new(None, Vec::new(), None).with_shapes([brush, mesh].iter().map(shape).collect(), Vec::new());
    let (above, asked) = (Vector::new(0.0, 0.0, 64.0), Cell::new(0));
    let keep = |_| {
        asked.set(asked.get() + 1);
        true
    };
    assert!(world.mesh_contact(above, -above, Vector::ZERO, keep).is_some());
    assert_eq!(asked.get(), 2);
    assert!(world.mesh_contact(above, above, Vector::ZERO, |_| true).is_none());
}

#[test]
fn the_particle_line_follows_the_overlay_and_pulls_back_from_a_brush_half_a_unit() {
    let brush = StaticShape { shape: slab(0.0, 0.0, -5.0), primitive: Primitive::Brush, owner: 3 };
    let post = StaticCylinder { owner: 6, location: Vector::new(0.0, 0.0, -30.0), radius: 10.0, height: 5.0 };
    let world = StaticWorld::new(None, Vec::new(), None).with_shapes(vec![brush], Vec::new()).with_cylinders(vec![post]);
    let (from, to) = (Vector::new(0.0, 0.0, 20.0), Vector::new(0.0, 0.0, -60.0));
    let z = |overlay: &LineOverlay, source: Option<&LineSource>| world.line_now(from, to, overlay, source).map(|hit| hit.location.z);
    assert!(z(&LineOverlay::default(), None).is_some_and(|z| (z + 4.5).abs() < 1e-3));
    let off = |owners: &[u32]| owners.iter().copied().collect::<FxHashSet<u32>>();
    assert!(z(&LineOverlay::new(off(&[3]), Vec::new(), FxHashMap::default()), None).is_some_and(|z| (-25.5..-24.5).contains(&z)));
    let urn = LineShape::Mesh(StaticShape { shape: slab(0.0, 0.0, -40.0), primitive: Primitive::StaticMesh, owner: 8 });
    let overlay = LineOverlay::new(off(&[3, 6]), vec![urn], FxHashMap::default());
    assert!(z(&overlay, None).is_some_and(|z| (z + 39.0).abs() < 1e-3));
    assert_eq!(z(&overlay, Some(&LineSource { owners: vec![8], ..LineSource::default() })), None);
}

#[test]
fn the_particle_line_skips_its_owners_but_never_reaches_past_the_level() {
    let (above, below) = (at(2.5, 1.5, 400.0), at(2.5, 1.5, -400.0));
    let world = StaticWorld::new(None, vec![Some(7)], Some(1)).with_terrains([(test_terrain(), 9)], |zone| zone == 7);
    let shape = |z: f32| LineShape::Mesh(StaticShape { shape: slab(above.x, above.y, z), primitive: Primitive::StaticMesh, owner: 5 });
    let underground = LineOverlay::new(FxHashSet::default(), vec![shape(below.z + 10.0)], FxHashMap::default());
    let ground = world.line_now(above, below, &underground, None).expect("the terrain");
    assert_eq!(world.line_now(above, below, &underground, Some(&LineSource { owners: vec![9], ..LineSource::default() })), None);
    let overhead = LineOverlay::new(FxHashSet::default(), vec![shape(above.z - 10.0)], FxHashMap::default());
    assert!(world.line_now(above, below, &overhead, None).is_some_and(|hit| hit.time < ground.time));
    assert_eq!(world.line_now(above, below, &overhead, Some(&LineSource { level_only: true, ..LineSource::default() })), Some(ground));
}
