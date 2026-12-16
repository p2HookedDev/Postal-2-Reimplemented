import bevy_pbr::render::forward_io::VertexOutput;
import package::p2_render::lamp_book::{Book, BookHeader, book_header, book_of, list_word};
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};
@if(BINDLESS)
import bevy_pbr::render::{pbr_bindings::material_indices, mesh_bindings::mesh};

@if(CACHED_LAMPS)
const CACHED_PATCH: f32 = 16.0;
@if(CACHED_LAMPS)
const CACHED_BLOCK: f32 = 18.0;
@if(CACHED_LAMPS)
const CACHED_GROUP: u32 = 4u;
@if(CACHED_LAMPS)
const VISIBLE_LEAST: f32 = 0.004;
// A cached texel spans 16 units and blurs shadow edges, so partly lit texels read the lamp's tile per pixel.
@if(CACHED_LAMPS)
const CACHED_LIT: f32 = 1.0 - VISIBLE_LEAST;
@if(CACHED_LAMPS)
const SKY_BLOCKS_A_ROW: u32 = 227u;

@if(CACHED_LAMPS)
struct CachedPatch {
    found: bool,
    number: u32,
    within: vec2<f32>,
    two_sided: bool,
}

@if(CACHED_LAMPS)
fn cached_patch(in: VertexOutput, book: Book, header: BookHeader) -> CachedPatch {
    var spot = CachedPatch(false, 0u, vec2(0.0), false);
@if(VERTEX_COLORS) {
    if header.lamp_count == 0u || in.color.w <= 0.5 {
        return spot;
    }
    let surface = header.surfaces_start + 3u * u32(round(in.color.x));
    let grid = in.color.yz;
    let corner = max(floor(grid / CACHED_PATCH), vec2(0.0));
    spot.found = true;
    spot.number = list_word(book, surface) + u32(corner.x) + u32(corner.y) * list_word(book, surface + 1u);
    spot.within = clamp(grid - corner * CACHED_PATCH, vec2(0.0), vec2(CACHED_PATCH));
    spot.two_sided = list_word(book, surface + 2u) != 0u;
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

struct CachedLamps {
    found: bool,
    list: vec2<u32>,
    image: u32,
    sampling: u32,
    at: vec2<f32>,
    stride: f32,
}

fn no_cached_lamps() -> CachedLamps {
    return CachedLamps(false, vec2(0u), 0u, 0u, vec2(0.0), 0.0);
}

@if(CACHED_LAMPS)
fn cached_lamps(in: VertexOutput, book: Book, header: BookHeader, spot: CachedPatch) -> CachedLamps {
    var cached = no_cached_lamps();
@if(BINDLESS) {
    if !spot.found || header.cached_ready != 1u {
        return cached;
    }
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    cached.image = material_indices[slot].specular_texture;
    cached.sampling = material_indices[slot].specular_sampler;
    let quad = header.patches_start + 4u * spot.number;
    let block = vec2(list_word(book, quad), list_word(book, quad + 1u));
    let size = vec2<f32>(textureDimensions(bindless_textures_2d[cached.image]));
    if size.x <= 1.0 {
        return cached;
    }
    cached.found = true;
    cached.list = vec2(list_word(book, quad + 2u), list_word(book, quad + 3u));
    cached.at = (vec2<f32>(block) + 1.0 + spot.within) / size;
    cached.stride = CACHED_BLOCK / size.x;
}
    return cached;
}

@if(CACHED_LAMPS)
fn cached_visibility(cached: CachedLamps, four: u32) -> vec4<f32> {
@if(BINDLESS) {
    return textureSampleLevel(bindless_textures_2d[cached.image], bindless_samplers_filtering[cached.sampling], cached.at + vec2(f32(four) * cached.stride, 0.0), 0.0);
}
@else {
    return vec4(1.0);
}
}
