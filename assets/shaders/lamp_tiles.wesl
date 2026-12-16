import package::p2_render::sun_shadow::{SHADOW_BIAS, SHADOW_NORMAL_OFFSET, SOFT_EDGE_DISK, SOFT_EDGE_TAPS, SOFT_EDGE_UNITS, ShadowLookup, disk_turn, held_lookup, vogel_tap};
import package::p2_render::lamp_book::{Book, list_word, states_eye, states_pool};
import package::p2_render::lamp_pages::{PAGE_APRON, PAGE_CONTENT, PAGE_TEXELS, face_uv, mip_coord, mip_texel, page_of, page_pick, page_word, pages_across};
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

// The page pool: the atlas's bottom `side` rows, slots of PAGE_TEXELS with a one-texel apron.
struct PagedLamp {
    first: u32,
    levels: u32,
    position: vec3<f32>,
    radius: f32,
    distance_to: f32,
}

// `movers`: the page's overlay slot, where this frame's people, props and movers are drawn, else (-1, -1).
struct PageTexel {
    found: bool,
    at: vec2<f32>,
    low: vec2<f32>,
    level: u32,
    page: vec2<u32>,
    movers: vec2<f32>,
}

const TABLE_SLOT_BITS: u32 = 16u;
const TABLE_SLOT_MASK: u32 = 0xffffu;

// Float math, exact for whole numbers this small: a u32 divide and modulo cost dozens of instructions each.
// `rows`: the pool's height, the atlas's bottom rows.
fn slot_corner(slot: u32, side: f32, rows: f32, height: f32) -> vec2<f32> {
    let wide = floor(side / PAGE_TEXELS);
    let at = f32(slot);
    let row = floor((at + 0.5) / wide);
    return vec2(at - row * wide, row) * PAGE_TEXELS + vec2(0.0, height - rows);
}

// The tap's own page at `mip`, else the nearest coarser resident one; `coord` is in `mip`'s texels.
fn page_texel(book: Book, lamp: PagedLamp, face: u32, mip: u32, coord: vec2<f32>, side: f32) -> PageTexel {
    var level = mip;
    var at = coord;
    for (var step = 0u; step < MOST_PAGE_LEVELS; step++) {
        if level >= lamp.levels {
            break;
        }
        let page = page_of(at, lamp.levels, level);
        let held = list_word(book, page_word(lamp.first, lamp.levels, face, level, page));
        if (held & TABLE_SLOT_MASK) != 0u {
            let low = slot_corner((held & TABLE_SLOT_MASK) - 1u, side, states_pool(book).w, book.height);
            var movers = vec2(-1.0);
            if (held >> TABLE_SLOT_BITS) != 0u {
                movers = slot_corner((held >> TABLE_SLOT_BITS) - 1u, side, states_pool(book).w, book.height);
            }
            return PageTexel(true, low + PAGE_APRON + (at - vec2<f32>(page) * PAGE_CONTENT), low, level, page, movers);
        }
        level += 1u;
        at *= 0.5;
    }
    return PageTexel(false, vec2(0.0), vec2(0.0), 0u, vec2(0u), vec2(-1.0));
}

// The page's casters: the static slot's depths, the nearer of them and the overlay's where movers are drawn.
fn page_quad(book: Book, side: f32, texel: PageTexel, base: vec2<f32>) -> vec4<f32> {
    let held = atlas_quad(book, side, base);
    if texel.movers.x < 0.0 {
        return held;
    }
    return min(held, atlas_quad(book, side, base - texel.low + texel.movers));
}

fn quad_lit(blend: vec2<f32>, quad: vec4<f32>, depth: f32) -> vec2<f32> {
    let lit = step(vec4(depth), quad);
    return vec2(mix(mix(lit.w, lit.z, blend.x), mix(lit.x, lit.y, blend.x), blend.y), lit.x + lit.y + lit.z + lit.w);
}

// A tap in `held`'s own page, the same sum page_texel would make from the same table word.
fn page_spot(held: PageTexel, coord: vec2<f32>) -> vec2<f32> {
    let at = held.low + PAGE_APRON + (coord - vec2<f32>(held.page) * PAGE_CONTENT);
    return clamp(at, held.low + 1.0, held.low + PAGE_TEXELS - 1.0) - 0.5;
}

// `held`: the centre's page at `mip`; a tap inside it skips the table walk.
fn page_tap(book: Book, lamp: PagedLamp, face: u32, mip: u32, coord: vec2<f32>, side: f32, depth: f32, held: PageTexel) -> vec2<f32> {
    if all(page_of(coord, lamp.levels, mip) == held.page) {
        let spot = page_spot(held, coord);
        let base = floor(spot);
        return quad_lit(spot - base, page_quad(book, side, held, base), depth);
    }
    let texel = page_texel(book, lamp, face, mip, coord, side);
    if !texel.found {
        return vec2(1.0, 16.0);
    }
    let spot = clamp(texel.at, texel.low + 1.0, texel.low + PAGE_TEXELS - 1.0) - 0.5;
    let base = floor(spot);
    return quad_lit(spot - base, page_quad(book, side, texel, base), depth);
}

const PAGE_EDGE_LEAST_TEXELS: f32 = 0.5;
@if(SHADOW_CONTACT_HARDENING)
const PAGE_SEARCH_SHARE: f32 = 1.0;
@if(SHADOW_CONTACT_HARDENING)
const PAGE_HARDENING_SPREAD: f32 = 0.25;
const MOST_PAGE_LEVELS: u32 = 7u;

// One mip's filtered light through the pool and the mip read: -1 light when no page of the face is resident.
fn page_filtered(book: Book, lamp: PagedLamp, face: u32, wanted: u32, position: vec3<f32>, normal: vec3<f32>, tilt: f32, width: f32, side: f32, lookup: ShadowLookup) -> vec2<f32> {
    let centre = face_view(position - lamp.position, face);
    let held = page_texel(book, lamp, face, wanted, mip_coord(face_uv(centre), lamp.levels, wanted), side);
    if !held.found {
        return vec2(-1.0, 0.0);
    }
    // Bias, filter width and taps follow the mip the pool holds, which may be coarser than the one wanted.
    let mip = held.level;
    let texel_world = mip_texel(centre.z, lamp.levels, mip);
    let from_lamp = position + normal * (texel_world * SHADOW_NORMAL_OFFSET * lookup.offset) - lamp.position;
    let margin = texel_world * SHADOW_BIAS * (1.0 + 0.5 * tilt) * lookup.offset + lamp.distance_to * DEPTH_STEP;
    let seen = face_view(from_lamp, face);
    let tilted = face_view(normal, face);
    let coord = mip_coord(face_uv(seen), lamp.levels, mip);
    let span = 0.5 * PAGE_CONTENT * f32(pages_across(lamp.levels, mip));
    let half = max(width / texel_world, PAGE_EDGE_LEAST_TEXELS);
    let reach = length(seen);
    let plane = dot(tilted, seen);
    let corner_reach = LAMP_SETTLE_SHARE * half;
    var settled = vec2(0.0);
    for (var corner = 0; corner < 4; corner++) {
        let by = vec2(select(-corner_reach, corner_reach, corner == 1 || corner == 2), select(-corner_reach, corner_reach, corner % 2 == 1));
        settled += page_tap(book, lamp, face, mip, coord + by, side, receiver_depth(seen, tilted, reach, plane, by, span, texel_world, margin, lamp.radius), held);
        if corner == 1 && settled.y > 0.5 && settled.y < 7.5 {
            break;
        }
    }
    let level = f32(mip);
    if settled.y < 0.5 || settled.y > 15.5 {
        return vec2(settled.x * 0.25, level);
    }
    var lit = 0.0;
    for (var tap = 0; tap < SOFT_EDGE_TAPS; tap++) {
        let by = SOFT_EDGE_DISK[tap] * half;
        lit += page_tap(book, lamp, face, mip, coord + by, side, receiver_depth(seen, tilted, reach, plane, by, span, texel_world, margin, lamp.radius), held).x;
    }
    return vec2(lit / f32(SOFT_EDGE_TAPS), level);
}

// Contact hardening: the mean depth of the casters around the point, by the same fixed disk at the widest radius,
// sets the edge's width: sharp where the caster touches, up to the row's radius as it rises away.
@if(SHADOW_CONTACT_HARDENING)
fn hardened_width(book: Book, lamp: PagedLamp, face: u32, position: vec3<f32>, footprint: f32, widest: f32, side: f32) -> f32 {
    let from_lamp = position - lamp.position;
    let seen = face_view(from_lamp, face);
    let pick = page_pick(seen.z, lamp.levels, footprint, widest);
    let texel_world = mip_texel(seen.z, lamp.levels, pick.mip);
    let coord = mip_coord(face_uv(seen), lamp.levels, pick.mip);
    let receiver = length(from_lamp) / lamp.radius;
    let half = widest * PAGE_SEARCH_SHARE / texel_world;
    var blockers = 0.0;
    var count = 0.0;
    for (var tap = 0; tap < SOFT_EDGE_TAPS; tap++) {
        let texel = page_texel(book, lamp, face, pick.mip, coord + SOFT_EDGE_DISK[tap] * half, side);
        if !texel.found {
            continue;
        }
        let spot = clamp(texel.at, texel.low + 1.0, texel.low + PAGE_TEXELS - 1.0) - 0.5;
        let quad = page_quad(book, side, texel, floor(spot));
        let closer = step(quad, vec4(receiver * (1.0 - DEPTH_STEP)));
        blockers += dot(quad, closer);
        count += dot(closer, vec4(1.0));
    }
    if count <= 0.0 {
        return 0.0;
    }
    let blocker = blockers / count;
    return widest * saturate((receiver - blocker) / max(blocker * PAGE_HARDENING_SPREAD, 1e-4));
}

// A lamp's wall shadow through the page pool, or -1 when the pool holds none of its pages yet.
fn page_shadow(book: Book, lamp: PagedLamp, position: vec3<f32>, normal: vec3<f32>, tilt: f32, side: f32, lookup: ShadowLookup) -> f32 {
    let pool = states_pool(book);
    let face = cube_face(position - lamp.position);
    let along = face_view(position - lamp.position, face).z;
    let footprint = distance(position, states_eye(book).xyz) * pool.x;
    var width = pool.y;
@if(SHADOW_CONTACT_HARDENING) {
    if pool.z > 0.5 {
        width = hardened_width(book, lamp, face, position, footprint, pool.y, side);
    }
}
    let pick = page_pick(along, lamp.levels, footprint, width);
    // One filter call site in a loop, not two inlined copies: the blend band's second filter reuses its registers.
    var finer = -1.0;
    var mip = pick.mip;
    for (var round = 0u; round < 2u; round++) {
        let lit = page_filtered(book, lamp, face, mip, position, normal, tilt, width, side, lookup);
        // A second round that fell back past the next mip would fade a far coarser page in: keep the finer one.
        if round == 1u {
            return select(mix(finer, lit.x, pick.blend), finer, lit.x < 0.0 || lit.y > f32(pick.mip + 1u));
        }
        // A finer mip that fell back to a coarser page read what the blend's second filter would.
        if lit.x < 0.0 || pick.blend <= 0.0 || lit.y > f32(pick.mip) {
            return lit.x;
        }
        finer = lit.x;
        mip += 1u;
    }
    return finer;
}

const PAGE_VIEW_COLORS: array<vec3<f32>, 7> = array<vec3<f32>, 7>(
    vec3(0.1, 0.9, 0.2),
    vec3(0.2, 0.8, 0.9),
    vec3(0.3, 0.4, 1.0),
    vec3(0.7, 0.3, 1.0),
    vec3(1.0, 0.3, 0.7),
    vec3(1.0, 0.6, 0.2),
    vec3(1.0, 1.0, 0.3),
);

// The lamp pages view: the read page's mip by hue (green finest), alternate texels darker so the texel size shows,
// red stripes where the picked mip waits for its page, dark red on a plain face, blue for a lamp without pages.
fn page_view(book: Book, lamp: PagedLamp, position: vec3<f32>, side: f32) -> vec3<f32> {
    if lamp.levels == 0u || states_pool(book).w < 0.5 {
        return vec3(0.1, 0.2, 0.9);
    }
    let pool = states_pool(book);
    let from_lamp = position - lamp.position;
    let face = cube_face(from_lamp);
    let seen = face_view(from_lamp, face);
    let pick = page_pick(seen.z, lamp.levels, distance(position, states_eye(book).xyz) * pool.x, pool.y);
    let coord = mip_coord(face_uv(seen), lamp.levels, pick.mip);
    let texel = page_texel(book, lamp, face, pick.mip, coord, side);
    if !texel.found {
        return vec3(0.4, 0.05, 0.05);
    }
    let even = ((i32(floor(texel.at.x)) + i32(floor(texel.at.y))) & 1) == 0;
    var shown = PAGE_VIEW_COLORS[min(texel.level, 6u)] * select(0.45, 1.0, even);
    let stripe = (i32(floor((texel.at.x + texel.at.y) * 0.25)) & 1) == 0;
    if texel.level > pick.mip && stripe {
        shown = vec3(0.9, 0.1, 0.1);
    }
    return shown;
}
