import package::p2_render::shadow_common::{
    LAST_LEVEL_FADE_FROM, LAST_LEVEL_FADE_TO, LEVEL_FADE_FROM, LEVEL_USABLE, SHADOW_BIAS, SHADOW_NORMAL_OFFSET, SKY_FLAT_MOST, SKY_KERNEL_TEXELS, SKY_SLOPED_LEAST, SKY_WALL_ALONG, SKY_WALL_REACHES,
    SOFT_EDGE_UNITS, shadow_tilt, vogel_tap,
};
import package::p2_render::lamp_book::{Book, SKY_SQUARE, SunSquare, giant_of, giant_window, lamp_place, lamp_shadow, lamp_tile, light_scale, square_local, states_eye, sun_square, sun_tiles};
@if(LAMP_PASS_BINDINGS)
import package::p2_render::lamp_book::{pass_atlas, pass_atlas_sampler};
@if(P2_PARTICLE_LEVELS)
import package::p2_render::lamp_book::{particle_pool, particle_pool_sampler};
import bevy_pbr::render::pbr_bindings;
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

const DEPTH_STEP: f32 = 0.001;
const SHARP_EDGE: vec2<f32> = vec2(0.35, 0.65);

fn atlas_quad(book: Book, side: f32, corner: vec2<f32>) -> vec4<f32> {
    let at = (corner + 1.0) / vec2(side, book.height);
@if(LAMP_PASS_BINDINGS) {
    return textureGather(0, pass_atlas, pass_atlas_sampler, at);
}
@elif(P2_PARTICLE_LEVELS) {
    return textureGather(0, particle_pool, particle_pool_sampler, at);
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

fn quad_lit(blend: vec2<f32>, quad: vec4<f32>, depths: vec4<f32>) -> vec2<f32> {
    let lit = step(depths, quad);
    return vec2(mix(mix(lit.w, lit.z, blend.x), mix(lit.x, lit.y, blend.x), blend.y), lit.x + lit.y + lit.z + lit.w);
}

// A tap's bilinear weights of its four texels, in textureGather's order.
fn quad_weights(blend: vec2<f32>) -> vec4<f32> {
    return vec4((1.0 - blend.x) * blend.y, blend.x * blend.y, blend.x * (1.0 - blend.y), (1.0 - blend.x) * (1.0 - blend.y));
}

fn quad_casters(quad: vec4<f32>, depths: vec4<f32>, weights: vec4<f32>) -> vec2<f32> {
    let closer = vec4(1.0) - step(depths, quad);
    return vec2(dot(weights * closer, quad), dot(weights, closer));
}

// Mirrors `lamps/sun_squares.rs`.
const SQUARE_DEPTH_UNITS: f32 = 65536.0;
// The sun's size as the widening of an edge a unit of a caster's height at Realistic Shadow softness.
const SUN_SPREAD: f32 = 0.02;
const LEAST_RISE: f32 = 0.05;

fn square_across(square: SunSquare, v: vec3<f32>) -> vec2<f32> {
    return vec2(dot(v, square.right), dot(v, square.up));
}

// `blend` toward the next square, `fade` toward lit past the last one's reach.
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
    for (var round = 0u; round < rounds; round++) {
        let sun = square_atlas_shadow(book, select(pick.best, pick.next, round > 0u), position, normal);
        if round == 0u {
            finer = sun;
        } else {
            coarser = sun;
        }
    }
    return mix(mix(finer, coarser, pick.blend), 1.0, pick.fade);
}

fn pool_sun(book: Book, position: vec3<f32>, normal: vec3<f32>) -> f32 {
    return picked_sun(book, sun_pick(book, position, states_eye(book).xyz), position, normal);
}

// The sky map's diagonal four, two along a wall for each step past the first, and two rising from it.
const SKY_TAPS: u32 = 2u * u32(SKY_WALL_ALONG) + 4u;

// The lamp's shadow read from its cube atlas tile: one gather, the bilinear compare sharpened. Lit where the lamp holds
// no tile or the point lies past its reach. A face's tile maps the face's 90 degrees edge to edge, faces 0-2 on the
// tile's top row.
fn cube_atlas_shadow(book: Book, owner: u32, position: vec3<f32>, ground: vec3<f32>) -> f32 {
    let tile = lamp_tile(book, owner);
    let held = lamp_shadow(book, owner);
    let from_owner = position - lamp_place(book, owner).xyz;
    let distance_to = length(from_owner);
    if distance_to >= held.reach {
        return 1.0;
    }
    let size = held.size * light_scale(book);
    let giant = giant_of(book, owner);
    if giant < GIANTS {
        let near = giant_shadow(book, giant, from_owner, ground, size);
        if near >= 0.0 {
            return near;
        }
    }
    if tile.z == 0u {
        return 1.0;
    }
    let side = f32(tile.z);
    let toward = -from_owner / max(distance_to, 1e-4);
    let texel = 2.0 * abs(face_view(from_owner, cube_face(from_owner)).z) / side;
    let tilt = shadow_tilt(ground, toward);
    let moved = from_owner + ground * (texel * SHADOW_NORMAL_OFFSET);
    let face = cube_face(moved);
    let coord = face_uv(face_view(moved, face)) * side - 0.5;
    let corner = vec2<f32>(tile.xy) + vec2(f32(face % 3u), f32(face / 3u)) * side;
    let margin = texel * SHADOW_BIAS * (1.0 + 0.5 * tilt) + length(moved) * DEPTH_STEP;
    return face_lit(book, coord, side, corner, (length(moved) - margin) / held.reach, texel, size, vec2(0.0, held.reach));
}

// A lamp's lit share at texel `coord` of a face tile: with no light size the bilinear compare sharpened, the edge
// following the interpolated contour across the texels, crisp and without stair steps where a texel spans several
// pixels; else the edge a light `size` across casts, S x (receiver - blocker) / blocker wide, filtered half that.
// `depth` and the casters' depths run from `depths.x` over `depths.y` world units.
fn face_lit(book: Book, coord: vec2<f32>, side: f32, corner: vec2<f32>, depth: f32, texel: f32, size: f32, depths: vec2<f32>) -> f32 {
    if size <= 0.0 {
        return smoothstep(SHARP_EDGE.x, SHARP_EDGE.y, tile_lit(book, coord, side, corner, vec4(depth)));
    }
    let found = tile_casters(book, coord, side, corner, depth, min(0.5 * size / texel, ATLAS_EDGE_MOST_TEXELS));
    if found.y <= 0.0 || found.y >= f32(4 * SEARCH_TAPS) {
        return select(0.0, 1.0, found.y <= 0.0);
    }
    let blocker = found.x / found.y * depths.y + depths.x;
    let radius = 0.5 * size * (depth * depths.y + depths.x - blocker) / max(blocker, 1.0) / texel;
    return tile_filtered(book, coord, side, corner, depth, clamp(radius, 0.5, ATLAS_EDGE_MOST_TEXELS));
}
// The sun's shadow from level square `at`'s atlas tiles: its static tile and its half as wide mover tile in the row
// under them, the darker of the two. Not sharpened as a lamp's: a low sun stretches a texel over many pixels, where a
// sharpened edge shows its steps. Lit where the square's tiles are not drawn or the point lies off the square. A tile
// stores a caster's height under the square's anchor in `SQUARE_DEPTH_UNITS`.
fn square_atlas_shadow(book: Book, at: u32, position: vec3<f32>, normal: vec3<f32>) -> f32 {
    let tiles = sun_tiles(book);
    if ((tiles >> at) & 1u) == 0u {
        return 1.0;
    }
    let side = f32(tiles >> TILE_SIDE_SHIFT);
    let tiled = SquareTiles(vec3(f32(at) * side, 0.0, side), vec3(f32(at) * side * 0.5, side, 0.5 * side));
    let shadow = square_tiles_shadow(book, sun_square(book, at), tiled, position, normal, SUN_SPREAD * light_scale(book));
    return select(shadow, 1.0, shadow < 0.0);
}

// The sun's level squares and the sky's are the first; each giant lamp's squares, finest first, follow.
const GIANTS: u32 = 1u;
const GIANT_LEVELS: u32 = 3u;
// A giant's window is read this share of its width in from its edges, mixed into the next coarser out to GIANT_FADE.
const GIANT_EDGE: f32 = 0.03;
const GIANT_FADE: f32 = 0.12;
const TILE_SIDE_SHIFT: u32 = 12u;

// A giant lamp's shadow from its face windows around the eye, the finer first, each mixed into the next coarser across
// the band at its edges so no window's border shows: each window's static tile and mover tile side by side, a level
// square's side each, four to a row in the two rows under the level squares' mover tiles (`giant_tile` of
// `lamps/mover_pass.rs`). A window's depths run from its own start over its own span. -1 where no window holds the point.
fn giant_shadow(book: Book, giant: u32, from_owner: vec3<f32>, ground: vec3<f32>, size: f32) -> f32 {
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
        let uv = (face_uv(face_view(moved, face)) - window.at.xy) / window.at.z + 0.5;
        let inside = min(min(uv.x, uv.y), min(1.0 - uv.x, 1.0 - uv.y));
        if inside <= GIANT_EDGE {
            continue;
        }
        // Past the texel's slope, R16F's own step: two of its 10-bit mantissa at the stored depth.
        let along = length(moved) - window.depths.x;
        let margin = texel * SHADOW_BIAS * (1.0 + 0.5 * shadow_tilt(ground, -normalize(from_owner))) + (abs(along) + window.depths.y / 1024.0) / 512.0;
        let depth = (along - margin) / window.depths.y;
        let slot = 2u * (at - SKY_SQUARE - 1u);
        let corner = vec2(f32(slot % 4u), 1.5 + f32(slot / 4u)) * tile;
        let coord = uv * tile - 0.5;
        let spans = window.depths.xy;
        let here = min(face_lit(book, coord, tile, corner, depth, texel, size, spans), face_lit(book, coord, tile, corner + vec2(tile, 0.0), depth, texel, size, spans));
        let shadow = mix(here, finer, finer_share);
        let own = smoothstep(GIANT_EDGE, GIANT_FADE, inside);
        if own >= 1.0 {
            return shadow;
        }
        finer = shadow;
        finer_share = own;
    }
    return select(-1.0, finer, finer_share > 0.0);
}
struct SquareTiles {
    still: vec3<f32>,
    movers: vec3<f32>,
}

// The shadow from a square's static and mover tiles, the darker of the two; -1 where the point lies off the square. A
// tile stores a caster's height under the square's anchor in `SQUARE_DEPTH_UNITS`.
fn square_tiles_shadow(book: Book, square: SunSquare, tiled: SquareTiles, position: vec3<f32>, normal: vec3<f32>, spread: f32) -> f32 {
    let texel = 2.0 * square.half_width / tiled.still.z;
    let tilt = shadow_tilt(normal, square.toward);
    let moved = position + normal * (texel * SHADOW_NORMAL_OFFSET);
    let local = square_local(square, moved);
    let uv = vec2(local.x, -local.y) / (2.0 * square.half_width) + 0.5;
    if any(uv <= vec2(0.0)) || any(uv >= vec2(1.0)) {
        return -1.0;
    }
    let rise = max(square.toward.y, LEAST_RISE);
    let depth = (square.height - moved.y - texel * SHADOW_BIAS * (1.0 + 0.5 * tilt) / rise) / SQUARE_DEPTH_UNITS;
    let edge = SquareEdge(depth, 2.0 * square.half_width, SQUARE_DEPTH_UNITS / rise, spread);
    return min(square_tile_lit(book, uv, tiled.still.z, tiled.still.xy, edge), square_tile_lit(book, uv, tiled.movers.z, tiled.movers.xy, edge));
}

// A point read on a sun square's tiles: its depth term, the square's width, the world units along the ray a unit of depth
// spans, and the edge's widening a unit of the gap to its caster, 0 for a hard edge.
struct SquareEdge {
    depth: f32,
    width: f32,
    units: f32,
    spread: f32,
}

// A caster this far over the point still widens its edge: the blocker search's reach past the least soft edge.
const SUN_SEARCH_GAP: f32 = 512.0;

// The lit share at `uv` across a square tile `side` texels wide with its corner at `corner`: the bilinear compare, or
// with a spread the edge the sun's width casts from the casters found over the point.
fn square_tile_lit(book: Book, uv: vec2<f32>, side: f32, corner: vec2<f32>, edge: SquareEdge) -> f32 {
    let coord = uv * side - 0.5;
    if edge.spread <= 0.0 {
        return tile_lit(book, coord, side, corner, vec4(edge.depth));
    }
    let texel = edge.width / side;
    let found = tile_casters(book, coord, side, corner, edge.depth, min((SOFT_EDGE_UNITS + edge.spread * SUN_SEARCH_GAP) / texel, ATLAS_EDGE_MOST_TEXELS));
    if found.y <= 0.0 || found.y >= f32(4 * SEARCH_TAPS) {
        return select(0.0, 1.0, found.y <= 0.0);
    }
    let radius = (SOFT_EDGE_UNITS + edge.spread * (edge.depth - found.x / found.y) * edge.units) / texel;
    return tile_filtered(book, coord, side, corner, edge.depth, clamp(radius, 0.5, ATLAS_EDGE_MOST_TEXELS));
}

fn tile_lit(book: Book, coord: vec2<f32>, side: f32, corner: vec2<f32>, depth: vec4<f32>) -> f32 {
    let held = clamp(coord, vec2(0.0), vec2(side - 2.0));
    let base = floor(held);
    return quad_lit(held - base, atlas_quad(book, book.side, corner + base), depth).x;
}

// The most texels a soft edge reaches: past it the fixed taps show copies of the edge.
const ATLAS_EDGE_MOST_TEXELS: f32 = 12.0;
const SEARCH_TAPS: i32 = 8;
const FILTER_TAPS: i32 = 24;

fn tile_casters(book: Book, coord: vec2<f32>, side: f32, corner: vec2<f32>, depth: f32, search: f32) -> vec2<f32> {
    var found = vec2(0.0);
    for (var tap = 0; tap < SEARCH_TAPS; tap++) {
        let held = clamp(coord + vogel_tap(tap, SEARCH_TAPS) * search, vec2(0.0), vec2(side - 2.0));
        found += quad_casters(atlas_quad(book, book.side, corner + floor(held)), vec4(depth), vec4(1.0));
    }
    return found;
}

// Fixed taps, never turned: with no temporal antialiasing a turn stays as grain.
fn tile_filtered(book: Book, coord: vec2<f32>, side: f32, corner: vec2<f32>, depth: f32, radius: f32) -> f32 {
    var lit = 0.0;
    for (var tap = 0; tap < FILTER_TAPS; tap++) {
        lit += tile_lit(book, coord + vogel_tap(tap, FILTER_TAPS) * radius, side, corner, vec4(depth));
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
    let corner = vec2(2.0 * full, full);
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
