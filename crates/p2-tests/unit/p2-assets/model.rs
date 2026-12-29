use super::*;

#[test]
fn unlit_section_has_no_light_map() {
    let atlas = LightMapTexture { light_maps: vec![0], format: 3, width: 4, height: 4, data: [Vec::new(), Vec::new()] };
    let map = LightMap { texture: 0, surface: 0, zone: 0, offset: [0; 2], size: [4; 2], world_to_light_map: [0.0; 16], base: [0.0; 3], axis_x: [0.0; 3], axis_y: [0.0; 3], bitmaps: Vec::new() };
    let polygon = ModelPolygon { node: 0, surface: 0, material: 0, poly_flags: 0, normal: [0.0; 3], positions: vec![[0.0; 3]], uvs: vec![[0.0; 2]] };
    let node = BspNode {
        plane: [0.0; 4],
        node_flags: 0,
        vert_pool: 0,
        surface: 0,
        back: None,
        front: None,
        coplanar: None,
        collision_bound: None,
        render_bound: None,
        zones: [0; 2],
        num_vertices: 0,
        leaves: [0; 2],
        section: Some(0),
        first_vertex: 0,
        light_map: Some(0),
    };
    let model = |poly_flags| {
        let section = BspSection { vertices: Vec::new(), material: 0, num_nodes: 0, poly_flags, light_map_texture: 0 };
        Model { nodes: vec![node], sections: vec![section], light_maps: vec![map.clone()], light_map_textures: vec![atlas.clone()], ..Model::default() }
    };
    assert!(model(0).light_map_uvs(&polygon).is_some());
    assert!(model(poly_flags::UNLIT).light_map_uvs(&polygon).is_none());
}

#[test]
fn negative_vertex_pool_slots_read_as_out_of_range() {
    let mut r = Reader::new(&[0x81, 0x81, 0x85, 0x82, 0x03, 0x02]);
    let read = |r: &mut Reader| read_vert(r).map(|v| (v.point, v.side)).unwrap();
    assert_eq!(read(&mut r), (usize::MAX, None));
    assert_eq!(read(&mut r), (usize::MAX, Some(usize::MAX)));
    assert_eq!(read(&mut r), (3, Some(2)));
    assert!(r.at_end());
}

#[test]
fn fan() {
    assert_eq!(fan_triangles(4).collect::<Vec<_>>(), [[0, 1, 2], [0, 2, 3]]);
    assert_eq!(fan_triangles(2).count(), 0);
    assert_eq!(fan_triangles(0).count(), 0);
}

#[test]
fn zone_sets_keep_every_zone_bit() {
    let mut data = 32i32.to_le_bytes().to_vec();
    data.extend([0xff; 32]);
    data[4 + 9] = 0x02;
    let mut r = Reader::new(&data);
    let set = zone_set(&mut r, 2).unwrap();
    assert!(r.at_end());
    assert_eq!(set, [u64::MAX, 0xffff_ffff_ffff_02ff, u64::MAX, u64::MAX]);
    let mut r = Reader::new(&[1, 0, 0, 0, 0, 0, 0, 0x80]);
    assert_eq!(zone_set(&mut r, 0).unwrap(), [1 | 1 << 63, 0, 0, 0]);
    assert!(r.at_end());
}
