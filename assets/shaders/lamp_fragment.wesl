import bevy_pbr::render::{forward_io::VertexOutput, mesh_view_bindings::view};
import package::p2_render::modern_base::{LampLight, to_eye};
import package::p2_render::sun_shadow::ShadowLookup;
import package::p2_render::lamp_book::{book_of, lamp_list};
import package::p2_render::lamp_cache::no_cached_lamps;
@if(CACHED_LAMPS)
import package::p2_render::lamp_cache::{cached_lamps, fragment_patch};
import package::p2_render::lamp_loop::{lamp_sum, no_lamps};

fn lamp_light(in: VertexOutput, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, surface: vec3<f32>, flag: f32, lookup: ShadowLookup) -> LampLight {
    if surface.z > 0.5 {
        return no_lamps();
    }
    let book = book_of(in);
    var cached = no_cached_lamps();
@if(CACHED_LAMPS) {
    cached = cached_lamps(in, book, fragment_patch);
}
    var list = cached.list;
    if !cached.found {
        list = lamp_list(book, position);
    }
    return lamp_sum(book, list, cached, position, normal, ground, gloss, surface.x, flag, lookup, view.world_position.xyz, to_eye(position));
}
