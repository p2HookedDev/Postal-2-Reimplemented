use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::math::{UVec2, UVec3, UVec4, Vec3, Vec4};
use bevy::render::render_resource::ShaderType;
use bevy::render::storage::ShaderBuffer;

use super::cells::{BOOK_WIDTH, DECAL_BIN_ROWS};
use crate::gpu::screen_pass::shader_bytes;

/// A binding must hold the shader's whole fixed part and one array element; the fallback buffer is this size too.
pub(super) const SMALLEST_BUFFER: usize = 256;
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
    pub cached_ready: u32,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct LampRecord {
    pub position: Vec3,
    pub radius: f32,
    pub color: Vec3,
    pub tile: u32,
    pub spot_axis: Vec3,
    pub spot_scale: f32,
    pub spot_offset: f32,
    pub source_size: f32,
    #[serde(skip)]
    pub pages: UVec2,
    pub shadow_size: f32,
    /// How far the shadow's pages reach, and the lamp whose pages hold this lamp's shadow (itself, or the brightest
    /// lamp of its fixture).
    pub shadow_reach: f32,
    pub shadow_owner: u32,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct LampState {
    pub detail_low: UVec4,
    pub detail_high: UVec2,
    pub fade: f32,
    pub brightness: f32,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct BookData {
    pub header: BookHeader,
    pub records: Vec<LampRecord>,
    pub lists: Vec<u32>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct LampBuffers {
    pub book: Handle<ShaderBuffer>,
    pub lists: Handle<ShaderBuffer>,
    pub states: Handle<ShaderBuffer>,
    pub tiles: Handle<ShaderBuffer>,
    pub cells: Handle<ShaderBuffer>,
    pub bins: Handle<ShaderBuffer>,
}

fn filled(label: &'static str, mut bytes: Vec<u8>) -> ShaderBuffer {
    bytes.resize(bytes.len().max(SMALLEST_BUFFER), 0);
    ShaderBuffer { label: label.into(), ..ShaderBuffer::new(bytes, RenderAssetUsages::RENDER_WORLD) }
}

/// The GPU zeroes a buffer made without data.
fn zeroed(label: &'static str, size: u64) -> ShaderBuffer {
    ShaderBuffer { label: label.into(), ..ShaderBuffer::with_size(size, RenderAssetUsages::RENDER_WORLD) }
}

/// The states buffer: `eye`, `pool` and `plain`, one state a lamp, then each static pool slot's mover overlay slot + 1.
pub(super) fn states_bytes(head: &[Vec4; 3], lamps: &[LampState], overlay_of: &[u32]) -> Vec<u8> {
    [&shader_bytes(head)[..], &shader_bytes(lamps), bytemuck::cast_slice(overlay_of)].concat()
}

impl LampBuffers {
    pub(super) fn of(data: &BookData, static_slots: u32, buffers: &mut Assets<ShaderBuffer>) -> Self {
        let states = vec![LampState { brightness: 1.0, ..LampState::default() }; data.records.len()];
        Self {
            book: buffers.add(filled("lamp book", [shader_bytes(&data.header), shader_bytes(&data.records)].concat())),
            lists: buffers.add(filled("lamp lists", bytemuck::cast_slice(&data.lists).to_vec())),
            states: buffers.add(filled("lamp states", states_bytes(&[Vec4::ZERO; 3], &states, &vec![0; static_slots as usize]))),
            tiles: buffers.add(zeroed("mover tiles", SMALLEST_BUFFER as u64)),
            cells: buffers.add(zeroed("direction cells", SMALLEST_BUFFER as u64)),
            bins: buffers.add(zeroed("decal bins", DECAL_BIN_TEXELS * Vec4::min_size().get())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shader_layouts::shader_layout;
    use crate::gpu::shaders::shader_const;

    const FILE: &str = "lamp_book.wesl";

    #[test]
    fn rust_structs_match_the_shader_structs() {
        shader_layout!(BookHeader as "BookHeader" in FILE, { grid_origin, cell, grid_sides, lamp_count, surfaces_start, patches_start, cells_start, cached_ready });
        shader_layout!(LampRecord as "LampRecord" in FILE, { position, radius, color, tile, spot_axis, spot_scale, spot_offset, source_size, pages, shadow_size, shadow_reach, shadow_owner });
        shader_layout!(LampState as "LampState" in FILE, { detail_low, detail_high, fade, brightness });
    }

    #[test]
    fn the_shaders_quad_reads_step_by_the_structs_sizes() {
        let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_book.wesl"));
        let quads = |size: u64| (size / 16) as f64;
        assert_eq!(shader_const(shader, "BOOK_HEADER_QUADS"), quads(BookHeader::min_size().get()));
        assert_eq!(shader_const(shader, "RECORD_QUADS"), quads(LampRecord::min_size().get()));
        assert_eq!(shader_const(shader, "STATES_HEAD_QUADS"), quads(3 * Vec4::min_size().get()));
        assert_eq!(shader_const(shader, "STATE_QUADS"), quads(LampState::min_size().get()));
        let first = 16 * (shader_const(shader, "STATES_HEAD_QUADS") + 3.0 * shader_const(shader, "STATE_QUADS")) as usize;
        assert_eq!(states_bytes(&[Vec4::ONE; 3], &[LampState::default(); 3], &[5, 6])[first..], [5u32, 6].map(u32::to_le_bytes).concat());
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
