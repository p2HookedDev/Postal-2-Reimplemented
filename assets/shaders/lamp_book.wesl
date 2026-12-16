import bevy_pbr::render::{
    forward_io::VertexOutput,
    pbr_bindings,
};
@if(BINDLESS)
import bevy_render::bindless::bindless_textures_2d;
@if(BINDLESS)
import bevy_pbr::render::{pbr_bindings::material_indices, mesh_bindings::mesh};
@if(BINDLESS && TERRAIN_INDICES)
import package::p2_render::material_tables::terrain_indices;
@if(BINDLESS && !TERRAIN_INDICES)
import package::p2_render::material_tables::layer_indices;

@if(BINDLESS && !LAMP_PASS_BINDINGS)
enable wgpu_binding_array;

// Layouts here mirror the `ShaderType` structs in `lamps/book.rs`.
struct BookHeader {
    grid_origin: vec3<f32>,
    cell: f32,
    grid_sides: vec3<u32>,
    lamp_count: u32,
    surfaces_start: u32,
    patches_start: u32,
    cells_start: u32,
    light_maps_start: u32,
}

struct LampRecord {
    position: vec3<f32>,
    radius: f32,
    color: vec3<f32>,
    spot_axis: vec3<f32>,
    spot_scale: f32,
    spot_offset: f32,
    source_size: f32,
    pages: vec2<u32>,
    shadow_size: f32,
    shadow_reach: f32,
    shadow_owner: u32,
}

struct LampState {
    @align(16) fade: f32,
    brightness: f32,
}

// Bevy fills a bindless array's empty slots with 16-byte buffers, so the book and states are read as 16-byte quads.
struct Quads {
    q: array<vec4<u32>>,
}

// The book: the header, one record a lamp, then each lamp's 256-bit mask of the portal zones it reaches.
const BOOK_HEADER_QUADS: u32 = 3u;
const RECORD_QUADS: u32 = 5u;
const ZONE_QUADS: u32 = 2u;
// The states: `eye`, `pool`, the sun's squares and SERVED_QUAD, `overlay_of` for each static slot of the largest pool,
// four a quad, then one state a lamp. `pool`: PoolParams.
const STATE_QUADS: u32 = 1u;
const SQUARES_QUAD: u32 = 2u;
const SQUARE_QUADS: u32 = 4u;
// x 1 while the pool serves the sun (while it casts shadows).
const SERVED_QUAD: u32 = 22u;
const OVERLAYS_QUAD: u32 = 23u;
const LAMP_STATES_QUAD: u32 = 3095u;

// A sun square, an orthographic owner of pool pages: the light's axes across it and toward the light, its middle and
// half width across them, the height its pages' depths fall from, its page table and mips (0 where unused), and the
// finest mip the Shadow quality reads. The sun's levels come finest first, then the sky's square.
struct SunSquare {
    right: vec3<f32>,
    middle_x: f32,
    up: vec3<f32>,
    middle_y: f32,
    toward: vec3<f32>,
    half_width: f32,
    height: f32,
    first: u32,
    levels: u32,
    finest: u32,
}

const SKY_SQUARE: u32 = 4u;

// The lamp screen, written each frame for the main view. screen_tiles: a head (the frame and the tiles across, then
// the view's clip_from_world column 3), then three quads a tile: its counts word and four list starts, its run's first
// word, then six words of pixel list slots and walked bits.
const SCREEN_TILE_SIDE: u32 = 8u;
const SCREEN_HEAD_QUADS: u32 = 4u;
const TILE_QUADS: u32 = 3u;
// The counts word: kept entries, owners above TILE_OWNERS_SHIFT, and TILE_INLINE where materials walk their own lists.
const TILE_OWNERS_SHIFT: u32 = 16u;
const TILE_INLINE: u32 = 0x80000000u;
// A run: the kept entries, then a block for each owner neither lit nor dark at every pixel. An entry: the lamp
// record, the mask of the tile's lists that hold it, and its owner's code: CODE_LIT, or its block's number counted
// from CODE_FIRST_BLOCK. A block holds round(sqrt(visibility) x 255) for each pixel, four to a word.
const ENTRY_RECORD: u32 = 0xffffu;
const ENTRY_MASK_SHIFT: u32 = 16u;
const ENTRY_CODE_SHIFT: u32 = 20u;
const CODE_LIT: u32 = 0u;
const CODE_FIRST_BLOCK: u32 = 1u;
const BLOCK_WORDS: u32 = 16u;

// A storage binding array's element must be a struct.
struct LampLists {
    words: array<u32>,
}

struct DecalBins {
    bins: array<vec4<f32>>,
}

@if(BINDLESS && !LAMP_PASS_BINDINGS) {
@group(3) @binding(150) var<storage, read> lamp_book_array: binding_array<Quads>;
@group(3) @binding(151) var<storage, read> lamp_lists_array: binding_array<LampLists>;
@group(3) @binding(152) var<storage, read> lamp_states_array: binding_array<Quads>;
@group(3) @binding(153) var<storage, read> screen_tiles_array: binding_array<Quads>;
@group(3) @binding(154) var<storage, read> screen_blocks_array: binding_array<LampLists>;
@group(3) @binding(155) var<storage, read> decal_bins_array: binding_array<DecalBins>;
}

@if(!BINDLESS && !LAMP_PASS_BINDINGS) {
@group(3) @binding(136) var<storage, read> lamp_book_data: Quads;
@group(3) @binding(137) var<storage, read> lamp_lists_data: LampLists;
@group(3) @binding(138) var<storage, read> lamp_states_data: Quads;
@group(3) @binding(139) var<storage, read> screen_tiles_data: Quads;
@group(3) @binding(140) var<storage, read> screen_blocks_data: LampLists;
@group(3) @binding(141) var<storage, read> decal_bins_data: DecalBins;
}

@if(LAMP_PASS_BINDINGS) {
@group(1) @binding(3) var<storage, read> pass_lamp_book: Quads;
@group(1) @binding(4) var pass_atlas: texture_2d<f32>;
@group(1) @binding(5) var pass_atlas_sampler: sampler;
@group(1) @binding(12) var<storage, read> pass_lamp_lists: LampLists;
@group(1) @binding(13) var<storage, read> pass_lamp_states: Quads;
@group(1) @binding(14) var<storage, read> pass_screen_tiles: array<vec4<u32>>;
@group(1) @binding(15) var<storage, read> pass_screen_blocks: array<u32>;
}

// A particle's pipeline binds the pool beside its own bindings, the page tables and states as the bound lamp buffers.
@if(P2_PARTICLE_LEVELS) {
@group(3) @binding(142) var particle_pool: texture_2d<f32>;
@group(3) @binding(143) var particle_pool_sampler: sampler;
}

// The six indices pick this material's buffers from the bindless binding arrays.
struct Book {
    book: u32,
    lists: u32,
    states: u32,
    screen_tiles: u32,
    screen_blocks: u32,
    bins: u32,
    atlas: u32,
    atlas_sampling: u32,
    side: f32,
    height: f32,
}

fn bound_book(size: vec2<f32>) -> Book {
    return Book(0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, size.x, size.y);
}

@if(P2_PARTICLE_LEVELS)
fn particle_book() -> Book {
    return bound_book(vec2<f32>(textureDimensions(particle_pool)));
}

fn book_of(in: VertexOutput) -> Book {
@if(BINDLESS) {
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let atlas = material_indices[slot].occlusion_texture;
    let sampling = material_indices[slot].occlusion_sampler;
    let size = vec2<f32>(textureDimensions(bindless_textures_2d[atlas]));
@if(TERRAIN_INDICES) {
    return Book(terrain_indices[slot][36], terrain_indices[slot][37], terrain_indices[slot][38], terrain_indices[slot][39], terrain_indices[slot][40], terrain_indices[slot][41], atlas, sampling, size.x, size.y);
}
@else {
    return Book(layer_indices[slot].lamp_book, layer_indices[slot].lamp_lists, layer_indices[slot].lamp_states, layer_indices[slot].screen_tiles, layer_indices[slot].screen_blocks, layer_indices[slot].decal_bins, atlas, sampling, size.x, size.y);
}
}
@else {
    return bound_book(vec2<f32>(textureDimensions(pbr_bindings::occlusion_texture)));
}
}

fn book_quad(book: Book, index: u32) -> vec4<u32> {
@if(LAMP_PASS_BINDINGS) {
    return pass_lamp_book.q[index];
}
@elif(BINDLESS) {
    return lamp_book_array[book.book].q[index];
}
@else {
    return lamp_book_data.q[index];
}
}

fn state_quad(book: Book, index: u32) -> vec4<u32> {
@if(LAMP_PASS_BINDINGS) {
    return pass_lamp_states.q[index];
}
@elif(BINDLESS) {
    return lamp_states_array[book.states].q[index];
}
@else {
    return lamp_states_data.q[index];
}
}

fn book_header(book: Book) -> BookHeader {
    let a = bitcast<vec4<f32>>(book_quad(book, 0u));
    let b = book_quad(book, 1u);
    let c = book_quad(book, 2u);
    return BookHeader(a.xyz, a.w, b.xyz, b.w, c.x, c.y, c.z, c.w);
}

fn lamp_place(book: Book, lamp: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp));
}

fn lamp_color(book: Book, lamp: u32) -> vec3<f32> {
    return bitcast<vec3<f32>>(book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 1u).xyz);
}

fn lamp_spot_scale(book: Book, lamp: u32) -> f32 {
    return bitcast<f32>(book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 2u).w);
}

// The spot axis in xyz, its offset in w.
fn lamp_spot(book: Book, lamp: u32) -> vec4<f32> {
    return vec4(bitcast<vec3<f32>>(book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 2u).xyz), bitcast<f32>(book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 3u).x));
}

fn lamp_source_size(book: Book, lamp: u32) -> f32 {
    return bitcast<f32>(book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 3u).y);
}

// `size`: the light the shadow's edges are cast from; `reach`: how far its pages reach; `owner`: the lamp whose pages
// hold it, itself or the brightest lamp of its fixture.
struct LampShadow {
    size: f32,
    reach: f32,
    owner: u32,
}

fn lamp_shadow(book: Book, lamp: u32) -> LampShadow {
    let quad = book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 4u);
    return LampShadow(bitcast<f32>(quad.x), bitcast<f32>(quad.y), quad.z);
}

fn states_eye(book: Book) -> vec4<f32> {
    return bitcast<vec4<f32>>(state_quad(book, 0u));
}

// The first page table word in x, the lamp's mip count in y; 0 mips for a lamp without pages.
fn lamp_pages(book: Book, lamp: u32) -> vec2<u32> {
    return book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 3u).zw;
}

fn lamp_reaches(book: Book, lamps: u32, lamp: u32, zones: vec2<u32>) -> bool {
    let first = BOOK_HEADER_QUADS + RECORD_QUADS * lamps + ZONE_QUADS * lamp;
    let words = vec2(book_quad(book, first + zones.x / 128u)[(zones.x / 32u) % 4u], book_quad(book, first + zones.y / 128u)[(zones.y / 32u) % 4u]);
    return any(((words >> (zones % vec2(32u))) & vec2(1u)) != vec2(0u));
}

// Mirrors `PoolParams` in `lamps/book.rs`: the page footprint for a unit of eye distance, the scale on every lamp's
// light size and the sun's, whether a page pick led by the pixel blends toward the next mip, and 1 when the pool is on.
// Read once a pixel and passed down.
struct PoolParams {
    footprint: f32,
    light_scale: f32,
    band: f32,
    on: f32,
}

fn pool_params(book: Book) -> PoolParams {
    let pool = bitcast<vec4<f32>>(state_quad(book, 1u));
    return PoolParams(pool.x, pool.y, pool.z, pool.w);
}

fn sun_square(book: Book, square: u32) -> SunSquare {
    let at = SQUARES_QUAD + SQUARE_QUADS * square;
    let a = bitcast<vec4<f32>>(state_quad(book, at));
    let b = bitcast<vec4<f32>>(state_quad(book, at + 1u));
    let c = bitcast<vec4<f32>>(state_quad(book, at + 2u));
    let d = state_quad(book, at + 3u);
    return SunSquare(a.xyz, a.w, b.xyz, b.w, c.xyz, c.w, bitcast<f32>(d.x), d.y, d.z, d.w);
}

fn pool_serves_sun(book: Book) -> bool {
    return state_quad(book, SERVED_QUAD).x != 0u;
}

fn square_local(square: SunSquare, position: vec3<f32>) -> vec2<f32> {
    return vec2(dot(position, square.right) - square.middle_x, dot(position, square.up) - square.middle_y);
}

fn lamp_fade(book: Book, lamp: u32) -> f32 {
    return bitcast<f32>(state_quad(book, LAMP_STATES_QUAD + STATE_QUADS * lamp).x);
}

fn lamp_brightness(book: Book, lamp: u32) -> f32 {
    return bitcast<f32>(state_quad(book, LAMP_STATES_QUAD + STATE_QUADS * lamp).y);
}

// The overlay slot + 1 where this frame's movers are drawn over a static pool slot's page, else 0.
fn overlay_of(book: Book, slot: u32) -> u32 {
    return state_quad(book, OVERLAYS_QUAD + slot / 4u)[slot % 4u];
}

fn list_word(book: Book, index: u32) -> u32 {
@if(LAMP_PASS_BINDINGS) {
    return pass_lamp_lists.words[index];
}
@elif(BINDLESS) {
    return lamp_lists_array[book.lists].words[index];
}
@else {
    return lamp_lists_data.words[index];
}
}

fn screen_quad(book: Book, index: u32) -> vec4<u32> {
@if(LAMP_PASS_BINDINGS) {
    return pass_screen_tiles[index];
}
@elif(BINDLESS) {
    return screen_tiles_array[book.screen_tiles].q[index];
}
@else {
    return screen_tiles_data.q[index];
}
}

fn screen_word(book: Book, index: u32) -> u32 {
@if(LAMP_PASS_BINDINGS) {
    return pass_screen_blocks[index];
}
@elif(BINDLESS) {
    return screen_blocks_array[book.screen_blocks].words[index];
}
@else {
    return screen_blocks_data.words[index];
}
}

// The lamp screen's tiles across where the pass wrote it in `frame` for the view whose clip_from_world column 3 is
// `column`, else 0.
fn screen_across(book: Book, frame: u32, column: vec4<f32>) -> u32 {
    let head = screen_quad(book, 0u);
    return select(0u, head.y, head.x == frame && all(bitcast<vec4<f32>>(screen_quad(book, 1u)) == column));
}

// The lamp record of a lamp screen entry whose list mask holds `bit`, else `none`.
fn entry_lamp(entry: u32, bit: u32, none: u32) -> u32 {
    return select(none, entry & ENTRY_RECORD, ((entry >> ENTRY_MASK_SHIFT) & bit) != 0u);
}

// The visibility an entry's `code` gives pixel `at` of its tile, from the tile's blocks starting at word `blocks`.
fn code_visibility(book: Book, blocks: u32, code: u32, at: u32) -> f32 {
    if code == CODE_LIT {
        return 1.0;
    }
    let byte = (screen_word(book, blocks + BLOCK_WORDS * (code - CODE_FIRST_BLOCK) + at / 4u) >> (8u * (at % 4u))) & 0xffu;
    let seen = f32(byte) / 255.0;
    return seen * seen;
}

// The run of `pixel`'s tile once the head matched: its first word, its entry count, the bit in the entries of the list
// starting at `start`, and the pixel's place in the tile. The bit is 0 where the tile is walked inline or the pass
// walked another list or none at the pixel, as a cell border between its position and the material's can make it.
fn screen_run(book: Book, tiles_across: u32, pixel: vec2<u32>, start: u32) -> vec4<u32> {
    let tile = pixel / SCREEN_TILE_SIDE;
    let first = SCREEN_HEAD_QUADS + TILE_QUADS * (tile.y * tiles_across + tile.x);
    let lists = screen_quad(book, first);
    let run = screen_quad(book, first + 1u);
    let pixels = screen_quad(book, first + 2u);
    let at = (pixel.y % SCREEN_TILE_SIDE) * SCREEN_TILE_SIDE + pixel.x % SCREEN_TILE_SIDE;
    let slot = (vec4(run.zw, pixels.xy)[at / 16u] >> (2u * (at % 16u))) & 3u;
    let walked = ((pixels.zw[at / 32u] >> (at % 32u)) & 1u) != 0u;
    let held = (lists.x & TILE_INLINE) == 0u && walked && vec4(lists.yzw, run.x)[slot] == start;
    return vec4(run.y, lists.x & ((1u << TILE_OWNERS_SHIFT) - 1u), select(0u, 1u << slot, held), at);
}

// The lamp screen's visibility of `lamp` at `pixel` once its head matched: -1 where the tile is walked inline, 0 where
// the lamp left the tile's entries.
fn screen_visibility(book: Book, tiles_across: u32, pixel: vec2<u32>, lamp: u32) -> f32 {
    let tile = pixel / SCREEN_TILE_SIDE;
    let first = SCREEN_HEAD_QUADS + TILE_QUADS * (tile.y * tiles_across + tile.x);
    let counts = screen_quad(book, first).x;
    if (counts & TILE_INLINE) != 0u {
        return -1.0;
    }
    let run = screen_quad(book, first + 1u).y;
    let entries = counts & ((1u << TILE_OWNERS_SHIFT) - 1u);
    for (var i = 0u; i < entries; i++) {
        let entry = screen_word(book, run + i);
        if (entry & ENTRY_RECORD) == lamp {
            return code_visibility(book, run + entries, entry >> ENTRY_CODE_SHIFT, (pixel.y % SCREEN_TILE_SIDE) * SCREEN_TILE_SIDE + pixel.x % SCREEN_TILE_SIDE);
        }
    }
    return 0.0;
}

fn decal_bin(book: Book, index: u32) -> vec4<f32> {
@if(LAMP_PASS_BINDINGS) {
    return vec4(0.0);
}
@elif(BINDLESS) {
    return decal_bins_array[book.bins].bins[index];
}
@else {
    return decal_bins_data.bins[index];
}
}

fn lamp_list(book: Book, header: BookHeader, position: vec3<f32>) -> vec2<u32> {
    if header.lamp_count == 0u {
        return vec2(0u);
    }
    let cell = floor((position - header.grid_origin) / header.cell);
    if !all((cell >= vec3(0.0)) & (cell < vec3<f32>(header.grid_sides))) {
        return vec2(0u);
    }
    let at = vec3<u32>(cell);
    let size = header.grid_sides;
    let word = header.cells_start + 2u * ((at.z * size.y + at.y) * size.x + at.x);
    return vec2(list_word(book, word), list_word(book, word + 1u));
}

// Constants here mirror `retail_shadows.rs`: the retail shadows' section in the lamp lists.
const SECTION_HEAD_WORDS: u32 = 4u;
const LIGHT_MAP_WORDS: u32 = 16u;
const ENTRY_WORDS: u32 = 4u;
const RETAIL_PLANE_UNITS: f32 = 2.0;
// The most light maps a pixel tests in its cell.
const RETAIL_CELL_MOST: u32 = 16u;

// Where light map `map`'s words start, 0 when the book has no retail shadows or no such light map.
fn light_map_record(book: Book, header: BookHeader, map: u32) -> u32 {
    if header.light_maps_start == header.cells_start || map >= list_word(book, header.light_maps_start + 1u) {
        return 0u;
    }
    return header.light_maps_start + SECTION_HEAD_WORDS + LIGHT_MAP_WORDS * map;
}

fn light_map_lumel(book: Book, record: u32, position: vec3<f32>) -> vec2<f32> {
    let u = bitcast<vec4<f32>>(vec4(list_word(book, record), list_word(book, record + 1u), list_word(book, record + 2u), list_word(book, record + 3u)));
    let v = bitcast<vec4<f32>>(vec4(list_word(book, record + 4u), list_word(book, record + 5u), list_word(book, record + 6u), list_word(book, record + 7u)));
    return vec2(dot(u.xyz, position) + u.w, dot(v.xyz, position) + v.w);
}

// A word's low and high halves.
fn word_halves(word: u32) -> vec2<f32> {
    return vec2<f32>(vec2(word & 0xffffu, word >> 16u));
}

// Whether `position` lies on a BSP light map: its lamps' shadows come from the editor's bits there, so it needs no lamp
// screen and no pool pages.
fn on_retail_light_map(book: Book, header: BookHeader, position: vec3<f32>) -> bool {
    if header.light_maps_start == header.cells_start {
        return false;
    }
    let cell = floor((position - header.grid_origin) / header.cell);
    if !all((cell >= vec3(0.0)) & (cell < vec3<f32>(header.grid_sides))) {
        return false;
    }
    let at = vec3<u32>(cell);
    let sides = header.grid_sides;
    let word = list_word(book, header.light_maps_start) + 2u * ((at.z * sides.y + at.y) * sides.x + at.x);
    let first = list_word(book, word);
    let count = min(list_word(book, word + 1u), RETAIL_CELL_MOST);
    for (var i = 0u; i < count; i++) {
        let record = light_map_record(book, header, list_word(book, first + i));
        if record == 0u {
            continue;
        }
        let plane = bitcast<vec4<f32>>(vec4(list_word(book, record + 12u), list_word(book, record + 13u), list_word(book, record + 14u), list_word(book, record + 15u)));
        if abs(dot(plane.xyz, position) + plane.w) > RETAIL_PLANE_UNITS {
            continue;
        }
        let lumel = light_map_lumel(book, record, position);
        if all(lumel >= vec2(0.0)) && all(lumel <= word_halves(list_word(book, record + 10u))) {
            return true;
        }
    }
    return false;
}
