use super::*;
use super::super::sun_squares::SKY_SQUARE;
use crate::gpu::shader_layouts::shader_layout;
use crate::gpu::shaders::shader_const;

const FILE: &str = "lamp_book.wesl";

#[test]
fn rust_structs_match_the_shader_structs() {
    shader_layout!(BookHeader as "BookHeader" in FILE, { grid_origin, cell, grid_sides, lamp_count, surfaces_start, patches_start, cells_start });
    shader_layout!(LampRecord as "LampRecord" in FILE, { position, radius, color, spot_axis, spot_scale, spot_offset, source_size, shadow_size, shadow_reach, shadow_owner });
    shader_layout!(LampState as "LampState" in FILE, { fade, brightness, tile, side });
    shader_layout!(SquareRecord as "SunSquare" in FILE, { right, middle_x, up, middle_y, toward, half_width, height, levels });
}

#[test]
fn the_shaders_quad_reads_step_by_the_structs_sizes() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_book.wesl"));
    let quads = |size: u64| (size / 16) as f64;
    assert_eq!(shader_const(shader, "BOOK_HEADER_QUADS"), quads(BookHeader::min_size().get()));
    assert_eq!(shader_const(shader, "RECORD_QUADS"), quads(LampRecord::min_size().get()));
    assert_eq!(shader_const(shader, "ZONE_QUADS"), quads(size_of::<[u32; 8]>() as u64));
    assert_eq!(shader_const(shader, "SQUARES_QUAD"), quads(2 * Vec4::min_size().get()));
    assert_eq!(shader_const(shader, "SQUARE_QUADS"), quads(SquareRecord::min_size().get()));
    assert_eq!(shader_const(shader, "SKY_SQUARE") as usize, SKY_SQUARE);
    assert_eq!(shader_const(shader, "SERVED_QUAD"), quads(2 * Vec4::min_size().get() + ALL_SQUARES as u64 * SquareRecord::min_size().get()));
    assert_eq!(shader_const(shader, "LAMP_STATES_QUAD"), shader_const(shader, "SERVED_QUAD") + 1.0);
    assert_eq!(16 * shader_const(shader, "LAMP_STATES_QUAD") as u64, LAMPS_AT);
    assert_eq!(shader_const(shader, "STATE_QUADS"), quads(LampState::min_size().get()));
    assert_eq!(LampState::min_size().get(), 16);
    assert!(LAMPS_AT as usize + 16 <= SMALLEST_BUFFER, "a fallback binding holds the states' head and one lamp");
    let data = StatesData { sun_served: true, sun_tiles: 7, sun_movers: 5, lamps: vec![LampState { fade: 2.0, ..LampState::default() }; 3], ..StatesData::default() };
    assert_eq!(StatesHead::min_size().get(), STATES_HEAD_BYTES);
    let head = StatesHead { eye: Vec4::ONE, light_scale: 3.0 };
    let bytes = states_bytes(&head, &data);
    assert_eq!(bytes[16..20], 3.0f32.to_le_bytes(), "the light size scale follows the eye");
    let served = 16 * shader_const(shader, "SERVED_QUAD") as usize;
    assert_eq!(bytes[served..served + 16], [1u32, 7, 0, 5].map(u32::to_le_bytes).concat());
    assert_eq!(STATES_HEAD_BYTES as usize + squares_bytes(&data).len(), LAMPS_AT as usize, "the squares written alone end where the lamp states start");
    let lamp = |index: f64| 16 * (shader_const(shader, "LAMP_STATES_QUAD") + index * shader_const(shader, "STATE_QUADS")) as usize;
    assert_eq!(bytes[lamp(2.0)..lamp(2.0) + 4], 2.0f32.to_le_bytes());
    assert_eq!(bytes.len(), lamp(3.0));
}

#[test]
fn sun_states_track_square_and_mover_changes() {
    let mut data = StatesData::default();
    let square = SquareRecord { half_width: 512.0, levels: 1, ..SquareRecord::default() };
    let mut squares = [SquareRecord::default(); ALL_SQUARES];
    assert!(!data.take_sun(squares, false, (0, 0, 0)));
    squares[0] = square;
    assert_eq!([(true, 1), (true, 1), (false, 1)].map(|(served, tiles)| data.take_sun(squares, served, (tiles, 0, 0))), [true, false, true]);
    assert_eq!([0, 1, 1, 0].map(|mask| data.take_sun(squares, true, (1, 0, mask))), [true, true, false, true]);
}

#[test]
fn the_book_starts_its_records_after_the_header() {
    let header = shader_bytes(&BookHeader { lamp_count: 3, ..BookHeader::default() });
    assert_eq!(header.len(), 48);
    let records = shader_bytes(&vec![LampRecord { radius: 2.0, ..LampRecord::default() }; 2]);
    assert_eq!(records.len(), 2 * 80);
    assert_eq!(records[12..16], 2.0f32.to_le_bytes());
}
