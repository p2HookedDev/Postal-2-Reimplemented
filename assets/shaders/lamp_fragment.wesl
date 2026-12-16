import bevy_pbr::render::{forward_io::VertexOutput, mesh_view_bindings::view};
import package::p2_render::modern_base::{LampLight, to_eye};
import package::p2_render::shadow_common::ShadowLookup;
import package::p2_render::lamp_book::{Book, book_header, book_of, lamp_list};
@if(CACHED_LAMPS)
import package::p2_render::lamp_cache::{fragment_book, fragment_header, fragment_patch, patch_zones, retail_walk};
import package::p2_render::lamp_loop::{lamp_sum, no_lamps};
@if(SCREEN_LAMPS || DEBUG_VIEWS)
import package::p2_render::lamp_book::screen_across;
@if(SCREEN_LAMPS)
import package::p2_render::lamp_book::screen_run;
@if(DEBUG_VIEWS)
import package::p2_render::lamp_book::screen_visibility;
@if(DEBUG_VIEWS)
import package::p2_render::lamp_loop::strongest_lamp;

fn lamp_light(in: VertexOutput, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, surface: vec3<f32>, flag: f32, lookup: ShadowLookup) -> LampLight {
    if surface.z > 0.5 {
        return no_lamps();
    }
    let book = material_book(in);
@if(CACHED_LAMPS)
    let header = fragment_header;
@else
    let header = book_header(book);
@if(CACHED_LAMPS)
    var zones = patch_zones(book, header, fragment_patch);
@else
    var zones = vec2(0u);
    var walk = vec4(0u);
@if(CACHED_LAMPS)
    walk = retail_walk(in, book, header, fragment_patch, position);
    let retail = walk.w != 0u;
    if retail {
        zones = vec2(0u);
    } else {
        let list = lamp_list(book, header, position);
        walk = vec4(list, 0u, 0u);
@if(SCREEN_LAMPS) {
        let across = screen_across(book, view.frame_count, view.clip_from_world[3]);
        if across != 0u {
            let run = screen_run(book, across, vec2<u32>(in.position.xy), list.x);
            walk = select(walk, run, run.z != 0u);
        }
}
    }
    let lamps = lamp_sum(book, walk, header.lamp_count, zones, position, normal, ground, gloss, surface.x, flag, lookup, view.world_position.xyz, to_eye(position));
@if(DEBUG_VIEWS) {
    if strongest_lamp.strength > 0.0 && !retail {
        strongest_lamp.screen_shadow = screen_shadow(book, vec2<u32>(in.position.xy), strongest_lamp.record);
    }
}
    return lamps;
}

fn material_book(in: VertexOutput) -> Book {
@if(CACHED_LAMPS) {
    return fragment_book;
}
@else {
    return book_of(in);
}
}

// The lamp screen's shadow of `lamp` at `pixel`: -1 where the pass did not write it for this frame and view.
@if(DEBUG_VIEWS)
fn screen_shadow(book: Book, pixel: vec2<u32>, lamp: u32) -> f32 {
    let across = screen_across(book, view.frame_count, view.clip_from_world[3]);
    if across == 0u {
        return -1.0;
    }
    return screen_visibility(book, across, pixel, lamp);
}
