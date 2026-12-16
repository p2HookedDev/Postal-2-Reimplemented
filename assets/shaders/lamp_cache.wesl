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
const SKY_BLOCKS_A_ROW: u32 = 227u;
@if(CACHED_LAMPS)
const PATCH_BACK_ZONE_SHIFT: u32 = 8u;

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
fn patch_zones(book: Book, header: BookHeader, spot: CachedPatch) -> vec2<u32> {
    if !spot.found {
        return vec2(0u);
    }
    return (vec2(list_word(book, header.patches_start + spot.number)) >> vec2(0u, PATCH_BACK_ZONE_SHIFT)) & vec2(0xffu);
}
