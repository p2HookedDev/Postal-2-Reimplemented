use super::*;

#[test]
fn fans_face_along_the_node_plane() {
    let positions = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let mut triangles = [[0, 1, 2]];
    face_along(&positions, &mut triangles, [0.0, 0.0, 1.0].into());
    assert_eq!(triangles, [[0, 1, 2]]);
    face_along(&positions, &mut triangles, [0.0, 0.0, -1.0].into());
    assert_eq!(triangles, [[0, 2, 1]]);
}

#[test]
fn brush_corners_are_the_nodes_pool_points() {
    let node = |vert_pool: usize, num_vertices: u8| p2_assets::BspNode {
        plane: [0.0, 0.0, 1.0, 0.0],
        node_flags: 0,
        vert_pool,
        surface: 0,
        back: None,
        front: None,
        coplanar: None,
        collision_bound: None,
        render_bound: None,
        zones: [0; 2],
        num_vertices,
        leaves: [-1; 2],
        section: None,
        first_vertex: 0,
        light_map: None,
    };
    let vert = |point: usize| p2_assets::Vert { point, side: None };
    let model = Model {
        vectors: Vec::new(),
        points: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [9.0; 3], [0.0, 0.0, 1.0]],
        nodes: vec![node(0, 3), node(4, 2)],
        surfaces: Vec::new(),
        verts: vec![vert(0), vert(1), vert(2), vert(3), vert(4), vert(0), vert(7)],
        num_shared_sides: 0,
        zones: Vec::new(),
        polys: 0,
        bounds: Vec::new(),
        leaf_hulls: Vec::new(),
        leaves: Vec::new(),
        lights: Vec::new(),
        root_outside: false,
        linked: false,
        sections: Vec::new(),
        light_maps: Vec::new(),
        light_map_textures: Vec::new(),
    };
    let corners: Vec<[f32; 3]> = brush_corners(&model).collect();
    assert_eq!(corners, [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]]);
}

#[test]
fn zone_actors_list_each_zones_own_actor_by_number() {
    let mut package = p2_test_package::PackageBuilder::new("Fixture");
    package.class("Actor", None);
    let dir = package.write_to_temp("zone-actors-by-number").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    assert_eq!(vm.zone_actors().count(), 0);
    let zone = p2_assets::Zone { actor: 0, connectivity: [0; 4], last_render_time: 0.0 };
    let model = Model { zones: vec![zone; 3], ..Model::default() };
    vm.world.statics = Arc::new(StaticWorld::new(Some(model), vec![None, Some(7)], Some(1)));
    assert_eq!(vm.zone_actors().collect::<Vec<_>>(), [None, Some(ObjectId(7)), None]);
}

#[test]
fn the_camera_zone_uses_its_own_tag_or_the_level_tag_even_in_zone_zero() {
    use crate::{Value, classes::Actor};
    use p2_test_package::{PackageBuilder, PropertyType};

    let mut package = PackageBuilder::new("Rooms");
    let actor = package.class("Actor", None);
    for field in [Actor::Tag, Actor::ForcedVisibilityZoneTag] {
        package.property(actor, field.declared().name, PropertyType::Name, 0);
    }
    let dir = package.write_to_temp("forced-view-zones").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Rooms", "Actor").unwrap();
    let [panel, level, room] = std::array::from_fn(|_| vm.new_object(class, None));
    vm.set_level(level);
    let zone = p2_assets::Zone { actor: 0, connectivity: [0; 4], last_render_time: 0.0 };
    let model = Model { zones: vec![zone; 4], ..Model::default() };
    vm.world.statics = Arc::new(StaticWorld::new(Some(model), vec![None, Some(room.0), None, Some(room.0)], Some(level.0)));
    let [outside, inside, unused] = ["Street", "Hall", "Unused"].map(|tag| vm.intern(tag));
    assert!(vm.store.set(level, Actor::Tag, Value::Name(outside)));
    assert!(vm.store.set(room, Actor::Tag, Value::Name(inside)));
    assert_eq!(vm.forced_view_zones(panel), None);
    for (tag, expected) in [(outside, vec![0, 2]), (inside, vec![1, 3]), (unused, Vec::new())] {
        assert!(vm.store.set(panel, Actor::ForcedVisibilityZoneTag, Value::Name(tag)));
        assert_eq!(vm.forced_view_zones(panel), Some(expected));
    }
    assert!(vm.store.set(room, Actor::Tag, Value::Name(unused)));
    assert_eq!(vm.forced_view_zones(panel), Some(vec![1, 3]));
    assert!(vm.store.set(panel, Actor::ForcedVisibilityZoneTag, Value::Name(NameId::NONE)));
    assert_eq!(vm.forced_view_zones(panel), None);
}
