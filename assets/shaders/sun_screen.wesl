import bevy_render::view::View;
import package::p2_render::lamp_book::{
    Book, PoolParams, SCREEN_TILE_SIDE, SKY_SQUARE, SunSquare, bound_book, pass_atlas, pool_params, pool_serves_sun, square_local, states_eye, sun_square,
};
import package::p2_render::lamp_pages::face_uv;
import package::p2_render::lamp_tiles::{
    PixelShadow, SQUARE_FLOOR, SQUARE_LIT_SHIFT, SunPick, box_reach, picked_sun, pool_sky, sky_point, sky_rise, sky_verdict, square_footprint, square_lamp, square_verdict,
    sun_pick,
};
import package::p2_render::page_marks::{BACK_FACING, mark_owner};
import package::p2_render::screen_pass::{view_at, viewport_uv};
import package::p2_render::screen_reads::{SCREEN_SUN_FROM, SCREEN_SUN_PIXELS, screen_sun_word};
import package::p2_render::shadow_common::{ROOFED_SKY, SKY_FLAT_MOST, SKY_WALL_REACHES};
import package::p2_render::sun_leaves::leaf_sunlit;

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> view: View;
@group(0) @binding(4) var normals: texture_2d<f32>;
// The screen texture the screen sun goes to; a one texel stand-in where the view has none, and the pass only marks.
@group(0) @binding(5) var mask: texture_storage_2d<rgba32float, write>;

var<workgroup> sun_words: array<u32, SCREEN_TILE_SIDE * SCREEN_TILE_SIDE>;
// The tile's box in whole units as order-kept words, the low corner's inverted so both grow by atomicMax.
var<workgroup> tile_box: array<atomic<u32>, 6>;
// A bit a sun square the bounds settle dark over the whole tile, the sky's verdict, then a bit a square settled lit.
var<workgroup> tile_verdicts: atomic<u32>;

const SKY_ROOFED: u32 = 0x10u;
const SKY_OPEN: u32 = 0x20u;

fn ordered(value: i32) -> u32 {
    return bitcast<u32>(value) ^ 0x80000000u;
}

fn unordered(word: u32) -> f32 {
    return f32(bitcast<i32>(word ^ 0x80000000u));
}

// Marks the sun's and the sky's pages each pixel reads where the pool serves the sun, and writes the screen sun.
@compute @workgroup_size(SCREEN_TILE_SIDE, SCREEN_TILE_SIDE, 1)
fn sun(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) local_index: u32) {
    let book = bound_book(vec2<f32>(textureDimensions(pass_atlas)));
    let pixel = id.xy;
    let size = textureDimensions(depth);
    let z = textureLoad(depth, min(pixel, size - 1u), 0);
    let pool = pool_params(book);
    let eye = states_eye(book).xyz;
    let live = all(pixel < size) && z > 0.0;
    let position = view_at(view.world_from_clip, viewport_uv(vec2<f32>(pixel) + 0.5, view.viewport), z);
    let footprint = distance(position, eye) * pool.footprint;
    // A view without a normal prepass binds one texel: no face then counts as turned to the sun.
    let normal = select(vec3(0.0), normalize(textureLoad(normals, min(pixel, size - 1u), 0).xyz * 2.0 - 1.0), textureDimensions(normals).x > 1u);
    let serves = pool_serves_sun(book) && pool.on != 0.0;
    let writes_sun = textureDimensions(mask).x > 1u;
    if local_index < 6u {
        atomicStore(&tile_box[local_index], 0u);
    }
    if local_index == 0u {
        atomicStore(&tile_verdicts, 0u);
    }
    workgroupBarrier();
    if live && serves {
        let low = vec3<i32>(floor(position));
        let high = vec3<i32>(ceil(position));
        for (var axis = 0u; axis < 3u; axis++) {
            atomicMax(&tile_box[axis], ~ordered(low[axis]));
            atomicMax(&tile_box[3u + axis], ordered(high[axis]));
        }
    }
    workgroupBarrier();
    // One lane a square, then one for the sky, settle what the bounds can for every pixel of the tile; a tile without
    // a live pixel has no box.
    if writes_sun && serves && local_index <= SKY_SQUARE && atomicLoad(&tile_box[3]) != 0u {
        let low = vec3(unordered(~atomicLoad(&tile_box[0])), unordered(~atomicLoad(&tile_box[1])), unordered(~atomicLoad(&tile_box[2])));
        let high = vec3(unordered(atomicLoad(&tile_box[3])), unordered(atomicLoad(&tile_box[4])), unordered(atomicLoad(&tile_box[5])));
        let foot = box_reach(low, high, eye) * pool.footprint;
        if local_index < SKY_SQUARE {
            let settled = square_verdict(book, sun_square(book, local_index), low, high, foot, pool);
            atomicOr(&tile_verdicts, select(0u, 1u << local_index, settled == 0.0) | select(0u, 1u << (SQUARE_LIT_SHIFT + local_index), settled == 1.0));
        } else {
            let sky = sky_verdict(book, low, high, foot, pool);
            atomicOr(&tile_verdicts, select(0u, SKY_ROOFED, sky == 0.0) | select(0u, SKY_OPEN, sky == 1.0));
        }
    }
    workgroupBarrier();
    let verdicts = atomicLoad(&tile_verdicts);
    var sun = 0u;
    if live {
        let pick = sun_pick(book, position, eye);
        // A BSP leaf whose stored lights hold no sun: the sun reaches no point in it, so a pixel there facing the sun
        // neither reads nor asks for the sun's pages.
        let faces_sun = dot(normal, sun_square(book, 0u).toward) > 0.0;
        let leaf_sun = !serves || !faces_sun || leaf_sunlit(position, normal);
        if serves {
            mark_sun(book, pick, position, normal, footprint, pool, all((pixel & vec2(1u)) == vec2(0u)), leaf_sun);
        }
        // The screen sun's three bytes as `sun_seen` of `sun_shadow.wesl` keeps them: x the sun's shadow, y the same on
        // a face turned to the sun and lit on one turned from it, z the open sky mixed from ROOFED_SKY. Every level
        // square shares the sun's direction. Without the sun's shadow a leaf whose stored light list holds no sun stays as
        // dark as a roofed room under them.
        if writes_sun {
            var held = vec3(1.0);
            if serves {
                var sky = f32((verdicts & SKY_OPEN) != 0u);
                if (verdicts & (SKY_OPEN | SKY_ROOFED)) == 0u {
                    sky = pool_sky(book, position, normal, PixelShadow(footprint, false, false, pool));
                }
                held = vec3(0.0, 1.0, mix(ROOFED_SKY, 1.0, sky));
                if faces_sun && leaf_sun {
                    held.x = picked_sun(book, pick, position, normal, PixelShadow(footprint, true, false, pool), verdicts);
                    held.y = held.x;
                }
            } else if !leaf_sunlit(position, normal) {
                held = vec3(0.0, 0.0, ROOFED_SKY);
            }
            sun = screen_sun_word(held);
        }
    }
    sun_words[local_index] = sun;
    workgroupBarrier();
    if writes_sun {
        write_sun(pixel, size, local_index);
    }
}

// The sun square's pages a point reads, as `square_point` sees them: none off the square, and none of its floor mip,
// whose every page the pool asks for itself.
fn mark_square(square: SunSquare, position: vec3<f32>, footprint: f32, size: f32, pool: PoolParams, sparse: bool) {
    let local = square_local(square, position);
    if max(abs(local.x), abs(local.y)) >= square.half_width {
        return;
    }
    mark_owner(vec2(square.first, square.levels), 0u, face_uv(vec3(local, square.half_width)), square.half_width, square_footprint(square, footprint), size, pool, sparse, SQUARE_FLOOR, 1u << SQUARE_FLOOR, false);
}

// The sun's pages a point reads: its square's, and the next square's in the fade band, where `sun` lets it; and the sky
// square's page under `sky_point`. A surface turned clearly from the sun reads none of the sun's. A wall's farthest sky tap may fall
// on the next page over, so one pixel in each 2x2 block asks for the page under it too.
fn mark_sun(book: Book, pick: SunPick, position: vec3<f32>, normal: vec3<f32>, footprint: f32, pool: PoolParams, sparse: bool, sun: bool) {
    let best = sun_square(book, pick.best);
    if sun && pick.fade < 1.0 && dot(normal, best.toward) > BACK_FACING {
        mark_square(best, position, footprint, square_lamp(best, pool).size, pool, sparse);
        if pick.blend > 0.0 {
            let next = sun_square(book, pick.next);
            mark_square(next, position, footprint, square_lamp(next, pool).size, pool, sparse);
        }
    }
    let sky = sun_square(book, SKY_SQUARE);
    if sky.levels == 0u {
        return;
    }
    mark_square(sky, sky_point(sky, position, normal), footprint, 0.0, pool, sparse);
    let across = cross(normal, sky.toward);
    if sparse && dot(across, across) > SKY_FLAT_MOST {
        mark_square(sky, sky_rise(sky, position, normal, SKY_WALL_REACHES.y), footprint, 0.0, pool, sparse);
    }
}

fn write_sun(pixel: vec2<u32>, size: vec2<u32>, at: u32) {
    if all(pixel == vec2(0u)) {
        textureStore(mask, vec2(0u, 0u), vec4(1.0, 0.0, 0.0, 0.0));
        textureStore(mask, vec2(1u, 0u), view.clip_from_world[0]);
        textureStore(mask, vec2(2u, 0u), view.clip_from_world[3]);
    }
    if all(pixel < size) && (at / SCREEN_TILE_SIDE) % SCREEN_SUN_PIXELS == 0u {
        let rows = vec4(sun_words[at], sun_words[at + SCREEN_TILE_SIDE], sun_words[at + 2u * SCREEN_TILE_SIDE], sun_words[at + 3u * SCREEN_TILE_SIDE]);
        textureStore(mask, vec2(pixel.x, SCREEN_SUN_FROM + pixel.y / SCREEN_SUN_PIXELS), vec4<f32>(rows));
    }
}
