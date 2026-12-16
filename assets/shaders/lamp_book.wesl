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
}

struct LampRecord {
    position: vec3<f32>,
    radius: f32,
    color: vec3<f32>,
    spot_axis: vec3<f32>,
    spot_scale: f32,
    spot_offset: f32,
    source_size: f32,
    shadow_size: f32,
    shadow_reach: f32,
    shadow_owner: u32,
}

struct LampState {
    @align(16) fade: f32,
    brightness: f32,
    tile: u32,
    side: u32,
}

// Bevy fills a bindless array's empty slots with 16-byte buffers, so the book and states are read as 16-byte quads.
struct Quads {
    q: array<vec4<u32>>,
}

// The book: the header, one record a lamp, then each lamp's 256-bit mask of the portal zones it reaches.
const BOOK_HEADER_QUADS: u32 = 3u;
const RECORD_QUADS: u32 = 5u;
const ZONE_QUADS: u32 = 2u;
// The states: `eye`, the light size scale, the sun's squares and SERVED_QUAD, then one state a lamp.
const STATE_QUADS: u32 = 1u;
const SQUARES_QUAD: u32 = 2u;
const SQUARE_QUADS: u32 = 4u;
const SERVED_QUAD: u32 = 50u;
const LAMP_STATES_QUAD: u32 = 51u;

// A sun square, an orthographic view the atlas holds a tile of; `level` 1 where drawn. Finest first, then the sky's.
struct SunSquare {
    right: vec3<f32>,
    middle_x: f32,
    up: vec3<f32>,
    middle_y: f32,
    toward: vec3<f32>,
    half_width: f32,
    height: f32,
    levels: u32,
}

const SKY_SQUARE: u32 = 8u;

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
@group(3) @binding(155) var<storage, read> decal_bins_array: binding_array<DecalBins>;
}

@if(!BINDLESS && !LAMP_PASS_BINDINGS) {
@group(3) @binding(136) var<storage, read> lamp_book_data: Quads;
@group(3) @binding(137) var<storage, read> lamp_lists_data: LampLists;
@group(3) @binding(138) var<storage, read> lamp_states_data: Quads;
@group(3) @binding(141) var<storage, read> decal_bins_data: DecalBins;
}

@if(LAMP_PASS_BINDINGS) {
@group(1) @binding(3) var<storage, read> pass_lamp_book: Quads;
@group(1) @binding(4) var pass_atlas: texture_2d<f32>;
@group(1) @binding(5) var pass_atlas_sampler: sampler;
@group(1) @binding(12) var<storage, read> pass_lamp_lists: LampLists;
@group(1) @binding(13) var<storage, read> pass_lamp_states: Quads;
}

@if(P2_PARTICLE_LEVELS) {
@group(3) @binding(142) var particle_pool: texture_2d<f32>;
@group(3) @binding(143) var particle_pool_sampler: sampler;
}

struct Book {
    book: u32,
    lists: u32,
    states: u32,
    bins: u32,
    atlas: u32,
    atlas_sampling: u32,
    side: f32,
    height: f32,
}

fn bound_book(size: vec2<f32>) -> Book {
    return Book(0u, 0u, 0u, 0u, 0u, 0u, size.x, size.y);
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
    return Book(terrain_indices[slot][36], terrain_indices[slot][37], terrain_indices[slot][38], terrain_indices[slot][41], atlas, sampling, size.x, size.y);
}
@else {
    return Book(layer_indices[slot].lamp_book, layer_indices[slot].lamp_lists, layer_indices[slot].lamp_states, layer_indices[slot].decal_bins, atlas, sampling, size.x, size.y);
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
    return BookHeader(a.xyz, a.w, b.xyz, b.w, c.x, c.y, c.z);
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

// `owner`: the lamp whose tiles hold the shadow, itself or its fixture's brightest.
struct LampShadow {
    size: f32,
    reach: f32,
    owner: u32,
}

fn lamp_shadow(book: Book, lamp: u32) -> LampShadow {
    let quad = book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 3u);
    return LampShadow(bitcast<f32>(quad.z), bitcast<f32>(quad.w), book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 4u).x);
}

fn states_eye(book: Book) -> vec4<f32> {
    return bitcast<vec4<f32>>(state_quad(book, 0u));
}

fn lamp_reaches(book: Book, lamps: u32, lamp: u32, zones: vec2<u32>) -> bool {
    let first = BOOK_HEADER_QUADS + RECORD_QUADS * lamps + ZONE_QUADS * lamp;
    let words = vec2(book_quad(book, first + zones.x / 128u)[(zones.x / 32u) % 4u], book_quad(book, first + zones.y / 128u)[(zones.y / 32u) % 4u]);
    return any(((words >> (zones % vec2(32u))) & vec2(1u)) != vec2(0u));
}

fn light_scale(book: Book) -> f32 {
    return bitcast<f32>(state_quad(book, 1u).x);
}

fn sun_square(book: Book, square: u32) -> SunSquare {
    let at = SQUARES_QUAD + SQUARE_QUADS * square;
    let a = bitcast<vec4<f32>>(state_quad(book, at));
    let b = bitcast<vec4<f32>>(state_quad(book, at + 1u));
    let c = bitcast<vec4<f32>>(state_quad(book, at + 2u));
    let d = state_quad(book, at + 3u);
    return SunSquare(a.xyz, a.w, b.xyz, b.w, c.xyz, c.w, bitcast<f32>(d.x), d.y);
}

fn atlas_lamps(book: Book) -> bool {
    return state_quad(book, SERVED_QUAD).y != 0u;
}

// 0 where `lamp` is the giant lamp, whose windows' records follow the sun's squares; 1 where it is not.
fn giant_of(book: Book, lamp: u32) -> u32 {
    let giants = state_quad(book, SERVED_QUAD).w;
    return select(1u, 0u, giants == lamp + 1u);
}

struct GiantWindow {
    at: vec4<f32>,
    depths: vec4<f32>,
}

fn giant_window(book: Book, square: u32) -> GiantWindow {
    let at = SQUARES_QUAD + SQUARE_QUADS * square;
    return GiantWindow(bitcast<vec4<f32>>(state_quad(book, at)), bitcast<vec4<f32>>(state_quad(book, at + 1u)));
}

fn sun_tiles(book: Book) -> u32 {
    return state_quad(book, SERVED_QUAD).z;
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

// Corner in atlas texels and face side; a side of 0 where the lamp holds none.
fn lamp_tile(book: Book, lamp: u32) -> vec3<u32> {
    let quad = state_quad(book, LAMP_STATES_QUAD + STATE_QUADS * lamp);
    return vec3(quad.z & 0xffffu, quad.z >> 16u, quad.w);
}

fn lamp_brightness(book: Book, lamp: u32) -> f32 {
    return bitcast<f32>(state_quad(book, LAMP_STATES_QUAD + STATE_QUADS * lamp).y);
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

const CELL_BLOCK: u32 = 4u;

fn lamp_list(book: Book, header: BookHeader, position: vec3<f32>) -> vec2<u32> {
    if header.lamp_count == 0u {
        return vec2(0u);
    }
    let cell = floor((position - header.grid_origin) / header.cell);
    if !all((cell >= vec3(0.0)) & (cell < vec3<f32>(header.grid_sides))) {
        return vec2(0u);
    }
    let at = vec3<u32>(cell);
    let blocks = (header.grid_sides + vec3(CELL_BLOCK - 1u)) / CELL_BLOCK;
    let block = at / CELL_BLOCK;
    let first = list_word(book, header.cells_start + (block.z * blocks.y + block.y) * blocks.x + block.x);
    if first == 0u {
        return vec2(0u);
    }
    let inner = at % CELL_BLOCK;
    let word = first + 2u * ((inner.z * CELL_BLOCK + inner.y) * CELL_BLOCK + inner.x);
    return vec2(list_word(book, word), list_word(book, word + 1u));
}
