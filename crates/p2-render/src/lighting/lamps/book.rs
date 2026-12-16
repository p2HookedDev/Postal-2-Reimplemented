use std::mem;

use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::math::{UVec2, UVec3, Vec3, Vec4};
use bevy::render::render_resource::ShaderType;
use bevy::render::storage::{ShaderBuffer, ShaderBufferData};

use super::cells::{BOOK_WIDTH, DECAL_BIN_ROWS};
use super::lamp_screen::screen_bytes;
use super::page_pool::PoolState;
use super::pages::SUN_SQUARES;
use crate::gpu::screen_pass::shader_bytes;

/// A binding must hold the shader's whole fixed part and one array element, the states' head with its sun squares
/// included; the fallback buffer is this size too.
pub(super) const SMALLEST_BUFFER: usize = 512;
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
    #[serde(skip)]
    pub pages: UVec2,
    pub shadow_size: f32,
    /// How far the shadow's pages reach, and the lamp whose pages hold this lamp's shadow (itself, or the brightest
    /// lamp of its fixture).
    pub shadow_reach: f32,
    pub shadow_owner: u32,
}

/// Fade and brightness stay two values, not their product: child cameras, the actor pulse and the marking floor use them apart.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct LampState {
    #[shader(align(16))]
    pub fade: f32,
    pub brightness: f32,
}

/// `footprint`: world units a page texel may span at one unit from the eye, set as the states are written; `band` 1
/// where a page pick led by the pixel blends toward the next mip; `on` 1 when the pool is on.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PoolParams {
    pub footprint: f32,
    pub light_scale: f32,
    pub band: f32,
    pub on: f32,
}

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct StatesHead {
    pub eye: Vec4,
    pub pool: PoolParams,
}

/// A sun square in the states head, as `Square` places it; 0 levels where unused.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct SquareRecord {
    pub right: Vec3,
    pub middle_x: f32,
    pub up: Vec3,
    pub middle_y: f32,
    pub toward: Vec3,
    pub half_width: f32,
    pub height: f32,
    pub first: u32,
    pub levels: u32,
    pub finest: u32,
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
    pub screen_tiles: Handle<ShaderBuffer>,
    pub screen_blocks: Handle<ShaderBuffer>,
    pub bins: Handle<ShaderBuffer>,
}

fn filled(label: &'static str, mut bytes: Vec<u8>) -> ShaderBuffer {
    bytes.resize(bytes.len().max(SMALLEST_BUFFER), 0);
    ShaderBuffer { label: label.into(), ..ShaderBuffer::new(bytes, RenderAssetUsages::RENDER_WORLD) }
}

/// `buffer` grown to `size` bytes past its data, which the GPU zeroes rather than the CPU sending them.
fn longer(mut buffer: ShaderBuffer, size: u64) -> ShaderBuffer {
    if let ShaderBufferData::Initialized { buffer_size, .. } = &mut buffer.data {
        *buffer_size = (*buffer_size).max(size);
    }
    buffer
}

/// The GPU zeroes a buffer made without data.
fn zeroed(label: &'static str, size: u64) -> ShaderBuffer {
    ShaderBuffer { label: label.into(), ..ShaderBuffer::with_size(size.max(SMALLEST_BUFFER as u64), RenderAssetUsages::RENDER_WORLD) }
}

/// The lamp screen's tile records and runs for a view of `size` pixels.
pub(super) fn screen_buffers(size: UVec2, buffers: &mut Assets<ShaderBuffer>) -> [Handle<ShaderBuffer>; 2] {
    let [tiles, runs] = screen_bytes(size);
    [buffers.add(zeroed("lamp screen tiles", tiles)), buffers.add(zeroed("lamp screen blocks", runs))]
}

/// The states buffer past `eye` and `pool`: the sun squares, whether the pool serves the sun (it does while the sun casts
/// shadows), each static pool slot's mover overlay slot + 1, then one state a lamp.
#[derive(Default)]
pub(super) struct StatesData {
    pub squares: [SquareRecord; SUN_SQUARES],
    pub sun_served: bool,
    pub lamps: Vec<LampState>,
    pub overlay_of: Vec<u32>,
    /// The (static slot, overlay slot + 1) pairs `overlay_of` holds, by static slot.
    overlaid: Vec<(u32, u32)>,
    /// The static slots whose overlay slot may have changed since `overlay_of` was last written, unless `resized`.
    touched: Vec<u32>,
    resized: bool,
}

impl StatesData {
    pub(super) fn new(lamps: usize) -> Self {
        Self { lamps: vec![LampState { brightness: 1.0, ..LampState::default() }; lamps], ..Self::default() }
    }

    /// Takes the pool's squares and whether it serves the sun; true where either changed.
    pub(super) fn take_pool(&mut self, pool: &PoolState, sun_served: bool) -> bool {
        let now = (pool.square_records(), sun_served);
        let changed = now != (self.squares, self.sun_served);
        (self.squares, self.sun_served) = now;
        changed
    }

    /// Puts this frame's overlaid static slots in place of the last frame's, whose list `overlaid` takes back, and notes
    /// the static slots whose overlay slot may have changed.
    pub(super) fn take_overlays(&mut self, slots: u32, overlaid: &mut Vec<(u32, u32)>) {
        if self.overlay_of.len() != slots as usize {
            self.overlay_of.clear();
            self.overlay_of.resize(slots as usize, 0);
            self.overlaid.clear();
            self.resized = true;
        }
        overlaid.sort_unstable();
        if *overlaid == self.overlaid {
            return;
        }
        for &(held, _) in &self.overlaid {
            self.overlay_of[held as usize] = 0;
        }
        for &(held, overlay) in overlaid.iter() {
            self.overlay_of[held as usize] = overlay;
        }
        self.touched.extend(self.overlaid.iter().chain(overlaid.iter()).map(|&(held, _)| held));
        self.resized |= self.touched.len() > self.overlay_of.len();
        mem::swap(&mut self.overlaid, overlaid);
    }

    /// The (states word, overlay slot + 1) changes since the last call, into `changes`; false when the whole of
    /// `overlay_of` must be written instead.
    pub(super) fn overlay_changes(&mut self, changes: &mut Vec<(u32, u32)>) -> bool {
        changes.clear();
        let resized = mem::take(&mut self.resized);
        if !resized {
            changes.extend(self.touched.iter().map(|&held| ((OVERLAYS_AT / 4) as u32 + held, self.overlay_of[held as usize])));
        }
        self.touched.clear();
        !resized
    }
}

/// The states' head: the eye and the pool.
pub(super) const STATES_HEAD_BYTES: u64 = 32;
/// Where `overlay_of` starts, after the head, the squares and the served quad.
pub(super) const OVERLAYS_AT: u64 = 23 * 16;
/// One overlay word for each static slot of the largest pool, so the lamp states start at a fixed place.
const OVERLAY_WORDS: u64 = 12288;
pub(super) const LAMPS_AT: u64 = OVERLAYS_AT + 4 * OVERLAY_WORDS;

pub(super) fn squares_bytes(data: &StatesData) -> Vec<u8> {
    let mut bytes = shader_bytes(&data.squares);
    bytes.extend_from_slice(bytemuck::cast_slice(&[u32::from(data.sun_served), 0, 0, 0]));
    bytes
}

pub(super) fn states_bytes(head: &StatesHead, data: &StatesData) -> Vec<u8> {
    let mut bytes = shader_bytes(head);
    bytes.extend(squares_bytes(data));
    bytes.extend_from_slice(bytemuck::cast_slice(&data.overlay_of));
    bytes.resize(LAMPS_AT as usize, 0);
    bytes.extend(shader_bytes(&data.lamps));
    bytes
}

impl LampBuffers {
    /// `words`: the lists' whole length, past `data.lists` the page table, which starts empty and is zeroed by the GPU.
    pub(super) fn of(data: &BookData, words: usize, screen: UVec2, buffers: &mut Assets<ShaderBuffer>) -> Self {
        let [screen_tiles, screen_blocks] = screen_buffers(screen, buffers);
        Self {
            book: buffers.add(filled("lamp book", [&shader_bytes(&data.header)[..], &shader_bytes(&data.records), bytemuck::cast_slice(&data.zone_masks)].concat())),
            lists: buffers.add(longer(filled("lamp lists", bytemuck::cast_slice(&data.lists).to_vec()), 4 * words as u64)),
            states: buffers.add(filled("lamp states", states_bytes(&StatesHead::default(), &StatesData::new(data.records.len())))),
            screen_tiles,
            screen_blocks,
            bins: buffers.add(zeroed("decal bins", DECAL_BIN_TEXELS * Vec4::min_size().get())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::pages::{MOST_POOL_HEIGHT, MOST_POOL_WIDTH, PAGE_TEXELS, overlay_slots};
    use super::super::sun_squares::SKY_SQUARE;
    use crate::gpu::shader_layouts::shader_layout;
    use crate::gpu::shaders::shader_const;

    const FILE: &str = "lamp_book.wesl";

    #[test]
    fn rust_structs_match_the_shader_structs() {
        shader_layout!(BookHeader as "BookHeader" in FILE, { grid_origin, cell, grid_sides, lamp_count, surfaces_start, patches_start, cells_start });
        shader_layout!(LampRecord as "LampRecord" in FILE, { position, radius, color, spot_axis, spot_scale, spot_offset, source_size, pages, shadow_size, shadow_reach, shadow_owner });
        shader_layout!(LampState as "LampState" in FILE, { fade, brightness });
        shader_layout!(SquareRecord as "SunSquare" in FILE, { right, middle_x, up, middle_y, toward, half_width, height, first, levels, finest });
        shader_layout!(PoolParams as "PoolParams" in FILE, { footprint, light_scale, band, on });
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
        assert_eq!(shader_const(shader, "SERVED_QUAD"), quads(2 * Vec4::min_size().get() + SUN_SQUARES as u64 * SquareRecord::min_size().get()));
        assert_eq!(shader_const(shader, "OVERLAYS_QUAD"), shader_const(shader, "SERVED_QUAD") + 1.0);
        assert_eq!(16 * shader_const(shader, "OVERLAYS_QUAD") as u64, OVERLAYS_AT);
        assert_eq!(16 * shader_const(shader, "LAMP_STATES_QUAD") as u64, LAMPS_AT);
        assert_eq!(shader_const(shader, "STATE_QUADS"), quads(LampState::min_size().get()));
        assert_eq!(LampState::min_size().get(), 16);
        assert!(OVERLAYS_AT as usize <= SMALLEST_BUFFER, "a fallback binding holds the states' head");
        let data = StatesData { sun_served: true, lamps: vec![LampState { fade: 2.0, ..LampState::default() }; 3], overlay_of: vec![5, 6], ..StatesData::default() };
        assert_eq!(StatesHead::min_size().get(), STATES_HEAD_BYTES);
        let head = StatesHead { eye: Vec4::ONE, pool: PoolParams { footprint: 3.0, ..PoolParams::default() } };
        let bytes = states_bytes(&head, &data);
        assert_eq!(bytes[16..20], 3.0f32.to_le_bytes(), "the pool's quad follows the eye's");
        let served = 16 * shader_const(shader, "SERVED_QUAD") as usize;
        assert_eq!(bytes[served..served + 4], 1u32.to_le_bytes());
        assert_eq!(STATES_HEAD_BYTES as usize + squares_bytes(&data).len(), OVERLAYS_AT as usize, "the squares written alone end where the overlay slots start");
        assert_eq!(bytes[OVERLAYS_AT as usize..OVERLAYS_AT as usize + 12], [5u32, 6, 0].map(u32::to_le_bytes).concat());
        let lamp = |index: f64| 16 * (shader_const(shader, "LAMP_STATES_QUAD") + index * shader_const(shader, "STATE_QUADS")) as usize;
        assert_eq!(bytes[lamp(2.0)..lamp(2.0) + 4], 2.0f32.to_le_bytes());
        assert_eq!(bytes.len(), lamp(3.0));
    }

    #[test]
    fn the_overlay_words_hold_every_static_slot_of_the_largest_pool() {
        let slots = (MOST_POOL_WIDTH / PAGE_TEXELS) * (MOST_POOL_HEIGHT / PAGE_TEXELS);
        assert_eq!(OVERLAY_WORDS, u64::from(slots - overlay_slots(slots)));
    }

    #[test]
    fn the_overlay_slots_change_only_where_the_overlaid_static_slots_changed() {
        let word = (OVERLAYS_AT / 4) as u32;
        let (mut data, mut changes) = (StatesData::default(), Vec::new());
        let mut overlaid = vec![(5, 8), (2, 9)];
        data.take_overlays(8, &mut overlaid);
        assert!(!data.overlay_changes(&mut changes), "a new size writes every slot");
        assert_eq!(data.overlay_of, [0, 0, 9, 0, 0, 8, 0, 0]);
        overlaid.clear();
        overlaid.extend([(2, 9), (5, 8)]);
        data.take_overlays(8, &mut overlaid);
        assert!(data.overlay_changes(&mut changes) && changes.is_empty());
        overlaid.clear();
        overlaid.extend([(3, 8), (5, 9)]);
        data.take_overlays(8, &mut overlaid);
        assert_eq!(data.overlay_of, [0, 0, 0, 8, 0, 9, 0, 0]);
        assert_eq!(overlaid, [(2, 9), (5, 8)], "the last frame's list comes back");
        assert!(data.overlay_changes(&mut changes));
        changes.sort_unstable();
        changes.dedup();
        assert_eq!(changes, [(word + 2, 0), (word + 3, 8), (word + 5, 9)], "slot 2 cleared, 3 and 5 set");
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
