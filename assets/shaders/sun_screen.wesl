import bevy_render::view::View;
import package::p2_render::lamp_book::{bound_book, pass_atlas, pool_serves_sun, states_eye, sun_square};
import package::p2_render::lamp_tiles::{atlas_sky, picked_sun, sun_pick};
import package::p2_render::screen_pass::{view_at, viewport_uv};
import package::p2_render::screen_reads::{SCREEN_SUN_FROM, SCREEN_SUN_PIXELS, screen_sun_word};
import package::p2_render::shadow_common::ROOFED_SKY;
import package::p2_render::sun_leaves::leaf_sunlit;

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> view: View;
@group(0) @binding(4) var normals: texture_2d<f32>;
@group(0) @binding(5) var mask: texture_storage_2d<rgba32float, write>;

// Mirrors `sun_screen.rs`: the pass's workgroups are this many pixels a side.
const TILE_SIDE: u32 = 8u;

var<workgroup> sun_words: array<u32, TILE_SIDE * TILE_SIDE>;

@compute @workgroup_size(TILE_SIDE, TILE_SIDE, 1)
fn sun(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) local_index: u32) {
    let book = bound_book(vec2<f32>(textureDimensions(pass_atlas)));
    let pixel = id.xy;
    let size = textureDimensions(depth);
    let z = textureLoad(depth, min(pixel, size - 1u), 0);
    let eye = states_eye(book).xyz;
    let live = all(pixel < size) && z > 0.0;
    let position = view_at(view.world_from_clip, viewport_uv(vec2<f32>(pixel) + 0.5, view.viewport), z);
    // A view without a normal prepass binds one texel: no face then counts as turned to the sun.
    let normal = select(vec3(0.0), normalize(textureLoad(normals, min(pixel, size - 1u), 0).xyz * 2.0 - 1.0), textureDimensions(normals).x > 1u);
    let serves = pool_serves_sun(book);
    var sun = 0u;
    if live {
        // A BSP leaf whose stored lights hold no sun stays as dark as a roofed room.
        var held = vec3(1.0);
        if serves {
            held = vec3(0.0, 1.0, mix(ROOFED_SKY, 1.0, atlas_sky(book, position, normal)));
            if dot(normal, sun_square(book, 0u).toward) > 0.0 && leaf_sunlit(position, normal) {
                held.x = picked_sun(book, sun_pick(book, position, eye), position, normal);
                held.y = held.x;
            }
        } else if !leaf_sunlit(position, normal) {
            held = vec3(0.0, 0.0, ROOFED_SKY);
        }
        sun = screen_sun_word(held);
    }
    sun_words[local_index] = sun;
    workgroupBarrier();
    write_sun(pixel, size, local_index);
}

fn write_sun(pixel: vec2<u32>, size: vec2<u32>, at: u32) {
    if all(pixel == vec2(0u)) {
        textureStore(mask, vec2(0u, 0u), vec4(1.0, 0.0, 0.0, 0.0));
        textureStore(mask, vec2(1u, 0u), view.clip_from_world[0]);
        textureStore(mask, vec2(2u, 0u), view.clip_from_world[3]);
    }
    if all(pixel < size) && (at / TILE_SIDE) % SCREEN_SUN_PIXELS == 0u {
        let rows = vec4(sun_words[at], sun_words[at + TILE_SIDE], sun_words[at + 2u * TILE_SIDE], sun_words[at + 3u * TILE_SIDE]);
        textureStore(mask, vec2(pixel.x, SCREEN_SUN_FROM + pixel.y / SCREEN_SUN_PIXELS), vec4<f32>(rows));
    }
}
