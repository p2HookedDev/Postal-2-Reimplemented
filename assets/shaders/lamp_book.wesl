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

// Layouts here mirror the `ShaderType` structs in `lamps/book.rs`.
struct BookHeader {
    grid_origin: vec3<f32>,
    cell: f32,
    grid_sides: vec3<u32>,
    lamp_count: u32,
    surfaces_start: u32,
    patches_start: u32,
    cells_start: u32,
    cached_ready: u32,
}

struct LampRecord {
    position: vec3<f32>,
    radius: f32,
    color: vec3<f32>,
    tile: u32,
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
    detail_low: vec4<u32>,
    detail_high: vec2<u32>,
    fade: f32,
    brightness: f32,
}

// Bevy fills a bindless array's empty slots with 16-byte buffers, so the book and states are read as 16-byte quads.
struct Quads {
    q: array<vec4<u32>>,
}

// The book: the header, then one record a lamp.
const BOOK_HEADER_QUADS: u32 = 3u;
const RECORD_QUADS: u32 = 5u;
// The states: `eye`, `pool` and `plain`, one state a lamp, then each static pool slot's `overlay_of`, four a quad.
// `pool`: the page footprint for a unit of eye distance, the scale on every lamp's light size, 0, and the pool's rows
// (0 when off). `plain`: the plain faces' texels an atlas unit (x), as the pool may make the atlas wider than the plain
// faces' layout, and whether a page pick led by the pixel blends toward the next mip (y).
const STATES_HEAD_QUADS: u32 = 3u;
const STATE_QUADS: u32 = 2u;

// A storage binding array's element must be a struct.
struct LampLists {
    words: array<u32>,
}

struct DecalBins {
    bins: array<vec4<f32>>,
}

@if(BINDLESS && !LAMP_MASK_PASS) {
@group(3) @binding(150) var<storage, read> lamp_book_array: binding_array<Quads>;
@group(3) @binding(151) var<storage, read> lamp_lists_array: binding_array<LampLists>;
@group(3) @binding(152) var<storage, read> lamp_states_array: binding_array<Quads>;
@group(3) @binding(155) var<storage, read> decal_bins_array: binding_array<DecalBins>;
}

@if(!BINDLESS && !LAMP_MASK_PASS) {
@group(3) @binding(136) var<storage, read> lamp_book_data: Quads;
@group(3) @binding(137) var<storage, read> lamp_lists_data: LampLists;
@group(3) @binding(138) var<storage, read> lamp_states_data: Quads;
@group(3) @binding(141) var<storage, read> decal_bins_data: DecalBins;
}

@if(LAMP_MASK_PASS) {
@group(1) @binding(3) var<storage, read> pass_lamp_book: Quads;
@group(1) @binding(4) var pass_atlas: texture_2d<f32>;
@group(1) @binding(5) var pass_atlas_sampler: sampler;
@group(1) @binding(12) var<storage, read> pass_lamp_lists: LampLists;
@group(1) @binding(13) var<storage, read> pass_lamp_states: Quads;
}

// The six indices pick this material's buffers from the bindless binding arrays.
struct Book {
    book: u32,
    lists: u32,
    states: u32,
    tiles: u32,
    cells: u32,
    bins: u32,
    atlas: u32,
    atlas_sampling: u32,
    side: f32,
    height: f32,
}

fn bound_book(size: vec2<f32>) -> Book {
    return Book(0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, size.x, size.y);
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
    return Book(layer_indices[slot].lamp_book, layer_indices[slot].lamp_lists, layer_indices[slot].lamp_states, layer_indices[slot].mover_tiles, layer_indices[slot].direction_cells, layer_indices[slot].decal_bins, atlas, sampling, size.x, size.y);
}
}
@else {
    return bound_book(vec2<f32>(textureDimensions(pbr_bindings::occlusion_texture)));
}
}

fn book_quad(book: Book, index: u32) -> vec4<u32> {
@if(LAMP_MASK_PASS) {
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
@if(LAMP_MASK_PASS) {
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

fn lamp_tile(book: Book, lamp: u32) -> u32 {
    return book_quad(book, BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 1u).w;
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

fn states_plain(book: Book) -> vec4<f32> {
    return bitcast<vec4<f32>>(state_quad(book, 2u));
}

fn states_pool(book: Book) -> vec4<f32> {
    return bitcast<vec4<f32>>(state_quad(book, 1u));
}

fn lamp_fade(book: Book, lamp: u32) -> f32 {
    return bitcast<f32>(state_quad(book, STATES_HEAD_QUADS + STATE_QUADS * lamp + 1u).z);
}

fn lamp_brightness(book: Book, lamp: u32) -> f32 {
    return bitcast<f32>(state_quad(book, STATES_HEAD_QUADS + STATE_QUADS * lamp + 1u).w);
}

// The overlay slot + 1 where this frame's movers are drawn over a static pool slot's page, else 0.
fn overlay_of(book: Book, slot: u32) -> u32 {
    return state_quad(book, STATES_HEAD_QUADS + STATE_QUADS * book_header(book).lamp_count + slot / 4u)[slot % 4u];
}

fn list_word(book: Book, index: u32) -> u32 {
@if(LAMP_MASK_PASS) {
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
@if(LAMP_MASK_PASS) {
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
