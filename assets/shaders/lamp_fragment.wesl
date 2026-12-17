import bevy_pbr::render::{forward_io::VertexOutput, mesh_view_bindings::view};
import package::p2_render::modern_base::{LampLight, to_eye};
import package::p2_render::lamp_book::{Book, book_header, book_of, lamp_list};
@if(CACHED_LAMPS)
import package::p2_render::lamp_cache::{fragment_book, fragment_header, fragment_patch, patch_zones};
import package::p2_render::lamp_loop::{lamp_sum, no_lamps};

fn lamp_light(in: VertexOutput, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, surface: vec3<f32>, flag: u32) -> LampLight {
    if surface.z > 0.5 {
        return no_lamps();
    }
    let book = material_book(in);
@if(CACHED_LAMPS)
    let header = fragment_header;
@else
    let header = book_header(book);
@if(CACHED_LAMPS)
    let zones = patch_zones(book, header, fragment_patch);
@else
    let zones = vec2(0u);
    let list = lamp_list(book, header, position);
    return lamp_sum(book, list, header.lamp_count, zones, position, normal, ground, gloss, surface.x, flag, view.world_position.xyz, to_eye(position));
}

fn material_book(in: VertexOutput) -> Book {
@if(CACHED_LAMPS) {
    return fragment_book;
}
@else {
    return book_of(in);
}
}
