import package::p2_render::sun_shadow::{SHADOW_BIAS, SHADOW_NORMAL_OFFSET, SOFT_EDGE_DISK, SOFT_EDGE_TAPS, SOFT_EDGE_UNITS, ShadowLookup, disk_turn, held_lookup, vogel_tap};
import package::p2_render::lamp_book::Book;
@if(LAMP_MASK_PASS)
import package::p2_render::lamp_book::{pass_atlas, pass_atlas_sampler};
import bevy_pbr::render::pbr_bindings;
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

// Constants here mirror `lamps/atlas.rs` and `lamps/faces.rs`.
const ATLAS_UNITS: f32 = 128.0;
const ATLAS_GUARD: f32 = 3.0;
const ATLAS_UNMAPPED: u32 = 7u;
const DETAIL_UNIT: f32 = 64.0;
const DEPTH_STEP: f32 = 0.001;

fn atlas_quad(book: Book, side: f32, corner: vec2<f32>) -> vec4<f32> {
    let at = (corner + 1.0) / vec2(side, book.height);
@if(LAMP_MASK_PASS) {
    return textureGather(0, pass_atlas, pass_atlas_sampler, at);
}
@elif(BINDLESS) {
    return textureGather(0, bindless_textures_2d[book.atlas], bindless_samplers_filtering[book.atlas_sampling], at);
}
@else {
    return textureGather(0, pbr_bindings::occlusion_texture, pbr_bindings::occlusion_sampler, at);
}
}

const LAMP_EDGE_LEAST_TEXELS: f32 = 0.5;
const LAMP_EDGE_MOST_TEXELS: f32 = 2.0;
const LAMP_SETTLE_SHARE: f32 = 0.75;
const HELD_LAMP_EDGE_TEXELS: f32 = 2.0;
const HELD_LAMP_TAPS: i32 = 16;

fn face_view(v: vec3<f32>, face: u32) -> vec3<f32> {
    switch face {
        case 0u { return vec3(-v.z, v.y, v.x); }
        case 1u { return vec3(v.z, v.y, -v.x); }
        case 2u { return vec3(v.x, -v.z, v.y); }
        case 3u { return vec3(v.x, v.z, -v.y); }
        case 4u { return v; }
        default { return vec3(-v.x, v.y, -v.z); }
    }
}

fn atlas_blended(book: Book, side: f32, low: vec2<f32>, size: f32, at: vec2<f32>, depth: f32) -> vec2<f32> {
    let spot = clamp(at, low + 1.0, low + size - 1.0) - 0.5;
    let base = floor(spot);
    let blend = spot - base;
    let lit = step(vec4(depth), atlas_quad(book, side, base));
    return vec2(mix(mix(lit.w, lit.z, blend.x), mix(lit.x, lit.y, blend.x), blend.y), lit.x + lit.y + lit.z + lit.w);
}

fn receiver_depth(seen: vec3<f32>, normal: vec3<f32>, reach: f32, plane: f32, by: vec2<f32>, span: f32, texel_world: f32, margin: f32, radius: f32) -> f32 {
    let ray = vec3(seen.x + by.x * seen.z / span, seen.y - by.y * seen.z / span, seen.z);
    let slope = dot(normal, ray);
    var along = reach;
    if abs(slope) > 1e-6 {
        along = plane / slope * length(ray);
    }
    let most = texel_world * length(by);
    return (clamp(along, reach - most, reach + most) - margin) / radius;
}

fn cube_face(from_lamp: vec3<f32>) -> u32 {
    let m = abs(from_lamp);
    if m.x >= m.y && m.x >= m.z {
        return select(1u, 0u, from_lamp.x > 0.0);
    }
    if m.y >= m.z {
        return select(3u, 2u, from_lamp.y > 0.0);
    }
    return select(5u, 4u, from_lamp.z > 0.0);
}

fn face_shadow(book: Book, low: vec2<f32>, size: f32, face: u32, from_lamp: vec3<f32>, normal: vec3<f32>, radius: f32, texel_world: f32, margin: f32, side: f32, lookup: ShadowLookup) -> f32 {
    return square_shadow(book, low, size, 0.5 * size - ATLAS_GUARD, face_view(from_lamp, face), face_view(normal, face), radius, texel_world, margin, side, lookup);
}

fn square_shadow(book: Book, low: vec2<f32>, size: f32, span: f32, seen: vec3<f32>, tilted: vec3<f32>, radius: f32, texel_world: f32, margin: f32, side: f32, lookup: ShadowLookup) -> f32 {
    let at = low + 0.5 * size + vec2(seen.x, -seen.y) / max(seen.z, 1e-4) * span;
    let half = clamp(SOFT_EDGE_UNITS / texel_world, LAMP_EDGE_LEAST_TEXELS, LAMP_EDGE_MOST_TEXELS);
    let reach = length(seen);
    let plane = dot(tilted, seen);
    if held_lookup(lookup) {
        let wide = max(half, HELD_LAMP_EDGE_TEXELS);
        let turn = disk_turn(lookup.seed);
        var shown = 0.0;
        for (var tap = 0; tap < HELD_LAMP_TAPS; tap++) {
            let by = vogel_tap(tap, HELD_LAMP_TAPS, turn) * wide;
            shown += atlas_blended(book, side, low, size, at + by, receiver_depth(seen, tilted, reach, plane, by, span, texel_world, margin, radius)).x;
        }
        return shown / f32(HELD_LAMP_TAPS);
    }
    // The sun's disk, not turned per pixel. Four quads that cover its footprint settle a point all lit or all shaded
    // first; fewer leave gaps an edge slips through, and those pixels snap to hard texel blocks.
    let corner_reach = LAMP_SETTLE_SHARE * half;
    var settled = vec2(0.0);
    for (var corner = 0; corner < 4; corner++) {
        let by = vec2(select(-corner_reach, corner_reach, corner == 1 || corner == 2), select(-corner_reach, corner_reach, corner % 2 == 1));
        settled += atlas_blended(book, side, low, size, at + by, receiver_depth(seen, tilted, reach, plane, by, span, texel_world, margin, radius));
        if corner == 1 && settled.y > 0.5 && settled.y < 7.5 {
            break;
        }
    }
    if settled.y < 0.5 || settled.y > 15.5 {
        return settled.x * 0.25;
    }
    var lit = 0.0;
    for (var tap = 0; tap < SOFT_EDGE_TAPS; tap++) {
        let by = SOFT_EDGE_DISK[tap] * half;
        lit += atlas_blended(book, side, low, size, at + by, receiver_depth(seen, tilted, reach, plane, by, span, texel_world, margin, radius)).x;
    }
    return lit / f32(SOFT_EDGE_TAPS);
}

fn tile_shadow(book: Book, corner: vec2<f32>, size: f32, face: u32, plain: bool, position: vec3<f32>, normal: vec3<f32>, lamp_position: vec3<f32>, lamp_radius: f32, distance_to: f32, tilt: f32, side: f32, lookup: ShadowLookup) -> f32 {
    let texel_world = 2.0 * distance_to / size;
    let from_lamp = position + normal * (texel_world * SHADOW_NORMAL_OFFSET * lookup.offset) - lamp_position;
    let margin = texel_world * SHADOW_BIAS * (1.0 + 0.5 * tilt) * lookup.offset + distance_to * DEPTH_STEP;
    var low = corner;
    var own = face;
    if plain {
        own = cube_face(from_lamp);
        low += vec2(f32(own % 3u), f32(own / 3u)) * size;
    }
    return face_shadow(book, low, size, own, from_lamp, normal, lamp_radius, texel_world, margin, side, lookup);
}

fn detail_face(low: vec4<u32>, high: vec2<u32>, face: u32) -> vec3<f32> {
    let packed = select(vec4(high, 0u, 0u), low, face < 4u)[face % 4u];
    if packed == 0u {
        return vec3(0.0);
    }
    let at = packed - 1u;
    return vec3(vec2(f32(at & 255u), f32((at >> 8u) & 255u)) * DETAIL_UNIT, DETAIL_UNIT * f32(1u << (at >> 16u)));
}

fn shadow_tilt(ground: vec3<f32>, to_lamp: vec3<f32>) -> f32 {
    let faces = dot(ground, to_lamp);
    return min(sqrt(saturate(1.0 - faces * faces)) / max(faces, 0.1), 4.0);
}

fn plain_tile(packed: u32, unit: f32) -> vec3<f32> {
    let level = (packed >> 16u) & 15u;
    if level == ATLAS_UNMAPPED {
        return vec3(0.0);
    }
    return vec3(vec2(f32(packed & 255u), f32((packed >> 8u) & 255u)) * unit, unit * f32(1u << level));
}
