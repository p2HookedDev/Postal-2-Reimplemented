use super::*;
use super::buffers::world_center_half;
use super::cull::view_planes;
use bevy::asset::RenderAssetUsages;
use bevy::camera::CameraProjection;

fn strip(x_starts: &[f32]) -> Mesh {
    let positions: Vec<[f32; 3]> = x_starts.iter().flat_map(|&x| [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]]).collect();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh
}

#[test]
fn triangles_gather_by_cell_and_every_chunk_keeps_its_box() {
    let mut mesh = strip(&[0.0, 5000.0, 10.0]);
    let chunks = chunks_of(&mut mesh).unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks.iter().map(|chunk| chunk.index_count).sum::<u32>(), 9);
    assert_eq!(chunks[0].first_index, 0);
    assert_eq!(chunks[0].index_count, 6);
    assert_eq!(chunks[0].center.x, 5.5);
    assert_eq!(chunks[1].center.x, 5000.5);
    let indices: Vec<usize> = mesh.indices().unwrap().iter().collect();
    assert_eq!(indices, [0, 1, 2, 6, 7, 8, 3, 4, 5]);
}

#[test]
fn a_box_follows_rotation_and_scale() {
    let chunk = Chunk { first_index: 0, index_count: 3, center: Vec3::X, half: Vec3::new(1.0, 2.0, 3.0) };
    let turned = Affine3A::from_scale_rotation_translation(Vec3::splat(2.0), bevy::math::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), Vec3::Z);
    let (center, half) = world_center_half(&turned, &chunk);
    assert!(center.abs_diff_eq(Vec3::new(0.0, 2.0, 1.0), 1e-5));
    assert!(half.abs_diff_eq(Vec3::new(4.0, 2.0, 6.0), 1e-5));
}

#[test]
fn planes_keep_what_the_camera_sees_and_drop_what_is_behind_it() {
    let clip = bevy::camera::PerspectiveProjection { near: 1.0, ..Default::default() }.get_clip_from_view();
    let planes = view_planes(clip);
    let seen = |point: Vec3| planes.iter().all(|plane| plane.truncate().dot(point) + plane.w >= 0.0);
    assert!(seen(Vec3::new(0.0, 0.0, -100.0)));
    assert!(seen(Vec3::new(0.0, 0.0, -100_000.0)));
    assert!(!seen(Vec3::new(0.0, 0.0, 100.0)));
    assert!(!seen(Vec3::new(1000.0, 0.0, -100.0)));
}

#[test]
fn zone_volumes_lay_out_by_zone_and_move_to_world_space() {
    let plane = Plane::from([0.0, 0.0, 1.0, 10.0]);
    let origin = Vec3::new(5.0, 7.0, 9.0);
    let mut volumes = vec![Vec::new(); 2];
    volumes[1].push(0..1);
    let occluders = vec![std::iter::once(0..2).collect()];
    let mut out = WorldZoneVolumes::default();
    out.fill_sets(&[plane, plane], &volumes, &occluders, origin);
    let first = ZONE_COUNT as u32;
    assert_eq!(out.sets[0], [first, 0, first, 1]);
    assert_eq!(out.sets[1], [first + 1, 1, first + 2, 0]);
    assert_eq!(out.sets[ZONE_COUNT], [0, 2, 0, 0]);
    assert_eq!(out.sets[ZONE_COUNT + 1], [0, 1, 0, 0]);
    let inside = |walk: Vec3| out.planes[0].truncate().dot(Vec3::from(p2_bevy_assets::to_bevy(walk)) + origin) + out.planes[0].w;
    assert_eq!(inside(Vec3::new(3.0, 4.0, 10.0)), 0.0);
    assert!(inside(Vec3::new(0.0, 0.0, 11.0)) > 0.0);
    assert!(inside(Vec3::new(0.0, 0.0, 9.0)) < 0.0);
    let mut reused = WorldZoneVolumes { sets: vec![[7; 4]; 300], planes: vec![Vec4::ONE; 3] };
    reused.fill(&VisibleZones::default(), origin);
    assert!(reused == WorldZoneVolumes::default());
    reused.fill_sets(&[plane, plane], &volumes, &occluders, origin);
    assert!(reused == out);
}

#[test]
fn zone_volumes_over_the_caps_are_left_out() {
    let planes = vec![Plane::from([1.0, 0.0, 0.0, 0.0]); MAX_ZONE_PLANES + 1];
    let mut out = WorldZoneVolumes::default();
    out.fill_sets(&planes, &[std::iter::once(0..1).collect()], &[], Vec3::ZERO);
    assert!(out.sets.is_empty());
    let sets = vec![vec![0..1; MAX_ZONE_SETS]];
    out.fill_sets(&planes[..1], &sets, &[], Vec3::ZERO);
    assert!(out.sets.is_empty());
}
