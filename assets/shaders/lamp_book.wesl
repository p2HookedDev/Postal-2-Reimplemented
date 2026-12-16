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
    unused: vec2<f32>,
}

struct LampBookData {
    header: BookHeader,
    records: array<LampRecord>,
}

struct LampState {
    detail_low: vec4<u32>,
    detail_high: vec2<u32>,
    fade: f32,
    brightness: f32,
    held: vec4<u32>,
}

struct LampStates {
    eye: vec4<f32>,
    lamps: array<LampState>,
}

struct MoverTileGpu {
    axis: vec3<f32>,
    tan_half: f32,
    right: vec3<f32>,
    size: f32,
    up: vec3<f32>,
    fade: f32,
    corner: vec2<f32>,
    unused: vec2<f32>,
}

// A storage binding array's element must be a struct.
struct LampLists {
    words: array<u32>,
}

struct MoverTiles {
    tiles: array<MoverTileGpu>,
}

struct DirectionCells {
    slots: array<u32>,
}

struct DecalBins {
    bins: array<vec4<f32>>,
}

// Bevy fills a bindless array's empty slots with 16-byte buffers and every slot must hold one element of the
// declared type, so the book, states and tiles arrays are read as 16-byte quads; layouts as the structs above.
struct Quads {
    q: array<vec4<u32>>,
}

const BOOK_HEADER_QUADS: u32 = 3u;
const RECORD_QUADS: u32 = 4u;
const STATES_HEAD_QUADS: u32 = 1u;
const STATE_QUADS: u32 = 3u;
const TILE_QUADS: u32 = 4u;

@if(BINDLESS && !LAMP_MASK_PASS) {
@group(3) @binding(150) var<storage, read> lamp_book_array: binding_array<Quads>;
@group(3) @binding(151) var<storage, read> lamp_lists_array: binding_array<LampLists>;
@group(3) @binding(152) var<storage, read> lamp_states_array: binding_array<Quads>;
@group(3) @binding(153) var<storage, read> mover_tiles_array: binding_array<Quads>;
@group(3) @binding(154) var<storage, read> direction_cells_array: binding_array<DirectionCells>;
@group(3) @binding(155) var<storage, read> decal_bins_array: binding_array<DecalBins>;
}

@if(!BINDLESS && !LAMP_MASK_PASS) {
@group(3) @binding(136) var<storage, read> lamp_book_data: LampBookData;
@group(3) @binding(137) var<storage, read> lamp_lists_data: LampLists;
@group(3) @binding(138) var<storage, read> lamp_states_data: LampStates;
@group(3) @binding(139) var<storage, read> mover_tiles_data: MoverTiles;
@group(3) @binding(140) var<storage, read> direction_cells_data: DirectionCells;
@group(3) @binding(141) var<storage, read> decal_bins_data: DecalBins;
}

@if(LAMP_MASK_PASS) {
@group(1) @binding(3) var<storage, read> pass_lamp_book: LampBookData;
@group(1) @binding(4) var pass_atlas: texture_2d<f32>;
@group(1) @binding(5) var pass_atlas_sampler: sampler;
@group(1) @binding(12) var<storage, read> pass_lamp_lists: LampLists;
@group(1) @binding(13) var<storage, read> pass_lamp_states: LampStates;
@group(1) @binding(14) var<storage, read> pass_mover_tiles: MoverTiles;
@group(1) @binding(15) var<storage, read> pass_direction_cells: DirectionCells;
}

const BOOK_SIZED: u32 = 1048576u;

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
    let size = vec2<f32>(textureDimensions(pbr_bindings::occlusion_texture));
    return Book(0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, size.x, size.y);
}
}

fn book_header(book: Book) -> BookHeader {
@if(LAMP_MASK_PASS) {
    return pass_lamp_book.header;
}
@elif(BINDLESS) {
    let a = bitcast<vec4<f32>>(lamp_book_array[book.book].q[0]);
    let b = lamp_book_array[book.book].q[1];
    let c = lamp_book_array[book.book].q[2];
    return BookHeader(a.xyz, a.w, b.xyz, b.w, c.x, c.y, c.z, c.w);
}
@else {
    return lamp_book_data.header;
}
}

fn lamp_place(book: Book, lamp: u32) -> vec4<f32> {
@if(LAMP_MASK_PASS) {
    return vec4(pass_lamp_book.records[lamp].position, pass_lamp_book.records[lamp].radius);
}
@elif(BINDLESS) {
    return bitcast<vec4<f32>>(lamp_book_array[book.book].q[BOOK_HEADER_QUADS + RECORD_QUADS * lamp]);
}
@else {
    return vec4(lamp_book_data.records[lamp].position, lamp_book_data.records[lamp].radius);
}
}

fn lamp_color(book: Book, lamp: u32) -> vec3<f32> {
@if(LAMP_MASK_PASS) {
    return pass_lamp_book.records[lamp].color;
}
@elif(BINDLESS) {
    return bitcast<vec3<f32>>(lamp_book_array[book.book].q[BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 1u].xyz);
}
@else {
    return lamp_book_data.records[lamp].color;
}
}

fn lamp_tile(book: Book, lamp: u32) -> u32 {
@if(LAMP_MASK_PASS) {
    return pass_lamp_book.records[lamp].tile;
}
@elif(BINDLESS) {
    return lamp_book_array[book.book].q[BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 1u].w;
}
@else {
    return lamp_book_data.records[lamp].tile;
}
}

fn lamp_spot_scale(book: Book, lamp: u32) -> f32 {
@if(LAMP_MASK_PASS) {
    return pass_lamp_book.records[lamp].spot_scale;
}
@elif(BINDLESS) {
    return bitcast<f32>(lamp_book_array[book.book].q[BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 2u].w);
}
@else {
    return lamp_book_data.records[lamp].spot_scale;
}
}

// The spot axis in xyz, its offset in w.
fn lamp_spot(book: Book, lamp: u32) -> vec4<f32> {
@if(LAMP_MASK_PASS) {
    return vec4(pass_lamp_book.records[lamp].spot_axis, pass_lamp_book.records[lamp].spot_offset);
}
@elif(BINDLESS) {
    return vec4(bitcast<vec3<f32>>(lamp_book_array[book.book].q[BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 2u].xyz), bitcast<f32>(lamp_book_array[book.book].q[BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 3u].x));
}
@else {
    return vec4(lamp_book_data.records[lamp].spot_axis, lamp_book_data.records[lamp].spot_offset);
}
}

fn lamp_source_size(book: Book, lamp: u32) -> f32 {
@if(LAMP_MASK_PASS) {
    return pass_lamp_book.records[lamp].source_size;
}
@elif(BINDLESS) {
    return bitcast<f32>(lamp_book_array[book.book].q[BOOK_HEADER_QUADS + RECORD_QUADS * lamp + 3u].y);
}
@else {
    return lamp_book_data.records[lamp].source_size;
}
}

fn states_eye(book: Book) -> vec4<f32> {
@if(LAMP_MASK_PASS) {
    return pass_lamp_states.eye;
}
@elif(BINDLESS) {
    return bitcast<vec4<f32>>(lamp_states_array[book.states].q[0]);
}
@else {
    return lamp_states_data.eye;
}
}

fn lamp_fade(book: Book, lamp: u32) -> f32 {
@if(LAMP_MASK_PASS) {
    return pass_lamp_states.lamps[lamp].fade;
}
@elif(BINDLESS) {
    return bitcast<f32>(lamp_states_array[book.states].q[STATES_HEAD_QUADS + STATE_QUADS * lamp + 1u].z);
}
@else {
    return lamp_states_data.lamps[lamp].fade;
}
}

fn lamp_brightness(book: Book, lamp: u32) -> f32 {
@if(LAMP_MASK_PASS) {
    return pass_lamp_states.lamps[lamp].brightness;
}
@elif(BINDLESS) {
    return bitcast<f32>(lamp_states_array[book.states].q[STATES_HEAD_QUADS + STATE_QUADS * lamp + 1u].w);
}
@else {
    return lamp_states_data.lamps[lamp].brightness;
}
}

fn lamp_held(book: Book, lamp: u32) -> vec4<u32> {
@if(LAMP_MASK_PASS) {
    return pass_lamp_states.lamps[lamp].held;
}
@elif(BINDLESS) {
    return lamp_states_array[book.states].q[STATES_HEAD_QUADS + STATE_QUADS * lamp + 2u];
}
@else {
    return lamp_states_data.lamps[lamp].held;
}
}

fn lamp_detail_low(book: Book, lamp: u32) -> vec4<u32> {
@if(LAMP_MASK_PASS) {
    return pass_lamp_states.lamps[lamp].detail_low;
}
@elif(BINDLESS) {
    return lamp_states_array[book.states].q[STATES_HEAD_QUADS + STATE_QUADS * lamp];
}
@else {
    return lamp_states_data.lamps[lamp].detail_low;
}
}

fn lamp_detail_high(book: Book, lamp: u32) -> vec2<u32> {
@if(LAMP_MASK_PASS) {
    return pass_lamp_states.lamps[lamp].detail_high;
}
@elif(BINDLESS) {
    return lamp_states_array[book.states].q[STATES_HEAD_QUADS + STATE_QUADS * lamp + 1u].xy;
}
@else {
    return lamp_states_data.lamps[lamp].detail_high;
}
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

// The axis in xyz, the tangent of the half angle in w.
fn mover_aim(book: Book, tile: u32) -> vec4<f32> {
@if(LAMP_MASK_PASS) {
    return vec4(pass_mover_tiles.tiles[tile].axis, pass_mover_tiles.tiles[tile].tan_half);
}
@elif(BINDLESS) {
    return bitcast<vec4<f32>>(mover_tiles_array[book.tiles].q[TILE_QUADS * tile]);
}
@else {
    return vec4(mover_tiles_data.tiles[tile].axis, mover_tiles_data.tiles[tile].tan_half);
}
}

fn mover_tile(book: Book, tile: u32) -> MoverTileGpu {
@if(LAMP_MASK_PASS) {
    return pass_mover_tiles.tiles[tile];
}
@elif(BINDLESS) {
    let a = bitcast<vec4<f32>>(mover_tiles_array[book.tiles].q[TILE_QUADS * tile]);
    let b = bitcast<vec4<f32>>(mover_tiles_array[book.tiles].q[TILE_QUADS * tile + 1u]);
    let c = bitcast<vec4<f32>>(mover_tiles_array[book.tiles].q[TILE_QUADS * tile + 2u]);
    let d = bitcast<vec4<f32>>(mover_tiles_array[book.tiles].q[TILE_QUADS * tile + 3u]);
    return MoverTileGpu(a.xyz, a.w, b.xyz, b.w, c.xyz, c.w, d.xy, d.zw);
}
@else {
    return mover_tiles_data.tiles[tile];
}
}

fn cell_slot(book: Book, slot: u32) -> u32 {
@if(LAMP_MASK_PASS) {
    return pass_direction_cells.slots[slot];
}
@elif(BINDLESS) {
    return direction_cells_array[book.cells].slots[slot];
}
@else {
    return direction_cells_data.slots[slot];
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

fn lamp_list(book: Book, position: vec3<f32>) -> vec2<u32> {
    let header = book_header(book);
    if header.lamp_count == 0u {
        return vec2(0u);
    }
    let cell = floor((position - header.grid_origin) / header.cell);
    if any(cell < vec3(0.0)) || any(cell >= vec3<f32>(header.grid_sides)) {
        return vec2(0u);
    }
    let at = vec3<u32>(cell);
    let size = header.grid_sides;
    let word = header.cells_start + 2u * ((at.z * size.y + at.y) * size.x + at.x);
    return vec2(list_word(book, word), list_word(book, word + 1u));
}
