use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::math::{UVec3, Vec3, Vec4};
use bevy::render::render_resource::ShaderType;
use bevy::render::storage::ShaderBuffer;

use super::cells::{BOOK_WIDTH, DECAL_BIN_ROWS};
use super::sun_squares::ALL_SQUARES;
use crate::gpu::screen_pass::shader_bytes;

pub(super) const SMALLEST_BUFFER: usize = 1024;
const DECAL_BIN_TEXELS: u64 = DECAL_BIN_ROWS as u64 * BOOK_WIDTH as u64;

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct BookHeader {
    pub(crate) grid_origin: Vec3,
    pub(crate) cell: f32,
    pub(crate) grid_sides: UVec3,
    pub(crate) lamp_count: u32,
    pub(crate) surfaces_start: u32,
    pub(crate) patches_start: u32,
    pub(crate) cells_start: u32,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct LampRecord {
    pub(crate) position: Vec3,
    pub(crate) radius: f32,
    pub(crate) color: Vec3,
    pub(crate) spot_axis: Vec3,
    pub(crate) spot_scale: f32,
    pub(crate) spot_offset: f32,
    pub(crate) source_size: f32,
    pub(crate) shadow_size: f32,
    pub(crate) shadow_reach: f32,
    pub(crate) shadow_owner: u32,
}

/// Fade and brightness stay two values, not their product: child cameras, the actor pulse and the marking floor use them apart.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct LampState {
    #[shader(align(16))]
    pub(crate) fade: f32,
    pub(crate) brightness: f32,
    pub(crate) tile: u32,
    pub(crate) side: u32,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct StatesHead {
    pub(crate) eye: Vec4,
    pub(crate) light_scale: f32,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct SquareRecord {
    pub(crate) right: Vec3,
    pub(crate) middle_x: f32,
    pub(crate) up: Vec3,
    pub(crate) middle_y: f32,
    pub(crate) toward: Vec3,
    pub(crate) half_width: f32,
    pub(crate) height: f32,
    pub(crate) levels: u32,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct BookData {
    pub(crate) header: BookHeader,
    pub(crate) records: Vec<LampRecord>,
    pub(crate) zone_masks: Vec<[u32; 8]>,
    pub(crate) lists: Vec<u32>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct LampBuffers {
    pub(crate) book: Handle<ShaderBuffer>,
    pub(crate) lists: Handle<ShaderBuffer>,
    pub(crate) states: Handle<ShaderBuffer>,
    pub(crate) bins: Handle<ShaderBuffer>,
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
    pub(crate) squares: [SquareRecord; ALL_SQUARES],
    pub(crate) sun_served: bool,
    pub(crate) sun_tiles: u32,
    pub(crate) giants: u32,
    pub(crate) sun_movers: u32,
    pub(crate) lamps: Vec<LampState>,
}

impl StatesData {
    pub(super) fn new(lamps: usize) -> Self {
        Self { lamps: vec![LampState { brightness: 1.0, ..LampState::default() }; lamps], ..Self::default() }
    }

    pub(super) fn take_sun(&mut self, squares: [SquareRecord; ALL_SQUARES], sun_served: bool, (sun_tiles, giants, sun_movers): (u32, u32, u32)) -> bool {
        let now = (squares, sun_served, sun_tiles, giants, sun_movers);
        let changed = now != (self.squares, self.sun_served, self.sun_tiles, self.giants, self.sun_movers);
        (self.squares, self.sun_served, self.sun_tiles, self.giants, self.sun_movers) = now;
        changed
    }
}

pub(super) const STATES_HEAD_BYTES: u64 = 32;
pub(super) const LAMPS_AT: u64 = 51 * 16;

pub(super) fn squares_bytes(data: &StatesData) -> Vec<u8> {
    let mut bytes = shader_bytes(&data.squares);
    bytes.extend_from_slice(bytemuck::cast_slice(&[u32::from(data.sun_served), data.sun_tiles, data.giants, data.sun_movers]));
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
#[path = "../../../../p2-tests/unit/p2-render/lighting/lamps/book.rs"]
mod tests;
