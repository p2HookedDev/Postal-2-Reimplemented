import bevy_pbr::render::forward_io::VertexOutput;
import package::p2_render::lamp_book::{Book, BookHeader, book_header, book_of, light_map_lumel, light_map_record, list_word, word_halves};
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};
@if(BINDLESS)
import bevy_pbr::render::{pbr_bindings::material_indices, mesh_bindings::mesh};

@if(CACHED_LAMPS)
const CACHED_PATCH: f32 = 16.0;
@if(CACHED_LAMPS)
const CACHED_BLOCK: f32 = 18.0;
@if(CACHED_LAMPS)
const SKY_BLOCKS_A_ROW: u32 = 227u;
@if(CACHED_LAMPS)
const PATCH_BACK_ZONE_SHIFT: u32 = 8u;
// A walk's w for a light map's own lamps: its entries hold the lamps with their retail shadows.
const RETAIL_WALK: u32 = 0xffffffffu;

@if(CACHED_LAMPS)
struct CachedPatch {
    found: bool,
    number: u32,
    within: vec2<f32>,
    two_sided: bool,
    // The pixel's light map + 1, 0 off the light maps.
    light_map: u32,
}

@if(CACHED_LAMPS)
fn cached_patch(in: VertexOutput, book: Book, header: BookHeader) -> CachedPatch {
    var spot = CachedPatch(false, 0u, vec2(0.0), false, 0u);
@if(VERTEX_COLORS) {
    let surface = header.surfaces_start + 3u * u32(round(in.color.x));
    if header.lamp_count == 0u || in.color.w <= 0.5 || surface + 3u > header.patches_start {
        return spot;
    }
    let grid = in.color.yz;
    let corner = max(floor(grid / CACHED_PATCH), vec2(0.0));
    spot.found = true;
    spot.number = list_word(book, surface) + u32(corner.x) + u32(corner.y) * list_word(book, surface + 1u);
    spot.within = clamp(grid - corner * CACHED_PATCH, vec2(0.0), vec2(CACHED_PATCH));
    spot.two_sided = list_word(book, surface + 2u) != 0u;
    spot.light_map = u32(max(round(in.color.w) - 1.0, 0.0));
}
    return spot;
}

@if(CACHED_LAMPS)
var<private> fragment_patch: CachedPatch;
@if(CACHED_LAMPS)
var<private> fragment_book: Book;
@if(CACHED_LAMPS)
var<private> fragment_header: BookHeader;

@if(CACHED_LAMPS)
fn find_patch(in: VertexOutput) -> CachedPatch {
    fragment_book = book_of(in);
    fragment_header = book_header(fragment_book);
    fragment_patch = cached_patch(in, fragment_book, fragment_header);
    return fragment_patch;
}

@if(CACHED_LAMPS)
fn cached_sky(in: VertexOutput, spot: CachedPatch) -> f32 {
@if(BINDLESS) {
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let image = material_indices[slot].specular_tint_texture;
    let size = vec2<f32>(textureDimensions(bindless_textures_2d[image]));
    if size.x <= 1.0 || !spot.found || spot.two_sided {
        return -1.0;
    }
    let block = vec2<f32>(vec2(spot.number % SKY_BLOCKS_A_ROW, spot.number / SKY_BLOCKS_A_ROW)) * CACHED_BLOCK;
    return textureSampleLevel(bindless_textures_2d[image], bindless_samplers_filtering[material_indices[slot].specular_tint_sampler], (block + 1.0 + spot.within) / size, 0.0).x;
}
@else {
    return -1.0;
}
}

@if(CACHED_LAMPS)
var<private> fragment_lumel: vec2<f32>;

// The lamps the editor lit the pixel's light map with, as a walk, and the pixel's lumel; a zero walk where the light
// map has none or there are no retail shadows.
@if(CACHED_LAMPS)
fn retail_walk(in: VertexOutput, book: Book, header: BookHeader, spot: CachedPatch, position: vec3<f32>) -> vec4<u32> {
    if spot.light_map == 0u || !retail_shadows_bound(in) {
        return vec4(0u);
    }
    let record = light_map_record(book, header, spot.light_map - 1u);
    if record == 0u {
        return vec4(0u);
    }
    fragment_lumel = light_map_lumel(book, record, position);
    return vec4(list_word(book, record + 8u), list_word(book, record + 9u), 0u, RETAIL_WALK);
}

// The sun's shadow at the pixel from the editor's bits of its light map, 0 where the editor gave the light map no sun;
// -1 off the light maps. After `find_patch`.
@if(CACHED_LAMPS)
fn retail_sun(in: VertexOutput, position: vec3<f32>) -> f32 {
    if fragment_patch.light_map == 0u || !retail_shadows_bound(in) {
        return -1.0;
    }
    let record = light_map_record(fragment_book, fragment_header, fragment_patch.light_map - 1u);
    if record == 0u {
        return -1.0;
    }
    fragment_lumel = light_map_lumel(fragment_book, record, position);
    let entry = list_word(fragment_book, record + 11u);
    if entry == 0u {
        return 0.0;
    }
    return retail_visibility(fragment_book, entry);
}

// An entry's lamp, at `entry` the word its entry starts at.
@if(CACHED_LAMPS)
fn retail_lamp(book: Book, entry: u32) -> u32 {
    return list_word(book, entry);
}

// How much of the entry's lamp the pixel sees, from the editor's smoothed shadow bits: 0 past the lamp's region, 1
// where its region found no room in the texture.
@if(CACHED_LAMPS)
fn retail_visibility(book: Book, entry: u32) -> f32 {
    let place = list_word(book, entry + 3u);
    if place == 0xffffffffu {
        return 1.0;
    }
    let within = fragment_lumel - word_halves(list_word(book, entry + 1u));
    let size = word_halves(list_word(book, entry + 2u));
    if any(within < vec2(-0.5)) || any(within > size + 0.5) {
        return 0.0;
    }
    return retail_sample(word_halves(place) + within);
}

@if(CACHED_LAMPS)
fn patch_zones(book: Book, header: BookHeader, spot: CachedPatch) -> vec2<u32> {
    if !spot.found {
        return vec2(0u);
    }
    return (vec2(list_word(book, header.patches_start + spot.number)) >> vec2(0u, PATCH_BACK_ZONE_SHIFT)) & vec2(0xffu);
}

@if(CACHED_LAMPS)
fn retail_shadows_bound(in: VertexOutput) -> bool {
@if(BINDLESS) {
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    retail_image = material_indices[slot].specular_texture;
    retail_sampler = material_indices[slot].specular_sampler;
    retail_size = vec2<f32>(textureDimensions(bindless_textures_2d[retail_image]));
    return retail_size.x > 1.0;
}
@else {
    return false;
}
}

@if(CACHED_LAMPS)
var<private> retail_image: u32;
@if(CACHED_LAMPS)
var<private> retail_sampler: u32;
@if(CACHED_LAMPS)
var<private> retail_size: vec2<f32>;

// The shadow texture at `texel`, in texels from its corner.
@if(CACHED_LAMPS)
fn retail_sample(texel: vec2<f32>) -> f32 {
@if(BINDLESS) {
    return textureSampleLevel(bindless_textures_2d[retail_image], bindless_samplers_filtering[retail_sampler], texel / retail_size, 0.0).x;
}
@else {
    return 1.0;
}
}
