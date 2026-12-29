import package::p2_render::shadow_common::{
    LAST_LEVEL_FADE_FROM, LAST_LEVEL_FADE_TO, LEVEL_FADE_FROM, LEVEL_USABLE, SHADOW_BIAS, SHADOW_NORMAL_OFFSET, SKY_FLAT_MOST, SKY_KERNEL_TEXELS, SKY_SLOPED_LEAST, SKY_WALL_ALONG, SKY_WALL_REACHES,
    shadow_tilt, vogel_tap,
};
import package::p2_render::lamp_book::{Book, SKY_SQUARE, SunSquare, giant_of, giant_window, has_movers, lamp_place, lamp_shadow, lamp_tile, light_scale, square_local, states_eye, sun_square, sun_tiles};
@if(LAMP_PASS_BINDINGS)
import package::p2_render::lamp_book::{pass_atlas, pass_atlas_sampler};
@if(P2_PARTICLE_LAMPS)
import package::p2_render::lamp_book::{particle_atlas, particle_atlas_sampler};
import bevy_pbr::render::pbr_bindings;
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

const DEPTH_STEP: f32 = 0.001;

fn atlas_quad(book: Book, side: f32, corner: vec2<f32>) -> vec4<f32> {
    let at = (corner + 1.0) / vec2(side, book.height);
@if(LAMP_PASS_BINDINGS) {
    return textureGather(0, pass_atlas, pass_atlas_sampler, at);
}
@elif(P2_PARTICLE_LAMPS) {
    return textureGather(0, particle_atlas, particle_atlas_sampler, at);
}
@elif(BINDLESS) {
    return textureGather(0, bindless_textures_2d[book.atlas], bindless_samplers_filtering[book.atlas_sampling], at);
}
@else {
    return textureGather(0, pbr_bindings::occlusion_texture, pbr_bindings::occlusion_sampler, at);
}
}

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

fn face_uv(seen: vec3<f32>) -> vec2<f32> {
    return vec2(seen.x, -seen.y) / max(seen.z, 1e-4) * 0.5 + 0.5;
}

fn quad_lit(blend: vec2<f32>, quad: vec4<f32>, depths: vec4<f32>) -> f32 {
    let lit = step(depths, quad);
    return mix(mix(lit.w, lit.z, blend.x), mix(lit.x, lit.y, blend.x), blend.y);
}

fn quad_weights(blend: vec2<f32>) -> vec4<f32> {
    return vec4((1.0 - blend.x) * blend.y, blend.x * blend.y, blend.x * (1.0 - blend.y), (1.0 - blend.x) * (1.0 - blend.y));
}

const SQUARE_DEPTH_UNITS: f32 = 65536.0;
const LEAST_RISE: f32 = 0.05;

fn square_across(square: SunSquare, v: vec3<f32>) -> vec2<f32> {
    return vec2(dot(v, square.right), dot(v, square.up));
}

struct SunPick {
    best: u32,
    next: u32,
    blend: f32,
    fade: f32,
}

fn sun_pick(book: Book, position: vec3<f32>, eye: vec3<f32>) -> SunPick {
    var pick = SunPick(SKY_SQUARE, SKY_SQUARE, 0.0, 1.0);
    var edge = 0.0;
    var half_width = 0.0;
    for (var at = 0u; at < SKY_SQUARE && pick.next == SKY_SQUARE; at++) {
        let square = sun_square(book, at);
        if square.levels == 0u {
            continue;
        }
        let local = square_local(square, position) / square.half_width;
        let from_eye = abs(local - square_local(square, eye) / square.half_width);
        if max(from_eye.x, from_eye.y) >= LEVEL_USABLE || max(abs(local.x), abs(local.y)) >= 1.0 {
            continue;
        }
        if pick.best == SKY_SQUARE {
            pick.best = at;
            edge = max(from_eye.x, from_eye.y);
            half_width = square.half_width;
        } else {
            pick.next = at;
        }
    }
    if pick.best == SKY_SQUARE {
        return pick;
    }
    pick.fade = 0.0;
    if pick.next == SKY_SQUARE {
        pick.fade = smoothstep(LAST_LEVEL_FADE_FROM, LAST_LEVEL_FADE_TO, distance(eye, position) / half_width);
    } else if edge > LEVEL_FADE_FROM {
        pick.blend = (edge - LEVEL_FADE_FROM) / (LEVEL_USABLE - LEVEL_FADE_FROM);
    }
    return pick;
}

fn picked_sun(book: Book, pick: SunPick, position: vec3<f32>, normal: vec3<f32>) -> f32 {
    let rounds = select(0u, select(1u, 2u, pick.blend > 0.0), pick.fade < 1.0);
    // Two scalars, not a vector written at a loop's index, which a driver has been seen to drop.
    var finer = 1.0;
    var coarser = 1.0;
    let crisp = mix(square_texel(book, pick.best), square_texel(book, min(pick.next, SKY_SQUARE - 1u)), pick.blend);
    for (var round = 0u; round < rounds; round++) {
        let sun = square_atlas_shadow(book, select(pick.best, pick.next, round > 0u), position, normal, crisp);
        if round == 0u {
            finer = sun;
        } else {
            coarser = sun;
        }
    }
    return mix(mix(finer, coarser, pick.blend), 1.0, pick.fade);
}

fn atlas_sun(book: Book, position: vec3<f32>, normal: vec3<f32>) -> f32 {
    return picked_sun(book, sun_pick(book, position, states_eye(book).xyz), position, normal);
}

const SKY_TAPS: u32 = 2u * u32(SKY_WALL_ALONG) + 4u;

fn cube_atlas_shadow(book: Book, owner: u32, position: vec3<f32>, ground: vec3<f32>) -> f32 {
    let held = lamp_shadow(book, owner);
    let from_owner = position - lamp_place(book, owner).xyz;
    let distance_to = length(from_owner);
    if distance_to >= held.reach {
        return 1.0;
    }
    let softness = light_scale(book);
    var near = vec2(1.0, 0.0);
    let giant = giant_of(book, owner);
    if giant < GIANTS {
        near = giant_shadow(book, giant, from_owner, ground, softness);
        if near.y >= 1.0 {
            return near.x;
        }
    }
    let tile = lamp_tile(book, owner);
    if tile.z == 0u {
        return mix(1.0, near.x, near.y);
    }
    let side = f32(tile.z);
    let toward = -from_owner / max(distance_to, 1e-4);
    let texel = 2.0 * max(max(abs(from_owner.x), abs(from_owner.y)), abs(from_owner.z)) / side;
    let tilt = shadow_tilt(ground, toward);
    let moved = from_owner + ground * (texel * SHADOW_NORMAL_OFFSET);
    let face = cube_face(moved);
    let seen = face_view(moved, face);
    let coord = face_uv(seen) * side - 0.5;
    let corner = vec2<f32>(tile.xy) + vec2(f32(face % 3u), f32(face / 3u)) * side;
    let margin = texel * SHADOW_BIAS * (1.0 + 0.5 * tilt) + length(moved) * DEPTH_STEP;
    let grad = face_grad(seen, face_view(ground, face), 2.0 / side, held.reach);
    let cube = face_lit(book, coord, side, corner, (length(moved) - margin) / held.reach, grad, softness);
    return mix(cube, near.x, near.y);
}

fn face_lit(book: Book, coord: vec2<f32>, side: f32, corner: vec2<f32>, depth: f32, grad: vec2<f32>, softness: f32) -> f32 {
    if softness <= 0.0 {
        return sharp_lit(book, coord, side, corner, depth, grad, SHARP_HALF_TEXELS);
    }
    return tile_filtered(book, coord, side, corner, depth, grad, SMOOTH_TEXELS * softness);
}

// Not sharpened as a lamp's: a low sun stretches a texel over many pixels, where a sharpened edge shows steps.
fn square_atlas_shadow(book: Book, at: u32, position: vec3<f32>, normal: vec3<f32>, crisp: f32) -> f32 {
    let tiles = sun_tiles(book);
    if ((tiles >> at) & 1u) == 0u {
        return 1.0;
    }
    let shadow = square_tiles_shadow(book, at, sun_square(book, at), level_tiles(book, at), position, normal, crisp, light_scale(book));
    return select(shadow, 1.0, shadow < 0.0);
}

fn square_texel(book: Book, at: u32) -> f32 {
    return 2.0 * sun_square(book, at).half_width / f32(sun_tiles(book) >> TILE_SIDE_SHIFT);
}

fn level_tiles(book: Book, at: u32) -> SquareTiles {
    let side = f32(sun_tiles(book) >> TILE_SIDE_SHIFT);
    return SquareTiles(vec3(f32(at % 4u) * side, f32(at / 4u) * side, side), vec3(f32(at) * side * 0.5, 2.0 * side, 0.5 * side));
}

struct SquareRead {
    coord: vec2<f32>,
    depth: f32,
}

fn square_uv(square: SunSquare, side: f32, position: vec3<f32>, normal: vec3<f32>) -> SquareRead {
    let texel = 2.0 * square.half_width / side;
    let moved = position + normal * (texel * SHADOW_NORMAL_OFFSET);
    let local = square_local(square, moved);
    let uv = vec2(local.x, -local.y) / (2.0 * square.half_width) + 0.5;
    if any(uv <= vec2(0.0)) || any(uv >= vec2(1.0)) {
        return SquareRead(vec2(-1.0), 0.0);
    }
    let rise = max(square.toward.y, LEAST_RISE);
    let below = square.height - moved.y;
    // The texel's slope plus two R16F steps at the stored height, else a fine square bands the ground along its height lines.
    let margin = texel * SHADOW_BIAS * (1.0 + 0.5 * shadow_tilt(normal, square.toward)) / rise + abs(below) / 512.0;
    let depth = (below - margin) / SQUARE_DEPTH_UNITS;
    return SquareRead(uv, depth);
}

fn square_read(book: Book, square: SunSquare, tile: vec3<f32>, position: vec3<f32>, normal: vec3<f32>) -> SquareRead {
    let read = square_uv(square, tile.z, position, normal);
    if read.coord.x < 0.0 {
        return read;
    }
    return SquareRead(read.coord * tile.z - 0.5, read.depth);
}

const GIANTS: u32 = 1u;
const GIANT_LEVELS: u32 = 3u;
const GIANT_EDGE: f32 = 0.03;
const GIANT_FADE: f32 = 0.12;
const TILE_SIDE_SHIFT: u32 = 12u;

fn giant_shadow(book: Book, giant: u32, from_owner: vec3<f32>, ground: vec3<f32>, softness: f32) -> vec2<f32> {
    let tiles = sun_tiles(book);
    let tile = f32(tiles >> TILE_SIDE_SHIFT);
    var finer = 0.0;
    var finer_share = 0.0;
    for (var level = 0u; level < GIANT_LEVELS; level++) {
        let at = SKY_SQUARE + 1u + giant * GIANT_LEVELS + level;
        if ((tiles >> at) & 1u) == 0u {
            continue;
        }
        let window = giant_window(book, at);
        let face = u32(window.at.w);
        let seen = face_view(from_owner, face);
        if seen.z <= 0.0 {
            continue;
        }
        let texel = 2.0 * seen.z * window.at.z / tile;
        let moved = from_owner + ground * (texel * SHADOW_NORMAL_OFFSET);
        let moved_seen = face_view(moved, face);
        let uv = (face_uv(moved_seen) - window.at.xy) / window.at.z + 0.5;
        let inside = min(min(uv.x, uv.y), min(1.0 - uv.x, 1.0 - uv.y));
        if inside <= GIANT_EDGE {
            continue;
        }
        // Past the texel's slope, R16F's own step: two of its 10-bit mantissa at the stored depth.
        let along = length(moved) - window.depths.x;
        let margin = texel * SHADOW_BIAS * (1.0 + 0.5 * shadow_tilt(ground, -normalize(from_owner))) + (abs(along) + window.depths.y / 1024.0) / 512.0;
        let depth = (along - margin) / window.depths.y;
        let slot = 2u * (at - SKY_SQUARE - 1u);
        let corner = vec2(f32(slot % 4u), 2.5 + f32(slot / 4u)) * tile;
        let coord = uv * tile - 0.5;
        let grad = face_grad(moved_seen, face_view(ground, face), 2.0 * window.at.z / tile, window.depths.y);
        var here = face_lit(book, coord, tile, corner, depth, grad, softness);
        if here > 0.0 && has_movers(book, at) {
            here = min(here, face_lit(book, coord, tile, corner + vec2(tile, 0.0), depth, grad, softness));
        }
        let shadow = mix(here, finer, finer_share);
        let own = smoothstep(GIANT_EDGE, GIANT_FADE, inside);
        if own >= 1.0 {
            return vec2(shadow, 1.0);
        }
        finer = shadow;
        finer_share = own;
    }
    return vec2(finer, finer_share);
}
struct SquareTiles {
    still: vec3<f32>,
    movers: vec3<f32>,
}

fn square_tiles_shadow(book: Book, at: u32, square: SunSquare, tiled: SquareTiles, position: vec3<f32>, normal: vec3<f32>, crisp: f32, softness: f32) -> f32 {
    let read = square_uv(square, tiled.still.z, position, normal);
    if read.coord.x < 0.0 {
        return -1.0;
    }
    let still = square_side_lit(book, square, tiled.still, read.coord, read.depth, normal, crisp, softness);
    if still == 0.0 || !has_movers(book, at) {
        return still;
    }
    let moved = square_uv(square, tiled.movers.z, position, normal);
    if moved.coord.x < 0.0 {
        return still;
    }
    return min(still, square_side_lit(book, square, tiled.movers, moved.coord, moved.depth, normal, crisp, softness));
}

fn square_side_lit(book: Book, square: SunSquare, tile: vec3<f32>, uv: vec2<f32>, depth: f32, normal: vec3<f32>, crisp: f32, softness: f32) -> f32 {
    let texel = 2.0 * square.half_width / tile.z;
    let grad = square_grad(square, normal, texel);
    let widen = max(crisp / texel, 1.0);
    if softness <= 0.0 {
        return sharp_lit(book, uv * tile.z - 0.5, tile.z, tile.xy, depth, grad, SHARP_HALF_TEXELS * widen);
    }
    return tile_filtered(book, uv * tile.z - 0.5, tile.z, tile.xy, depth, grad, SMOOTH_TEXELS * softness * widen);
}

fn square_grad(square: SunSquare, normal: vec3<f32>, texel: f32) -> vec2<f32> {
    let faces = max(dot(normal, square.toward), 0.05);
    let across = square.right.y - square.toward.y * dot(normal, square.right) / faces;
    let down = square.up.y - square.toward.y * dot(normal, square.up) / faces;
    let cap = GRAD_CAP_TEXELS * texel / max(square.toward.y, LEAST_RISE) / SQUARE_DEPTH_UNITS;
    return clamp(vec2(-across, down) * texel / SQUARE_DEPTH_UNITS, vec2(-cap), vec2(cap));
}

fn plane_lit(book: Book, coord: vec2<f32>, side: f32, corner: vec2<f32>, depth: f32, grad: vec2<f32>) -> f32 {
    let held = clamp(coord, vec2(0.0), vec2(side - 2.0));
    let base = floor(held);
    let blend = held - base;
    // textureGather's order: (0, 1), (1, 1), (1, 0), (0, 0) from `base`.
    let across = vec4(0.0, 1.0, 1.0, 0.0) - blend.x;
    let down = vec4(1.0, 1.0, 0.0, 0.0) - blend.y;
    return quad_lit(blend, atlas_quad(book, book.side, corner + base), vec4(depth) + across * grad.x + down * grad.y);
}

const SHARP_HALF_TEXELS: f32 = 0.5;
const SHARP_RIM_TEXELS: f32 = 1.0;
const SMOOTH_TEXELS: f32 = 1.25;
const FILTER_TAPS: i32 = 24;
const GRAD_CAP_TEXELS: f32 = 16.0;

fn sharp_lit(book: Book, coord: vec2<f32>, side: f32, corner: vec2<f32>, depth: f32, grad: vec2<f32>, half: f32) -> f32 {
    var sum = plane_lit(book, coord, side, corner, depth, grad);
    var at = vec2(half + SHARP_RIM_TEXELS, 0.0);
    for (var tap = 0; tap < 4; tap++) {
        sum += plane_lit(book, coord + at, side, corner, depth + dot(at, grad), grad);
        at = vec2(-at.y, at.x);
    }
    if sum < 1e-3 || sum > 5.0 - 1e-3 {
        return select(0.0, 1.0, sum > 1.0);
    }
    var lit = 0.0;
    at = vec2(half);
    for (var tap = 0; tap < 4; tap++) {
        lit += plane_lit(book, coord + at, side, corner, depth + dot(at, grad), grad);
        at = vec2(-at.y, at.x);
    }
    return 0.25 * lit;
}

fn face_grad(seen: vec3<f32>, normal: vec3<f32>, step: f32, span: f32) -> vec2<f32> {
    let ray = seen / max(seen.z, 1e-4);
    let plane = dot(normal, seen);
    let here = length(seen);
    let across = plane_distance(plane, normal, ray + vec3(step, 0.0, 0.0)) - here;
    let down = plane_distance(plane, normal, ray - vec3(0.0, step, 0.0)) - here;
    let cap = GRAD_CAP_TEXELS * step * seen.z / span;
    return clamp(vec2(across, down) / span, vec2(-cap), vec2(cap));
}

fn plane_distance(plane: f32, normal: vec3<f32>, ray: vec3<f32>) -> f32 {
    let facing = dot(normal, ray);
    return plane / select(facing, -1e-6, abs(facing) < 1e-6) * length(ray);
}

// Fixed taps, never turned: with no temporal antialiasing a turn stays as grain.
fn tile_filtered(book: Book, coord: vec2<f32>, side: f32, corner: vec2<f32>, depth: f32, grad: vec2<f32>, radius: f32) -> f32 {
    var lit = 0.0;
    for (var tap = 0; tap < FILTER_TAPS; tap++) {
        let at = vogel_tap(tap, FILTER_TAPS) * radius;
        lit += plane_lit(book, coord + at, side, corner, depth + dot(at, grad), grad);
    }
    return lit / f32(FILTER_TAPS);
}

fn atlas_sky(book: Book, position: vec3<f32>, normal: vec3<f32>) -> f32 {
    let tiles = sun_tiles(book);
    if ((tiles >> SKY_SQUARE) & 1u) == 0u {
        return 1.0;
    }
    let sky = sun_square(book, SKY_SQUARE);
    let full = f32(tiles >> TILE_SIDE_SHIFT);
    let side = 0.5 * full;
    let corner = vec2(4.0, 7.0) * side;
    let texel = 2.0 * sky.half_width / side;
    let spread = SKY_KERNEL_TEXELS * texel;
    let moved = position + normal * spread;
    let centre = square_local(sky, moved);
    if max(abs(centre.x), abs(centre.y)) >= sky.half_width {
        return 1.0;
    }
    let depth = (sky.height - moved.y + texel) / SQUARE_DEPTH_UNITS;
    let across = cross(normal, sky.toward);
    let sloped = smoothstep(SKY_FLAT_MOST, SKY_SLOPED_LEAST, dot(across, across));
    let away = normal - sky.toward * dot(normal, sky.toward);
    let along = square_across(sky, across * (inverseSqrt(max(dot(across, across), 1e-8)) * sqrt(2.0) * spread));
    let down = square_across(sky, away * (inverseSqrt(max(dot(away, away), 1e-8)) * spread));
    let step = mix(vec2(spread, -spread), along, sloped);
    let first = mix(vec2(spread), 0.5 * (down + step), sloped);
    let second = mix(vec2(-spread), 0.5 * (down - step), sloped);
    var open = vec2(0.0);
    for (var tap = 0u; tap < select(4u, SKY_TAPS, sloped > 0.0); tap++) {
        var place = centre + select(select(second, first, tap == 2u), select(-step, step, tap == 0u), tap < 2u);
        var height = depth;
        if tap >= SKY_TAPS - 2u {
            let reach = SKY_WALL_REACHES[tap - (SKY_TAPS - 2u)] * spread;
            let rise = position + away * (inverseSqrt(max(dot(away, away), 1e-8)) * reach) + sky.toward * (reach - texel);
            place = square_local(sky, rise);
            height = (sky.height - rise.y) / SQUARE_DEPTH_UNITS;
        } else if tap >= 4u {
            place = centre + f32(tap / 2u) * select(along, -along, (tap & 1u) != 0u);
        }
        open += select(1.0, sloped, tap >= 4u) * sky_tile_tap(book, corner, side, vec2(place.x, -place.y) / (2.0 * sky.half_width) + 0.5, height);
    }
    return select(1.0, open.x / open.y, open.y > 0.0);
}

fn sky_tile_tap(book: Book, corner: vec2<f32>, side: f32, uv: vec2<f32>, depth: f32) -> vec2<f32> {
    let coord = clamp(uv * side - 0.5, vec2(0.0), vec2(side - 2.0));
    let base = floor(coord);
    let quad = atlas_quad(book, book.side, corner + base);
    let weights = quad_weights(coord - base) * select(vec4(0.0), vec4(1.0), quad < vec4(1.0));
    return vec2(dot(step(vec4(depth), quad), weights), dot(weights, vec4(1.0)));
}
