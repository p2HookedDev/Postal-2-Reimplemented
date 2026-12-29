use super::*;

#[test]
fn the_band_plans_rows_largest_first_and_fills_the_rest_with_the_smallest() {
    let shelves = Shelves::new(16384, 2048, 14336, 2048);
    let count = |side: u32| shelves.shelves.iter().filter(|shelf| shelf.side == side).map(|shelf| shelf.held.len()).sum::<usize>();
    assert_eq!([2048, 1024, 512, 256, 128].map(count), [2, 10, 30, 84, 168]);
    let capped = Shelves::new(16384, 2048, 14336, 1024);
    let capped_count = |side: u32| capped.shelves.iter().filter(|shelf| shelf.side == side).map(|shelf| shelf.held.len()).sum::<usize>();
    assert_eq!([1024, 512, 256, 128].map(capped_count), [15, 40, 126, 168]);
    assert!(shelves.shelves.iter().all(|shelf| shelf.top >= 2048 && shelf.top + 2 * shelf.side <= 2048 + 14336));
    let low = Shelves::new(16384, 0, 2048, 2048);
    assert_eq!(low.shelves.iter().map(|shelf| shelf.side).max(), Some(256), "too low a band drops the largest rows first");
}

#[test]
fn a_lamp_wants_its_screen_diameter_rounded_up_to_a_power_of_two() {
    assert_eq!(wanted_side(10.0, 2048), SMALLEST_SIDE);
    assert_eq!(wanted_side(200.0, 2048), 512);
    assert_eq!(wanted_side(5000.0, 1024), 1024, "no more than Shadow quality's top");
}

#[test]
fn a_lamp_moves_up_at_once_and_down_only_when_held_and_well_under() {
    assert_eq!(held_side(256, 300.0, 2048, 0), 1024);
    assert_eq!(held_side(1024, 240.0, 2048, 100), 1024, "under the side, not under 0.7 of half of it");
    assert_eq!(held_side(1024, 150.0, 2048, 5), 1024, "not held long enough");
    assert_eq!(held_side(1024, 150.0, 2048, HOLD_FRAMES), 512);
    assert_eq!(held_side(0, 10.0, 2048, 0), SMALLEST_SIDE);
    assert_eq!(held_side(2048, 5000.0, 1024, 0), 1024, "a lower quality top takes effect");
}

#[test]
fn of_the_spheres_around_the_eye_the_nearer_ranks_first_and_a_far_one_shrinks_with_distance() {
    let size = |at: f32| screen_radius(Vec3::ZERO, Vec3::X * at, 50.0, 1.0, 1000.0, 1.0);
    assert!(size(10.0) > size(40.0) && size(40.0) >= 500.0, "{} {}", size(10.0), size(40.0));
    assert!((size(1000.0) - 25.0).abs() < 0.1, "{}", size(1000.0));
}

#[test]
fn a_sphere_behind_the_eye_or_off_to_the_side_is_out_of_view_and_one_around_it_is_in() {
    let clip_from_world = bevy::camera::CameraProjection::get_clip_from_view(&bevy::camera::PerspectiveProjection { fov: 1.0, aspect_ratio: 1.0, near: 1.0, ..Default::default() });
    assert!(sphere_in_view(clip_from_world, Vec3::new(0.0, 0.0, -100.0), 10.0));
    assert!(!sphere_in_view(clip_from_world, Vec3::new(0.0, 0.0, 100.0), 10.0));
    assert!(!sphere_in_view(clip_from_world, Vec3::new(500.0, 0.0, -100.0), 10.0));
    assert!(sphere_in_view(clip_from_world, Vec3::new(0.0, 0.0, 30.0), 50.0));
}

#[test]
fn a_mover_near_the_eye_asks_its_lamp_for_a_texel_a_pixel_wide() {
    let (lamp, mover) = (Vec3::new(0.0, 300.0, 0.0), Vec3::new(0.0, 0.0, 200.0));
    let side = 2.0 * mover_radius(Vec3::ZERO, lamp, mover, 1.0, 1000.0, 1.0);
    let (texel, pixel) = (2.0 * lamp.distance(mover) / side, 2.0 * 200.0 / 1000.0);
    assert!((texel - pixel).abs() < 1e-3, "{texel} against {pixel}");
}

#[test]
fn blocks_share_a_row_by_side_and_a_freed_block_is_reused() {
    let mut shelves = Shelves::new(1536, 0, 1536, 256);
    let a = shelves.place(1, 256).unwrap();
    let b = shelves.place(2, 256).unwrap();
    assert_eq!((a.corner, b.corner), (UVec2::ZERO, UVec2::new(768, 0)));
    let c = shelves.place(3, 128).unwrap();
    assert_eq!(c.corner, UVec2::new(0, 512), "the 128 rows below the 256 row");
    shelves.free(a);
    assert_eq!(shelves.place(4, 256).unwrap().corner, UVec2::ZERO);
    assert_eq!(a.face(4), UVec2::new(256, 256));
}

#[test]
fn a_lamp_without_room_takes_a_smaller_side_and_kept_lamps_stay_put() {
    let mut shelves = Shelves::new(1536, 100, 2560, 512);
    let mut held = Vec::new();
    let placed = place_all(&mut shelves, &mut held, &[(1, 512), (2, 512)]);
    assert_eq!(placed.iter().map(|(lamp, tile)| (*lamp, tile.side)).collect::<Vec<_>>(), [(1, 512), (2, 256)]);
    let again = place_all(&mut shelves, &mut held, &[(1, 512), (2, 512)]);
    assert!(again.is_empty(), "no room to grow: lamp 2 keeps its 256 block, nothing to draw");
    assert_eq!(held.iter().map(|(lamp, tile)| (*lamp, tile.side)).collect::<Vec<_>>(), [(1, 512), (2, 256)]);
    let shrunk = place_all(&mut shelves, &mut held, &[(1, 256), (2, 256)]);
    assert_eq!(shrunk.iter().map(|(lamp, _)| *lamp).collect::<Vec<_>>(), [1], "only the lamp whose side changed");
}
