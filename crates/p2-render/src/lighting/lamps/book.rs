use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::math::{UVec3, Vec3, Vec4};
use bevy::render::render_resource::ShaderType;
use bevy::render::storage::ShaderBuffer;

use super::cells::{BOOK_WIDTH, DECAL_BIN_ROWS};
use super::sun_squares::ALL_SQUARES;
use crate::gpu::screen_pass::shader_bytes;

/// A binding must hold the shader's whole fixed part and one array element, the states' head with its sun squares
/// included; the fallback buffer is this size too.
pub(super) const SMALLEST_BUFFER: usize = 1024;
const DECAL_BIN_TEXELS: u64 = DECAL_BIN_ROWS as u64 * BOOK_WIDTH as u64;

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct BookHeader {
    pub grid_origin: Vec3,
    pub cell: f32,
    pub grid_sides: UVec3,
    pub lamp_count: u32,
    pub surfaces_start: u32,
    pub patches_start: u32,
    pub cells_start: u32,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct LampRecord {
    pub position: Vec3,
    pub radius: f32,
    pub color: Vec3,
    pub spot_axis: Vec3,
    pub spot_scale: f32,
    pub spot_offset: f32,
    pub source_size: f32,
    pub shadow_size: f32,
    pub shadow_reach: f32,
    pub shadow_owner: u32,
}

/// Fade and brightness stay two values, not their product: child cameras, the actor pulse and the marking floor use them apart.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct LampState {
    #[shader(align(16))]
    pub fade: f32,
    pub brightness: f32,
    /// The cube atlas tile's corner, x | y << 16, and its face side; a side of 0 where the lamp holds none.
    pub tile: u32,
    pub side: u32,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct StatesHead {
    pub eye: Vec4,
    pub light_scale: f32,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct SquareRecord {
    pub right: Vec3,
    pub middle_x: f32,
    pub up: Vec3,
    pub middle_y: f32,
    pub toward: Vec3,
    pub half_width: f32,
    pub height: f32,
    pub levels: u32,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct BookData {
    pub header: BookHeader,
    pub records: Vec<LampRecord>,
    pub zone_masks: Vec<[u32; 8]>,
    pub lists: Vec<u32>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct LampBuffers {
    pub book: Handle<ShaderBuffer>,
    pub lists: Handle<ShaderBuffer>,
    pub states: Handle<ShaderBuffer>,
    pub bins: Handle<ShaderBuffer>,
}

fn filled(label: &'static str, mut bytes: Vec<u8>) -> ShaderBuffer {
    bytes.resize(bytes.len().max(SMALLEST_BUFFER), 0);
    ShaderBuffer { label: label.into(), ..ShaderBuffer::new(bytes, RenderAssetUsages::RENDER_WORLD) }
}

/// The GPU zeroes a buffer made without data.
fn zeroed(label: &'static str, size: u64) -> ShaderBuffer {
    ShaderBuffer { label: label.into(), ..ShaderBuffer::with_size(size.max(SMALLEST_BUFFER as u64), RenderAssetUsages::RENDER_WORLD) }
}

#[derive(Default)]
pub(super) struct StatesData {
    pub squares: [SquareRecord; ALL_SQUARES],
    pub sun_served: bool,
    pub atlas_lamps: bool,
    pub sun_tiles: u32,
    /// The giant lamp's number and one; 0 where there is none.
    pub giants: u32,
    pub lamps: Vec<LampState>,
}

impl StatesData {
    pub(super) fn new(lamps: usize) -> Self {
        Self { lamps: vec![LampState { brightness: 1.0, ..LampState::default() }; lamps], ..Self::default() }
    }

    pub(super) fn take_sun(&mut self, squares: [SquareRecord; ALL_SQUARES], sun_served: bool, (sun_tiles, giants): (u32, u32)) -> bool {
        let now = (squares, sun_served, true, sun_tiles, giants);
        let changed = now != (self.squares, self.sun_served, self.atlas_lamps, self.sun_tiles, self.giants);
        (self.squares, self.sun_served, self.atlas_lamps, self.sun_tiles, self.giants) = now;
        changed
    }
}

pub(super) const STATES_HEAD_BYTES: u64 = 32;
pub(super) const LAMPS_AT: u64 = 51 * 16;

pub(super) fn squares_bytes(data: &StatesData) -> Vec<u8> {
    let mut bytes = shader_bytes(&data.squares);
    bytes.extend_from_slice(bytemuck::cast_slice(&[u32::from(data.sun_served), u32::from(data.atlas_lamps), data.sun_tiles, data.giants]));
    bytes
}

pub(super) fn states_bytes(head: &StatesHead, data: &StatesData) -> Vec<u8> {
    let mut bytes = shader_bytes(head);
    bytes.extend(squares_bytes(data));
    bytes.extend(shader_bytes(&data.lamps));
    bytes
}
impl LampBuffers {
    pub(super) fn of(data: &BookData, buffers: &mut Assets<ShaderBuffer>) -> Self {
        Self {
            book: buffers.add(filled("lamp book", [&shader_bytes(&data.header)[..], &shader_bytes(&data.records), bytemuck::cast_slice(&data.zone_masks)].concat())),
            lists: buffers.add(filled("lamp lists", bytemuck::cast_slice(&data.lists).to_vec())),
            states: buffers.add(filled("lamp states", states_bytes(&StatesHead::default(), &StatesData::new(data.records.len())))),
            bins: buffers.add(zeroed("decal bins", DECAL_BIN_TEXELS * Vec4::min_size().get())),
        }
    }
}

#[cfg(test)]
mod tests {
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
        let data = StatesData { sun_served: true, sun_tiles: 7, lamps: vec![LampState { fade: 2.0, ..LampState::default() }; 3], ..StatesData::default() };
        assert_eq!(StatesHead::min_size().get(), STATES_HEAD_BYTES);
        let head = StatesHead { eye: Vec4::ONE, light_scale: 3.0 };
        let bytes = states_bytes(&head, &data);
        assert_eq!(bytes[16..20], 3.0f32.to_le_bytes(), "the light size scale follows the eye");
        let served = 16 * shader_const(shader, "SERVED_QUAD") as usize;
        assert_eq!(bytes[served..served + 12], [1u32, 0, 7].map(u32::to_le_bytes).concat());
        assert_eq!(STATES_HEAD_BYTES as usize + squares_bytes(&data).len(), LAMPS_AT as usize, "the squares written alone end where the lamp states start");
        let lamp = |index: f64| 16 * (shader_const(shader, "LAMP_STATES_QUAD") + index * shader_const(shader, "STATE_QUADS")) as usize;
        assert_eq!(bytes[lamp(2.0)..lamp(2.0) + 4], 2.0f32.to_le_bytes());
        assert_eq!(bytes.len(), lamp(3.0));
    }

    #[test]
    fn the_sun_changes_the_states_only_when_it_moves_or_is_served() {
        let mut data = StatesData::default();
        let square = SquareRecord { half_width: 512.0, levels: 1, ..SquareRecord::default() };
        let mut squares = [SquareRecord::default(); ALL_SQUARES];
        assert!(data.take_sun(squares, false, (0, 0)), "the first take marks the atlas's lamps");
        assert!(data.atlas_lamps && !data.take_sun(squares, false, (0, 0)));
        squares[0] = square;
        assert_eq!([(true, 1), (true, 1), (false, 1)].map(|(served, tiles)| data.take_sun(squares, served, (tiles, 0))), [true, false, true]);
    }

    #[test]
    fn the_book_starts_its_records_after_the_header() {
        let header = shader_bytes(&BookHeader { lamp_count: 3, ..BookHeader::default() });
        assert_eq!(header.len(), 48);
        let records = shader_bytes(&vec![LampRecord { radius: 2.0, ..LampRecord::default() }; 2]);
        assert_eq!(records.len(), 2 * 80);
        assert_eq!(records[12..16], 2.0f32.to_le_bytes());
    }
}