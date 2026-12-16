import package::p2_render::shadow_common::{
    LAST_LEVEL_FADE_FROM, LAST_LEVEL_FADE_TO, LEVEL_FADE_FROM, LEVEL_USABLE, SHADOW_BIAS, SHADOW_NORMAL_OFFSET, SHADOW_NORMAL_OFFSET_MOST, SKY_FLAT_MOST, SKY_KERNEL_TEXELS, SKY_SLOPED_LEAST, SKY_WALL_ALONG,
    SKY_WALL_REACHES, SOFT_EDGE_DISK, SOFT_EDGE_MOST_TEXELS, SOFT_EDGE_TAPS, SOFT_EDGE_UNITS, ShadowLookup, shadow_tilt, world_lookup,
};
import package::p2_render::lamp_book::{Book, PoolParams, SKY_SQUARE, SunSquare, lamp_pages, lamp_place, lamp_shadow, list_word, overlay_of, pool_params, square_local, states_eye, sun_square};
import package::p2_render::lamp_pages::{
    BOUNDS_TEXELS, PAGE_APRON, PAGE_CONTENT, PAGE_TEXELS, UNDRAWN_BOUNDS, WORD_MIP, WORD_MIP_SHIFT, WORD_PRESENT, WORD_SLOT, capped_pick, face_uv, grazed_footprint, mip_coord, mip_texel, page_of, page_pick, page_word,
    pages_across,
};
@if(LAMP_PASS_BINDINGS)
import package::p2_render::lamp_book::{pass_atlas, pass_atlas_sampler};
@if(P2_PARTICLE_LEVELS)
import package::p2_render::lamp_book::{particle_pool, particle_pool_sampler};
import bevy_pbr::render::pbr_bindings;
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

@if(PAGE_BOUNDS) {
@group(1) @binding(16) var page_bounds: texture_2d<u32>;
}

const DEPTH_STEP: f32 = 0.001;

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

// A filter under about 1.5 texels shows the texel grid as stair steps where the light grazes the surface, a lamp's
// or the sun's.
const EDGE_LEAST_TEXELS: f32 = 1.5;
// Off whole texels, so the settle's and the search's quads never change texels on the same lines.
const LAMP_SETTLE_SHARE: f32 = 0.98;
// A lamp's receiving plane extrapolates at most this many texels of depth a texel across, the more the steeper it is lit.
const LAMP_SLOPE_PER_TILT: f32 = 1.25;
const LAMP_SLOPE_MOST: f32 = 4.0;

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

// `step`: the point's depth over half the face's width in texels; `most`: the farthest the plane moves a texel over.
fn receiver_depth(seen: vec3<f32>, normal: vec3<f32>, reach: f32, plane: f32, by: vec2<f32>, step: f32, most: f32, margin: f32, radius: f32) -> f32 {
    let ray = vec3(seen.x + by.x * step, seen.y - by.y * step, seen.z);
    let slope = dot(normal, ray);
    var along = reach;
    if abs(slope) > 1e-6 {
        along = plane / slope * length(ray);
    }
    let moved = most * length(by);
    return (clamp(along, reach - moved, reach + moved) - margin) / radius;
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

// The page pool fills the atlas: slots of PAGE_TEXELS with a one-texel apron.
// `size`: the light's size the shadow's edges are cast from, in world units. A sun `square` reads a stored depth
// as `radius` units along its rays, `size` bounds its edges' width and `spread` widens them a unit of a caster's height.
struct PagedLamp {
    first: u32,
    levels: u32,
    position: vec3<f32>,
    radius: f32,
    distance_to: f32,
    size: f32,
    square: bool,
    spread: f32,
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

// The page the pool holds for a point: its table word, its overlay slot and the mip it holds.
struct PageFrame {
    word: u32,
    overlay: u32,
    level: u32,
}

// The tap's own page at `mip`, else the nearest coarser resident one, as its table word names it; `coord` is in
// `mip`'s texels.
fn page_frame(book: Book, lamp: PagedLamp, face: u32, mip: u32, coord: vec2<f32>) -> PageFrame {
    let word = list_word(book, page_word(lamp.first, lamp.levels, face, mip, page_of(coord, lamp.levels, mip)));
    if (word & WORD_PRESENT) == 0u {
        return PageFrame(word, 0u, 0u);
    }
    return PageFrame(word, overlay_of(book, word & WORD_SLOT), (word >> WORD_MIP_SHIFT) & WORD_MIP);
}

// A held page's texel at `at`, in its own mip's texels.
fn frame_texel(frame: PageFrame, at: vec2<f32>, levels: u32, side: f32) -> PageTexel {
    if (frame.word & WORD_PRESENT) == 0u {
        return PageTexel(false, vec2(0.0), vec2(0.0), 0u, vec2(0u), vec2(-1.0));
    }
    let page = page_of(at, levels, frame.level);
    // The static and overlay slots' corners; the pool's slots across are a power of two.
    let across = u32(side / PAGE_TEXELS);
    let slots = vec2(frame.word & WORD_SLOT, max(frame.overlay, 1u) - 1u);
    let column = vec2<f32>(slots & vec2(across - 1u)) * PAGE_TEXELS;
    let row = vec2<f32>(slots >> vec2(countTrailingZeros(across))) * PAGE_TEXELS;
    let low = vec2(column.x, row.x);
    let movers = select(vec2(-1.0), vec2(column.y, row.y), frame.overlay != 0u);
    return PageTexel(true, low + PAGE_APRON + (at - vec2<f32>(page) * PAGE_CONTENT), low, frame.level, page, movers);
}

fn page_texel(book: Book, lamp: PagedLamp, face: u32, mip: u32, coord: vec2<f32>, side: f32) -> PageTexel {
    let frame = page_frame(book, lamp, face, mip, coord);
    return frame_texel(frame, ldexp(coord, vec2(i32(mip) - i32(frame.level))), lamp.levels, side);
}

// The page's casters: the static slot's depths, the nearer of them and the overlay's where movers are drawn.
fn page_quad(book: Book, side: f32, texel: PageTexel, base: vec2<f32>) -> vec4<f32> {
    let held = atlas_quad(book, side, base);
    if texel.movers.x < 0.0 {
        return held;
    }
    return min(held, atlas_quad(book, side, base - texel.low + texel.movers));
}

fn quad_lit(blend: vec2<f32>, quad: vec4<f32>, depths: vec4<f32>) -> vec2<f32> {
    let lit = step(depths, quad);
    return vec2(mix(mix(lit.w, lit.z, blend.x), mix(lit.x, lit.y, blend.x), blend.y), lit.x + lit.y + lit.z + lit.w);
}

// A tap's bilinear weights of its four texels, in textureGather's order.
fn quad_weights(blend: vec2<f32>) -> vec4<f32> {
    return vec4((1.0 - blend.x) * blend.y, blend.x * blend.y, blend.x * (1.0 - blend.y), (1.0 - blend.x) * (1.0 - blend.y));
}

// The receiving plane's depth at each of a tap's four texels: `depth` at the tap, `rate` more a texel across and down.
fn quad_depths(blend: vec2<f32>, depth: f32, rate: vec2<f32>) -> vec4<f32> {
    return depth - dot(rate, blend) + vec4(rate.y, rate.x + rate.y, rate.x, 0.0);
}

// A tap in `held`'s own page, the same sum page_texel would make from the same table word.
fn page_spot(held: PageTexel, coord: vec2<f32>) -> vec2<f32> {
    let at = held.low + PAGE_APRON + (coord - vec2<f32>(held.page) * PAGE_CONTENT);
    return clamp(at, held.low + 1.0, held.low + PAGE_TEXELS - 1.0) - 0.5;
}

// The four texels around a tap and the tap's place among them; `found` false where the pool holds no page. `shift`: in
// the tap's mip texels, how far a tap past its face's edge was moved onto its page's last texels, which its tested depth
// follows, so the plane is not compared against a texel it does not lie over.
struct TapQuad {
    found: bool,
    blend: vec2<f32>,
    quad: vec4<f32>,
    shift: vec2<f32>,
}

// `held`: the centre's page at `mip`; a tap inside it skips the table read.
fn tap_quad(book: Book, lamp: PagedLamp, face: u32, mip: u32, coord: vec2<f32>, side: f32, held: PageTexel) -> TapQuad {
    var texel = held;
    var at = vec2(0.0);
    if all(page_of(coord, lamp.levels, mip) == held.page) {
        at = held.low + PAGE_APRON + (coord - vec2<f32>(held.page) * PAGE_CONTENT);
    } else {
        texel = page_texel(book, lamp, face, mip, coord, side);
        if !texel.found {
            return TapQuad(false, vec2(0.0), vec4(1.0), vec2(0.0));
        }
        at = texel.at;
    }
    let spot = clamp(at, texel.low + 1.0, texel.low + PAGE_TEXELS - 1.0) - 0.5;
    let base = floor(spot);
    return TapQuad(true, spot - base, page_quad(book, side, texel, base), (spot + 0.5 - at) * exp2(f32(texel.level) - f32(mip)));
}

// A held page set up for taps around a point: the point's texel, its receiving plane and its bias. Bias and taps
// follow the mip the pool holds, which may be coarser than the one wanted.
// `step`: how far a tap one texel over turns the ray, the point's depth over half the mip's width in texels.
// A square's `reach` is the point's depth along the rays. `rate`: the stored depth's change a texel across and down;
// `most`: the farthest a lamp's plane moves a texel over, 0 for a square.
struct PageTaps {
    held: PageTexel,
    texel_world: f32,
    seen: vec3<f32>,
    tilted: vec3<f32>,
    coord: vec2<f32>,
    step: f32,
    reach: f32,
    plane: f32,
    margin: f32,
    rate: vec2<f32>,
    most: f32,
}

// The point and its normal as one cube face sees them, shared by every frame of the face: the normal offset only moves
// the point along `tilted`, by `offset` for every frame. A square sees the point from its middle with its half width as
// the depth: `depth` is the point's depth along the rays, changing by `depth_rate` a unit along the normal and by
// `slope` a unit across and up.
struct FacePoint {
    face: u32,
    centre: vec3<f32>,
    tilted: vec3<f32>,
    tilt: f32,
    depth: f32,
    depth_rate: f32,
    slope: vec2<f32>,
    offset: f32,
}

// Per pixel, the same for every lamp: the pixel's footprint, whether the lamp gives enough of the pixel's light for its
// penumbra to show, and the pool's parameters.
struct PixelShadow {
    footprint: f32,
    search: bool,
    // A lamp faint beside the pixel's brightest: its shadow shows too little for the edge search and the filter.
    faint: bool,
    pool: PoolParams,
}

// A point as one face of an owner's pages sees it, ready for `paged_shadow`: no levels where the pages hold no
// casters for it.
struct PagedPoint {
    lamp: PagedLamp,
    at: FacePoint,
    pixel: PixelShadow,
}

// Built where each filter reads it, so only the held pages' words stay live between them.
fn page_taps(lamp: PagedLamp, at: FacePoint, frame: PageFrame, side: f32, lookup: ShadowLookup) -> PageTaps {
    let held = frame_texel(frame, mip_coord(face_uv(at.centre), lamp.levels, frame.level), lamp.levels, side);
    let texel_world = mip_texel(at.centre.z, lamp.levels, held.level);
    let seen = at.centre + at.tilted * at.offset;
    let reach = select(length(seen), at.depth + at.depth_rate * at.offset, lamp.square);
    let margin = texel_world * SHADOW_BIAS * (1.0 + 0.5 * at.tilt) * lookup.offset + lamp.distance_to * DEPTH_STEP;
    let span = 0.5 * PAGE_CONTENT * f32(pages_across(lamp.levels, held.level));
    let step = seen.z / span;
    let plane = dot(at.tilted, seen);
    var rate = at.slope * vec2(texel_world, -texel_world) / lamp.radius;
    var most = 0.0;
    if !lamp.square {
        // The plane's depth change a texel over at the point, the ray's turn along it, no more than the slope limit.
        most = texel_world * clamp(LAMP_SLOPE_PER_TILT * at.tilt, 1.0, LAMP_SLOPE_MOST);
        let turn = seen.xy / reach - at.tilted.xy * (reach / plane);
        let limit = vec2(most / lamp.radius);
        rate = select(vec2(0.0), clamp(step * vec2(turn.x, -turn.y) / lamp.radius, -limit, limit), abs(plane) > 1e-6);
    }
    return PageTaps(held, texel_world, seen, at.tilted, mip_coord(face_uv(seen), lamp.levels, held.level), step, reach, plane, margin, rate, most);
}

// The receiving plane's depth at a tap `by` texels from the point.
fn frame_depth(lamp: PagedLamp, frame: PageTaps, by: vec2<f32>) -> f32 {
    if lamp.square {
        return (frame.reach - frame.margin) / lamp.radius + dot(frame.rate, by);
    }
    return receiver_depth(frame.seen, frame.tilted, frame.reach, frame.plane, by, frame.step, frame.most, frame.margin, lamp.radius);
}

// A tap's light and its lit texels, each texel tested at the plane's depth there; a tap past the pool's pages is lit.
fn frame_tap(book: Book, lamp: PagedLamp, face: u32, frame: PageTaps, by: vec2<f32>, side: f32) -> vec2<f32> {
    let tap = tap_quad(book, lamp, face, frame.held.level, frame.coord + by, side, frame.held);
    if !tap.found {
        return vec2(1.0, 4.0);
    }
    return quad_lit(tap.blend, tap.quad, quad_depths(tap.blend, frame_depth(lamp, frame, by + tap.shift), frame.rate));
}

// The search reads a mip whose texel is a quarter to half the light's size, so its quads reach about the filter's width.
const SEARCH_SHARE: f32 = 1.0;
// Past the coarsest mip a wide light's disk would spread twelve taps over many texels and read as grain.
const PAGE_EDGE_MOST_TEXELS: f32 = 4.0;
const SETTLE_QUADS: i32 = 5;
// The farthest any settle, search or filter tap lies from the point, in its mip's texels.
const FARTHEST_TAP: f32 = LAMP_SETTLE_SHARE * PAGE_EDGE_MOST_TEXELS;

// A quad at the point and four at `reach` texels around it: their light summed in x, their lit texels counted in y
// (20 all lit, 0 all shaded). Two quads that already disagree end the count early.
fn frame_settle(book: Book, lamp: PagedLamp, face: u32, frame: PageTaps, reach: f32, side: f32) -> vec2<f32> {
    var settled = vec2(0.0);
    for (var corner = 0; corner < SETTLE_QUADS; corner++) {
        settled += frame_tap(book, lamp, face, frame, settle_corner(corner, reach), side);
        if corner == 1 && settled.y > 0.5 && settled.y < 7.5 {
            break;
        }
    }
    return settled;
}

// Quad 0 at the point, then the four corners.
fn settle_corner(corner: i32, reach: f32) -> vec2<f32> {
    let diagonal = corner - 1;
    let at = vec2(select(-reach, reach, diagonal == 1 || diagonal == 2), select(-reach, reach, diagonal % 2 == 1));
    return select(at, vec2(0.0), corner == 0);
}

// The caster search over the settle's quads, each texel weighed as the tap's bilinear filter weighs it: the lit weight
// in x, and over the same texels the casters' weighted depth sum in y and weight in z.
fn search_settle(book: Book, lamp: PagedLamp, face: u32, frame: PageTaps, reach: f32, side: f32) -> vec3<f32> {
    var found = vec3(0.0);
    for (var corner = 0; corner < SETTLE_QUADS; corner++) {
        let by = settle_corner(corner, reach);
        let tap = tap_quad(book, lamp, face, frame.held.level, frame.coord + by, side, frame.held);
        let weights = quad_weights(tap.blend);
        let casters = select(vec2(0.0), quad_casters(tap.quad, quad_depths(tap.blend, frame_depth(lamp, frame, by + tap.shift), frame.rate), weights), tap.found);
        found += vec3(select(1.0, dot(weights, vec4(1.0)) - casters.y, tap.found), casters);
    }
    return found;
}

// One mip's filtered light through the pool and the mip read.
// `width`: the filter's radius in world units.
fn page_filtered(book: Book, lamp: PagedLamp, face: u32, frame: PageTaps, width: f32, side: f32) -> vec2<f32> {
    let half = clamp(width / frame.texel_world, EDGE_LEAST_TEXELS, PAGE_EDGE_MOST_TEXELS);
    let settled = frame_settle(book, lamp, face, frame, LAMP_SETTLE_SHARE * half, side);
    let level = f32(frame.held.level);
    if settled.y < 0.5 || settled.y > f32(4 * SETTLE_QUADS) - 0.5 {
        return vec2(settled.x / f32(SETTLE_QUADS), level);
    }
    var lit = 0.0;
    for (var tap = 0; tap < SOFT_EDGE_TAPS; tap++) {
        lit += frame_tap(book, lamp, face, frame, SOFT_EDGE_DISK[tap] * half, side).x;
    }
    return vec2(lit / f32(SOFT_EDGE_TAPS), level);
}

fn quad_casters(quad: vec4<f32>, depths: vec4<f32>, weights: vec4<f32>) -> vec2<f32> {
    let closer = vec4(1.0) - step(depths, quad);
    return vec2(dot(weights * closer, quad), dot(weights, closer));
}

// A light S across casts an edge S x (receiver - blocker) / blocker wide, sharp where a caster touches and wider as it
// rises away; the filter's radius is half that. The far sun's edge widens by its spread a unit of the gap from the
// soft edge's least width. No caster found sets no bound: the light's size.
fn edge_radius(lamp: PagedLamp, frame: PageTaps, casters: vec2<f32>) -> f32 {
    if casters.y <= 0.0 {
        return lamp.size;
    }
    let blocker = casters.x / casters.y;
    let gap = frame.reach / lamp.radius - blocker;
    if lamp.square {
        return clamp(SOFT_EDGE_UNITS + lamp.spread * gap * lamp.radius, 0.0, lamp.size);
    }
    return clamp(0.5 * lamp.size * gap / max(blocker, 1e-4), 0.0, lamp.size);
}

// The filter's radius. Casters are searched in a quad at the point and four about S around it, which cover the filter's
// reach; a wide light searches a coarse mip whose bias cannot see a wall the point stands right behind, so the `sharp`
// mip's casters at the point itself narrow the edge as far as they weigh in its quad. No caster leaves the edge sharp.
fn hardened_width(book: Book, lamp: PagedLamp, at: FacePoint, sharp: PageFrame, search: PageFrame, side: f32, lookup: ShadowLookup) -> f32 {
    var casters = vec2(0.0);
    var radius = lamp.size;
    if (search.word & WORD_PRESENT) != 0u {
        let taps = page_taps(lamp, at, search, side, lookup);
        let half = min(lamp.size / taps.texel_world, PAGE_EDGE_MOST_TEXELS);
        // Every texel the quads weigh lit: no caster to widen an edge. Every one shaded: the point lies deep in shadow,
        // where a wider edge cannot reach. A caster too thin for this mip still shows through the sharp filter.
        let settled = search_settle(book, lamp, at.face, taps, LAMP_SETTLE_SHARE * half, side);
        if settled.x == 0.0 || settled.z == 0.0 {
            return 0.0;
        }
        casters = settled.yz;
        radius = edge_radius(lamp, taps, casters);
    }
    let taps = page_taps(lamp, at, sharp, side, lookup);
    let tap = tap_quad(book, lamp, at.face, taps.held.level, taps.coord, side, taps.held);
    let touching = select(vec2(0.0), quad_casters(tap.quad, quad_depths(tap.blend, frame_depth(lamp, taps, tap.shift), taps.rate), quad_weights(tap.blend)), tap.found);
    // Without the search's casters the sharp mip's at the point alone set the edge.
    if casters.y <= 0.0 {
        return select(0.0, edge_radius(lamp, taps, touching), touching.y > 0.0);
    }
    return mix(radius, min(edge_radius(lamp, taps, touching), radius), saturate(touching.y));
}

// The shadow at a point as one face of an owner's pages sees it: lit where they hold no casters for it, or while the
// pool holds none of them yet.
fn paged_shadow(book: Book, paged: PagedPoint, lookup: ShadowLookup) -> f32 {
    let lamp = paged.lamp;
    if lamp.levels == 0u {
        return 1.0;
    }
    var at = paged.at;
    let pixel = paged.pixel;
    let side = book.side;
    let face = at.face;
    let along = at.centre.z;
    let most = select(lamp.levels - 1u, SQUARE_FLOOR, lamp.square);
    let sharp_mip = capped_pick(page_pick(along, lamp.levels, pixel.footprint, 0.0, 0.0), most).mip;
    let uv = face_uv(at.centre);
    let sharp = page_frame(book, lamp, face, sharp_mip, mip_coord(uv, lamp.levels, sharp_mip));
    // No page from the sharp mip up is held: no coarser search or filter frame finds one either.
    if (sharp.word & WORD_PRESENT) == 0u {
        return 1.0;
    }
    // One normal offset, the sharp page's, for every frame: a coarser frame's own would slide its edge off the sharp one.
    at.offset = mip_texel(along, lamp.levels, sharp.level) * SHADOW_NORMAL_OFFSET * lookup.offset;
    if lamp.square {
        at.offset = min(at.offset, SHADOW_NORMAL_OFFSET_MOST * lookup.offset);
    }
    // A faint lamp's shadow: one bilinear tap of the mip its light's width picks, soft at a fraction of the cost.
    if pixel.faint {
        let mip = capped_pick(page_pick(along, lamp.levels, pixel.footprint, lamp.size, 0.0), most).mip;
        var frame = sharp;
        if mip != sharp_mip {
            frame = page_frame(book, lamp, face, mip, mip_coord(uv, lamp.levels, mip));
        }
        if (frame.word & WORD_PRESENT) == 0u {
            frame = sharp;
        }
        return frame_tap(book, lamp, face, page_taps(lamp, at, frame, side, lookup), vec2(0.0), side).x;
    }
    var width = 0.0;
    var searching = false;
    var search_mip = sharp_mip;
    var search = sharp;
    // A see-through sheet (a decal, a window) or a particle needs no penumbra; neither does a light too small to widen
    // the edge past the filter's least width, nor one too dim beside the pixel's brightest for its penumbra to show.
@if(!P2_SEE_THROUGH && !P2_PARTICLE_LEVELS) {
    searching = pixel.search && lamp.size > EDGE_LEAST_TEXELS * mip_texel(along, lamp.levels, sharp_mip);
    if searching {
        search_mip = capped_pick(page_pick(along, lamp.levels, pixel.footprint, SEARCH_SHARE * lamp.size, 0.0), most).mip;
        if search_mip != sharp_mip {
            search = page_frame(book, lamp, face, search_mip, mip_coord(uv, lamp.levels, search_mip));
        }
    }
}
@if(PAGE_BOUNDS) {
    let settled = pixel_verdict(book, lamp, at, pixel, vec2(sharp_mip, search_mip), sharp, search, uv, searching, lookup);
    if settled.x >= 0.0 {
        return settled.x;
    }
    // A square's edge widens with its casters' height over the point: where even the lowest the bounds allow widens it
    // no more than the filter's least width, the search would leave the sharp filter's pick and half width.
    let rise = at.depth + at.depth_rate * at.offset - settled.y * lamp.radius;
    if lamp.square && (search.word & WORD_PRESENT) != 0u && min(lamp.size, SOFT_EDGE_UNITS + lamp.spread * rise) <= EDGE_LEAST_TEXELS * mip_texel(along, lamp.levels, sharp_mip) {
        searching = false;
    }
}
@if(!P2_SEE_THROUGH && !P2_PARTICLE_LEVELS) {
    if searching {
        width = hardened_width(book, lamp, at, sharp, search, side, lookup);
    }
}
    let pick = capped_pick(page_pick(along, lamp.levels, pixel.footprint, width, pixel.pool.band), most);
    // One filter call site in a loop, not two inlined copies: the blend band's second filter reuses its registers.
    var finer = 1.0;
    var mip = pick.mip;
    for (var round = 0u; round < 2u; round++) {
        var frame = search;
        if mip == sharp_mip {
            frame = sharp;
        } else if mip != search_mip {
            frame = page_frame(book, lamp, face, mip, mip_coord(uv, lamp.levels, mip));
        }
        // An owner without a pinned coarsest page may hold only pages finer than the pick: read the sharp one.
        if (frame.word & WORD_PRESENT) == 0u {
            frame = sharp;
        }
        let lit = page_filtered(book, lamp, face, page_taps(lamp, at, frame, side, lookup), width, side);
        // A second round that fell back past the next mip would fade a far coarser page in: keep the finer one.
        if round == 1u {
            return select(mix(finer, lit.x, pick.blend), finer, lit.y > f32(pick.mip + 1u));
        }
        // A finer mip that fell back to a coarser page read what the blend's second filter would.
        if pick.blend <= 0.0 || lit.y > f32(pick.mip) {
            return lit.x;
        }
        finer = lit.x;
        mip += 1u;
    }
    return finer;
}

// A point seen from `owner`'s place through its pages: none when it has no pages or the point lies past their reach.
fn owner_point(book: Book, owner: u32, position: vec3<f32>, ground: vec3<f32>, pixel: PixelShadow) -> PagedPoint {
    let pages = lamp_pages(book, owner);
    let held = lamp_shadow(book, owner);
    let place = lamp_place(book, owner).xyz;
    let from_owner = position - place;
    let distance_to = length(from_owner);
    if pages.y == 0u || distance_to >= held.reach {
        return PagedPoint();
    }
    let face = cube_face(from_owner);
    let toward = -from_owner / max(distance_to, 1e-4);
    let tilt = shadow_tilt(ground, toward);
    let lamp = PagedLamp(pages.x, pages.y, place, held.reach, distance_to, held.size * pixel.pool.light_scale, false, 0.0);
    let grazed = PixelShadow(grazed_footprint(pixel.footprint, ground, toward), pixel.search, pixel.faint, pixel.pool);
    return PagedPoint(lamp, FacePoint(face, face_view(from_owner, face), face_view(ground, face), tilt, 0.0, 0.0, vec2(0.0), 0.0), grazed);
}

const NO_VERDICT: f32 = -1.0;
// A pixel's verdict reads at most this many bound blocks across, a tile's one lane this many, and both keep their
// depths this far clear of the bounds.
const MOST_BLOCKS_ACROSS: f32 = 3.0;
const TILE_BLOCKS_ACROSS: f32 = 8.0;
const VERDICT_SLACK: f32 = 1e-5;
// A verdict that stops at the first block that settles neither way, its least depth then partial.
const VERDICT_ONLY: bool = false;
// The bias margin's texels at the steepest tilt `shadow_tilt` gives.
const STEEPEST_MARGIN: f32 = SHADOW_BIAS * 3.0;

// A block's least and greatest stored depth.
fn block_bounds(texel: vec2<f32>) -> vec2<f32> {
@if(PAGE_BOUNDS) {
    return unpack2x16float(textureLoad(page_bounds, vec2<u32>(texel / BOUNDS_TEXELS), 0).x ^ UNDRAWN_BOUNDS);
}
@else {
    return unpack2x16float(UNDRAWN_BOUNDS);
}
}

// The slot texels taps from `low` to `high`, in the held page's mip texels, read: x, y to z, w; none (z below x) where
// one falls past the held page.
fn held_texels(held: PageTexel, low: vec2<f32>, high: vec2<f32>) -> vec4<f32> {
    let first = vec2<f32>(held.page) * PAGE_CONTENT;
    if any(low < first) || any(high >= first + PAGE_CONTENT) {
        return vec4(1.0, 1.0, 0.0, 0.0);
    }
    let spot = held.low + PAGE_APRON - 0.5 - first;
    return vec4(floor(spot + low), floor(spot + high) + 1.0);
}

// The verdict on the slot texels `texels`, each tested at `depth` plus `rate` a texel from `centre`, give or take
// `loose`: 0 where every one holds a nearer caster, 1 where none does, else NO_VERDICT; in y the least depth bounded,
// over every block only with `keeps_least`. A mover overlay's casters count where nearer, as `page_quad` reads them.
fn window_verdict(held: PageTexel, texels: vec4<f32>, centre: vec2<f32>, depth: f32, rate: vec2<f32>, loose: f32, most_blocks: f32, keeps_least: bool) -> vec2<f32> {
    let first = floor(texels.xy / BOUNDS_TEXELS);
    let last = floor(texels.zw / BOUNDS_TEXELS);
    if any(texels.zw < texels.xy) || any(last - first >= vec2(most_blocks)) {
        return vec2(NO_VERDICT);
    }
    var dark = true;
    var lit = true;
    var least = unpack2x16float(UNDRAWN_BOUNDS).y;
    for (var y = first.y; y <= last.y; y += 1.0) {
        for (var x = first.x; x <= last.x; x += 1.0) {
            let block = vec2(x, y) * BOUNDS_TEXELS;
            let start = max(block, texels.xy);
            let to = min(block + BOUNDS_TEXELS - 1.0, texels.zw);
            let plane = depth + dot(rate, 0.5 * (start + to) - centre);
            let spread = dot(abs(rate), 0.5 * (to - start)) + loose + VERDICT_SLACK;
            var bounds = block_bounds(block);
            if held.movers.x >= 0.0 {
                bounds = min(bounds, block_bounds(block - held.low + held.movers));
            }
            dark = dark && bounds.y < plane - spread;
            lit = lit && bounds.x >= plane + spread;
            least = min(least, bounds.x);
            if !dark && !lit && !keeps_least {
                return vec2(NO_VERDICT, least);
            }
        }
    }
    return vec2(select(select(NO_VERDICT, 1.0, lit), 0.0, dark), least);
}

// The verdict on the texels a frame's filter reads for an edge `width` wide, or its search for one the light's size:
// a square's plane is followed texel by texel, a lamp's bends with the ray within its slope limit.
fn frame_verdict(book: Book, lamp: PagedLamp, at: FacePoint, frame: PageFrame, width: f32, lookup: ShadowLookup) -> vec2<f32> {
    if (frame.word & WORD_PRESENT) == 0u {
        return vec2(NO_VERDICT);
    }
    let taps = page_taps(lamp, at, frame, book.side, lookup);
    let reach = LAMP_SETTLE_SHARE * clamp(width / taps.texel_world, EDGE_LEAST_TEXELS, PAGE_EDGE_MOST_TEXELS);
    let texels = held_texels(taps.held, taps.coord - reach, taps.coord + reach);
    let rate = select(vec2(0.0), taps.rate, lamp.square);
    return window_verdict(taps.held, texels, page_spot(taps.held, taps.coord), frame_depth(lamp, taps, vec2(0.0)), rate, 2.0 * taps.most / lamp.radius * (reach + 1.0), MOST_BLOCKS_ACROSS, lamp.square);
}

// The shadow where the bounds settle it before any search: 0 where every frame the search and the sharp filter can
// read is dark, which leaves the edge sharp and the filter dark; 1 where all are lit; else NO_VERDICT. In y the least
// depth bounded under them. `mips`: the sharp and the search mip.
fn pixel_verdict(book: Book, lamp: PagedLamp, at: FacePoint, pixel: PixelShadow, mips: vec2<u32>, sharp: PageFrame, search: PageFrame, uv: vec2<f32>, searching: bool, lookup: ShadowLookup) -> vec2<f32> {
    var found = frame_verdict(book, lamp, at, sharp, select(0.0, lamp.size, searching && mips.y == mips.x), lookup);
    // Only a square reads the least depth past an open verdict.
    if found.x < 0.0 && !lamp.square {
        return found;
    }
    if mips.y != mips.x {
        let wide = frame_verdict(book, lamp, at, search, lamp.size, lookup);
        found = vec2(select(NO_VERDICT, found.x, wide.x == found.x), min(found.y, wide.y));
    }
    let next = mips.x + 1u;
    let plain = capped_pick(page_pick(at.centre.z, lamp.levels, pixel.footprint, 0.0, pixel.pool.band), select(lamp.levels - 1u, SQUARE_FLOOR, lamp.square));
    // The sharp filter's blend band reads the next mip too, unless the sharp frame already fell back past it.
    if found.x >= 0.0 && plain.blend > 0.0 && sharp.level == mips.x && next != mips.y {
        let partner = page_frame(book, lamp, at.face, next, mip_coord(uv, lamp.levels, next));
        if (partner.word & WORD_PRESENT) != 0u && frame_verdict(book, lamp, at, partner, 0.0, lookup).x != found.x {
            found.x = NO_VERDICT;
        }
    }
    return found;
}

// The nearest and farthest distances from `from` to the box from `low` to `high`.
fn box_reach(low: vec3<f32>, high: vec3<f32>, point: vec3<f32>) -> vec2<f32> {
    return vec2(length(max(max(low - point, point - high), vec3(0.0))), length(max(abs(low - point), abs(high - point))));
}

fn box_corner(low: vec3<f32>, high: vec3<f32>, corner: u32) -> vec3<f32> {
    return select(low, high, (vec3(corner) & vec3(1u, 2u, 4u)) != vec3(0u));
}

// A square's local rectangle as its face's uv rectangle, rows from the top.
fn square_uv(low: vec2<f32>, high: vec2<f32>, half_width: f32) -> vec4<f32> {
    return vec4(face_uv(vec3(low.x, high.y, half_width)), face_uv(vec3(high.x, low.y, half_width)));
}

// Whether every point in the face's uv rectangle `uv` reads each mip from `mips.x` to `mips.y` from one page, held no
// coarser than `mips.y`, and the verdict its texels as far as the farthest tap give at every mip: 0 where every one
// holds a caster nearer than `depths.x`, 1 where none is nearer than `depths.y`, else NO_VERDICT. Each depth moves by its
// `per_texel` of the held mip's texel at `along`.
fn pages_settle(book: Book, lamp: PagedLamp, face: u32, uv: vec4<f32>, mips: vec2<u32>, along: f32, depths: vec2<f32>, per_texel: vec2<f32>) -> f32 {
    var verdict = NO_VERDICT;
    for (var mip = mips.x; mip <= mips.y; mip++) {
        let first = mip_coord(uv.xy, lamp.levels, mip);
        if any(page_of(first, lamp.levels, mip) != page_of(mip_coord(uv.zw, lamp.levels, mip), lamp.levels, mip)) {
            return NO_VERDICT;
        }
        let frame = page_frame(book, lamp, face, mip, first);
        if (frame.word & WORD_PRESENT) == 0u || frame.level > mips.y {
            return NO_VERDICT;
        }
        let low = mip_coord(uv.xy, lamp.levels, frame.level);
        let held = frame_texel(frame, low, lamp.levels, book.side);
        let texels = held_texels(held, low - FARTHEST_TAP, mip_coord(uv.zw, lamp.levels, frame.level) + FARTHEST_TAP);
        let planes = depths + per_texel * mip_texel(along, lamp.levels, frame.level);
        let found = window_verdict(held, texels, vec2(0.0), 0.5 * (planes.x + planes.y), vec2(0.0), 0.5 * (planes.y - planes.x), TILE_BLOCKS_ACROSS, VERDICT_ONLY).x;
        if found < 0.0 || (mip != mips.x && found != verdict) {
            return NO_VERDICT;
        }
        verdict = found;
    }
    return verdict;
}

// An owner's shadow over every point of the box `low`..`high` its pixels see from `eye` at, so they need no lookup: 0
// dark at every one, 1 lit at every one, else NO_VERDICT. The box lies in its reach and one face, and every page they
// can read settles over all of it, with every normal offset, slope and bias margin they can take.
fn owner_verdict(book: Book, owner: u32, low: vec3<f32>, high: vec3<f32>, eye: vec3<f32>, pool: PoolParams) -> f32 {
    let pages = lamp_pages(book, owner);
    let held = lamp_shadow(book, owner);
    let place = lamp_place(book, owner).xyz;
    let reaches = box_reach(low, high, place);
    if pages.y == 0u || reaches.y >= held.reach {
        return NO_VERDICT;
    }
    let lamp = PagedLamp(pages.x, pages.y, place, held.reach, 0.0, held.size * pool.light_scale, false, 0.0);
    let face = cube_face(low - place);
    var along = vec2(held.reach, 0.0);
    for (var corner = 0u; corner < 8u; corner++) {
        let from_owner = box_corner(low, high, corner) - place;
        if cube_face(from_owner) != face {
            return NO_VERDICT;
        }
        let z = face_view(from_owner, face).z;
        along = vec2(min(along.x, z), max(along.y, z));
    }
    let foot = box_reach(low, high, eye) * pool.footprint;
    let most = pages.y - 1u;
    let sharp = capped_pick(page_pick(along.x, pages.y, foot.y, 0.0, 0.0), most).mip;
    let search = capped_pick(page_pick(along.x, pages.y, foot.y, SEARCH_SHARE * lamp.size, 0.0), most).mip;
    let mips = vec2(capped_pick(page_pick(along.y, pages.y, foot.x, 0.0, 0.0), most).mip, max(search, min(sharp + 1u, most)));
    let offset = SHADOW_NORMAL_OFFSET * mip_texel(along.y, pages.y, mips.y);
    let grown_low = low - offset;
    let grown_high = high + offset;
    var uv = vec4(1.0, 1.0, 0.0, 0.0);
    for (var corner = 0u; corner < 8u; corner++) {
        let seen = face_view(box_corner(grown_low, grown_high, corner) - place, face);
        if seen.z <= 0.0 {
            return NO_VERDICT;
        }
        let at = face_uv(seen);
        uv = vec4(min(uv.xy, at), max(uv.zw, at));
    }
    let grown = box_reach(grown_low, grown_high, place);
    let near = (grown.x - reaches.y * DEPTH_STEP) / held.reach - VERDICT_SLACK;
    // The bias margin only lowers the tested depth, so the lit bound leaves it out.
    let far = grown.y / held.reach + VERDICT_SLACK;
    let sloped = 2.0 * LAMP_SLOPE_MOST * (FARTHEST_TAP + 1.0) / held.reach;
    return pages_settle(book, lamp, face, uv, mips, along.y, vec2(near, far), vec2(-(STEEPEST_MARGIN / held.reach + sloped), sloped));
}

// A sun square's shadow over every point of the box `low`..`high` its pixels, `foot` wide at the least and most, read it
// at: 0 dark at every one, 1 lit at every one, else NO_VERDICT. A point's tested depth is affine in the tap offset, so
// the box's depths and every normal offset, slope and tap reach bound it from both sides.
fn square_verdict(book: Book, square: SunSquare, low: vec3<f32>, high: vec3<f32>, foot: vec2<f32>, pool: PoolParams) -> f32 {
    if square.levels == 0u {
        return NO_VERDICT;
    }
    let lamp = square_lamp(square, pool);
    let rise = max(square.toward.y, LEAST_RISE);
    let widest = square_footprint(square, foot.y);
    let sharp = capped_pick(page_pick(square.half_width, square.levels, widest, 0.0, 0.0), SQUARE_FLOOR).mip;
    let search = capped_pick(page_pick(square.half_width, square.levels, widest, SEARCH_SHARE * lamp.size, 0.0), SQUARE_FLOOR).mip;
    let finest = capped_pick(page_pick(square.half_width, square.levels, square_footprint(square, foot.x), 0.0, 0.0), SQUARE_FLOOR).mip;
    let mips = vec2(finest, max(search, min(sharp + 1u, SQUARE_FLOOR)));
    let offset = min(SHADOW_NORMAL_OFFSET * mip_texel(square.half_width, square.levels, mips.y), SHADOW_NORMAL_OFFSET_MOST);
    var local = vec4(square_local(square, low), square_local(square, low));
    for (var corner = 1u; corner < 8u; corner++) {
        let at = square_local(square, box_corner(low, high, corner));
        local = vec4(min(local.xy, at), max(local.zw, at));
    }
    let depths = (square.height - vec2(high.y, low.y)) / rise;
    let uv = square_uv(local.xy - offset, local.zw + offset, square.half_width);
    let sloped = 2.0 * (SQUARE_SLOPE_MOST + 1.0 / rise) * (FARTHEST_TAP + 1.0);
    let near = (depths.x - offset / rise - max(abs(depths.x), abs(depths.y)) * DEPTH_STEP) / lamp.radius - VERDICT_SLACK;
    // The bias margin only lowers the tested depth, so the lit bound leaves it out.
    let far = (depths.y + offset / rise) / lamp.radius + VERDICT_SLACK;
    return pages_settle(book, lamp, 0u, uv, mips, square.half_width, vec2(near, far), vec2(-(STEEPEST_MARGIN + sloped), sloped) / lamp.radius);
}

// The open sky's verdict on a held page for taps in the uv rectangle `uv` at heights from `heights.x` to `heights.y`.
// A texel at 1 holds no caster and weighs nothing, so a roof needs every texel below 1 too.
fn held_sky(held: PageTexel, levels: u32, uv: vec4<f32>, heights: vec2<f32>, most_blocks: f32) -> f32 {
    if !held.found {
        return NO_VERDICT;
    }
    let near = min(heights.x, 1.0);
    let texels = held_texels(held, mip_coord(uv.xy, levels, held.level), mip_coord(uv.zw, levels, held.level));
    return window_verdict(held, texels, vec2(0.0), 0.5 * (near + heights.y), vec2(0.0), 0.5 * (heights.y - near), most_blocks, VERDICT_ONLY).x;
}

// The open sky over every point of the box `low`..`high` its pixels, `foot` wide at the least and most, read it at:
// 0 under a roof at every tap, 1 open at every one, else NO_VERDICT.
fn sky_verdict(book: Book, low: vec3<f32>, high: vec3<f32>, foot: vec2<f32>, pool: PoolParams) -> f32 {
    let sky = sun_square(book, SKY_SQUARE);
    if sky.levels == 0u {
        return 1.0;
    }
    let texel = mip_texel(sky.half_width, sky.levels, sky.finest);
    // No tap lies farther from its point than a wall's farthest rise, out and up, plus the kernel's own step out.
    let grow = (sqrt(2.0) * SKY_WALL_REACHES.y + 1.0) * SKY_KERNEL_TEXELS * texel;
    let grown_low = low - grow;
    let grown_high = high + grow;
    var local = vec4(square_local(sky, grown_low), square_local(sky, grown_low));
    for (var corner = 1u; corner < 8u; corner++) {
        let at = square_local(sky, box_corner(grown_low, grown_high, corner));
        local = vec4(min(local.xy, at), max(local.zw, at));
    }
    let uv = square_uv(local.xy, local.zw, sky.half_width);
    let heights = vec2(sky.height - grown_high.y, sky.height - grown_low.y + texel) / SQUARE_DEPTH_UNITS;
    let lamp = square_lamp(sky, pool);
    let first = capped_pick(page_pick(sky.half_width, sky.levels, square_footprint(sky, foot.x), 0.0, pool.band), SQUARE_FLOOR).mip;
    let last = min(capped_pick(page_pick(sky.half_width, sky.levels, square_footprint(sky, foot.y), 0.0, pool.band), SQUARE_FLOOR).mip + 1u, SQUARE_FLOOR);
    // A round whose page is not held reads open, or keeps the finer round's.
    var open = true;
    var roofed = true;
    for (var mip = first; mip <= last; mip++) {
        let coord = mip_coord(uv.xy, sky.levels, mip);
        if any(page_of(coord, sky.levels, mip) != page_of(mip_coord(uv.zw, sky.levels, mip), sky.levels, mip)) {
            return NO_VERDICT;
        }
        let held = page_texel(book, lamp, 0u, mip, coord, book.side);
        let verdict = held_sky(held, sky.levels, uv, heights, TILE_BLOCKS_ACROSS);
        open = open && (verdict == 1.0 || !held.found);
        roofed = roofed && verdict == 0.0;
    }
    return select(select(NO_VERDICT, 0.0, roofed), 1.0, open);
}

// Mirrors `lamps/sun_squares.rs` and `lamps/pages.rs`: a square's page stores a caster's height under the square's
// anchor over this, and its lookups read no mip coarser than its floor, the mip it moves by whole pages of.
const SQUARE_DEPTH_UNITS: f32 = 65536.0;
const SQUARE_FLOOR: u32 = 2u;
// The sun's size as the widening of an edge a unit of a caster's height at Realistic Shadow softness.
const SUN_SPREAD: f32 = 0.02;
// A steeper receiving plane than this many units of depth a unit across extrapolates no farther.
const SQUARE_SLOPE_MOST: f32 = 16.0;
const LEAST_RISE: f32 = 0.05;

// A sun square as the pool's lookups read it, `distance_to` still to set. Its edges are at most SOFT_EDGE_MOST_TEXELS
// of the finest texel the Shadow quality reads, as far as its floor's filter reaches.
fn square_lamp(square: SunSquare, pool: PoolParams) -> PagedLamp {
    let texel = mip_texel(square.half_width, square.levels, square.finest);
    let widest = min(SOFT_EDGE_MOST_TEXELS * texel, PAGE_EDGE_MOST_TEXELS * mip_texel(square.half_width, square.levels, SQUARE_FLOOR));
    return PagedLamp(square.first, square.levels, vec3(0.0), SQUARE_DEPTH_UNITS / max(square.toward.y, LEAST_RISE), 0.0, widest, true, SUN_SPREAD * pool.light_scale);
}

// A pixel's footprint, never finer than the square's finest texel the Shadow quality reads.
fn square_footprint(square: SunSquare, footprint: f32) -> f32 {
    return max(footprint, mip_texel(square.half_width, square.levels, square.finest));
}

fn square_across(square: SunSquare, v: vec3<f32>) -> vec2<f32> {
    return vec2(dot(v, square.right), dot(v, square.up));
}

// A point seen down the light from a sun square's middle through its pages.
fn square_point(book: Book, square: SunSquare, position: vec3<f32>, normal: vec3<f32>, pixel: PixelShadow) -> PagedPoint {
    let rise = max(square.toward.y, LEAST_RISE);
    let tilted = square_across(square, normal);
    let faces = max(dot(normal, square.toward), 0.1);
    // The depth along the rays falls from a level plane at the anchor's height: across the receiving plane it changes
    // by the plane's own tilt toward the light less that level plane's.
    let slope = clamp(tilted / faces, vec2(-SQUARE_SLOPE_MOST), vec2(SQUARE_SLOPE_MOST)) - vec2(square.right.y, square.up.y) / rise;
    let depth = (square.height - position.y) / rise;
    var lamp = square_lamp(square, pixel.pool);
    lamp.distance_to = abs(depth);
    let at = FacePoint(0u, vec3(square_local(square, position), square.half_width), vec3(tilted, 0.0), shadow_tilt(normal, square.toward), depth, -normal.y / rise, slope, 0.0);
    return PagedPoint(lamp, at, PixelShadow(square_footprint(square, pixel.footprint), pixel.search, false, pixel.pool));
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

// A square's bit in `picked_sun`'s verdicts when it is known lit at the point, past the bits known dark.
const SQUARE_LIT_SHIFT: u32 = 8u;

// The sun's shadow from its picked square's pages and the next one's: the screen sun and every inline reader mix it so.
// `verdicts`: a bit a square known dark at the point, and one at SQUARE_LIT_SHIFT past it where known lit.
fn picked_sun(book: Book, pick: SunPick, position: vec3<f32>, normal: vec3<f32>, pixel: PixelShadow, verdicts: u32) -> f32 {
    let rounds = select(0u, select(1u, 2u, pick.blend > 0.0), pick.fade < 1.0);
    // Two scalars, not a vector written at a loop's index, which a driver has been seen to drop.
    var finer = 1.0;
    var coarser = 1.0;
    for (var round = 0u; round < rounds; round++) {
        let square = select(pick.best, pick.next, round > 0u);
        let lit = ((verdicts >> (SQUARE_LIT_SHIFT + square)) & 1u) != 0u;
        var sun = select(0.0, 1.0, lit);
        if !lit && ((verdicts >> square) & 1u) == 0u {
            sun = paged_shadow(book, square_point(book, sun_square(book, square), position, normal, pixel), world_lookup());
        }
        if round == 0u {
            finer = sun;
        } else {
            coarser = sun;
        }
    }
    return mix(mix(finer, coarser, pick.blend), 1.0, pick.fade);
}

// The sun's shadow at a point as the screen sun reads it, for a draw that searches no casters.
fn pool_sun(book: Book, position: vec3<f32>, normal: vec3<f32>) -> f32 {
    let eye = states_eye(book).xyz;
    let pool = pool_params(book);
    return picked_sun(book, sun_pick(book, position, eye), position, normal, PixelShadow(distance(position, eye) * pool.footprint, false, false, pool), 0u);
}

// A sky square tap: the open share of its texels that hold a caster in x, their weight in y; `depth` is the receiver's
// height under the anchor in the pages' units.
fn open_tap(book: Book, lamp: PagedLamp, held: PageTexel, half_width: f32, local: vec2<f32>, depth: f32) -> vec2<f32> {
    let tap = tap_quad(book, lamp, 0u, held.level, mip_coord(face_uv(vec3(local, half_width)), lamp.levels, held.level), book.side, held);
    let weights = quad_weights(tap.blend) * select(vec4(0.0), vec4(1.0), tap.quad < vec4(1.0));
    return vec2(dot(step(vec4(depth), tap.quad), weights), dot(weights, vec4(1.0)));
}

// The point the open sky is read around: SKY_KERNEL_TEXELS of the sky square's finest texel out along the normal.
fn sky_point(sky: SunSquare, position: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    return position + normal * (SKY_KERNEL_TEXELS * mip_texel(sky.half_width, sky.levels, sky.finest));
}

// A wall's tap on the 45 degree rise out from it, `reaches` kernel widths out and up less a finest texel.
fn sky_rise(sky: SunSquare, position: vec3<f32>, normal: vec3<f32>, reaches: f32) -> vec3<f32> {
    let texel = mip_texel(sky.half_width, sky.levels, sky.finest);
    let reach = reaches * SKY_KERNEL_TEXELS * texel;
    let away = normal - sky.toward * dot(normal, sky.toward);
    return position + away * (inverseSqrt(max(dot(away, away), 1e-8)) * reach) + sky.toward * (reach - texel);
}

// The sky map's diagonal four, two along a wall for each step past the first, and two rising from it.
const SKY_TAPS: u32 = 2u * u32(SKY_WALL_ALONG) + 4u;

// The open sky over a point through the sky square's pages, read with fixed taps around `sky_point` (the diagonal four,
// two along a wall per step past the first, two rising from it), mixed across the mips' blend band as a shadow is.
// Open where the pool holds no page under it.
fn pool_sky(book: Book, position: vec3<f32>, normal: vec3<f32>, pixel: PixelShadow) -> f32 {
    let sky = sun_square(book, SKY_SQUARE);
    if sky.levels == 0u {
        return 1.0;
    }
    let moved = sky_point(sky, position, normal);
    let centre = square_local(sky, moved);
    if max(abs(centre.x), abs(centre.y)) >= sky.half_width {
        return 1.0;
    }
    let texel = mip_texel(sky.half_width, sky.levels, sky.finest);
    let spread = SKY_KERNEL_TEXELS * texel;
    let depth = (sky.height - moved.y + texel) / SQUARE_DEPTH_UNITS;
    let across = cross(normal, sky.toward);
    let sloped = smoothstep(SKY_FLAT_MOST, SKY_SLOPED_LEAST, dot(across, across));
    let away = normal - sky.toward * dot(normal, sky.toward);
    let along = square_across(sky, across * (inverseSqrt(max(dot(across, across), 1e-8)) * sqrt(2.0) * spread));
    let down = square_across(sky, away * (inverseSqrt(max(dot(away, away), 1e-8)) * spread));
    let step = mix(vec2(spread, -spread), along, sloped);
    let first = mix(vec2(spread), 0.5 * (down + step), sloped);
    let second = mix(vec2(-spread), 0.5 * (down - step), sloped);
    // The taps' rectangle and heights, so a page wholly roofed or open over them settles the sky without them.
    var extent = max(abs(step), max(abs(first), abs(second)));
    var places = vec4(centre, centre);
    var heights = vec2(depth);
    if sloped > 0.0 {
        extent = max(extent, f32(SKY_WALL_ALONG) * abs(along));
        for (var reach = 0u; reach < 2u; reach++) {
            let rise = sky_rise(sky, position, normal, SKY_WALL_REACHES[reach]);
            let place = square_local(sky, rise);
            let height = (sky.height - rise.y) / SQUARE_DEPTH_UNITS;
            places = vec4(min(places.xy, place), max(places.zw, place));
            heights = vec2(min(heights.x, height), max(heights.y, height));
        }
    }
    let uv = square_uv(min(places.xy, centre - extent), max(places.zw, centre + extent), sky.half_width);
    let lamp = square_lamp(sky, pixel.pool);
    let pick = capped_pick(page_pick(sky.half_width, sky.levels, square_footprint(sky, pixel.footprint), 0.0, pixel.pool.band), SQUARE_FLOOR);
    // As `paged_shadow` reads its filters: one tap call site, the band's next mip in a second round.
    var finer = 1.0;
    for (var round = 0u; round < 2u; round++) {
        let mip = pick.mip + round;
        let held = page_texel(book, lamp, 0u, mip, mip_coord(face_uv(vec3(centre, sky.half_width)), sky.levels, mip), book.side);
        if !held.found {
            return finer;
        }
        var lit = held_sky(held, sky.levels, uv, heights, MOST_BLOCKS_ACROSS);
        if lit < 0.0 {
            // The sky map's diagonal kernel, its rows from the top turned to the square's axes, then on a wall the taps
            // along it and up and out from it; built per tap, as a private array of them would be placed in memory.
            var open = vec2(0.0);
            for (var tap = 0u; tap < select(4u, SKY_TAPS, sloped > 0.0); tap++) {
                var place = centre + select(select(second, first, tap == 2u), select(-step, step, tap == 0u), tap < 2u);
                var height = depth;
                if tap >= SKY_TAPS - 2u {
                    let rise = sky_rise(sky, position, normal, SKY_WALL_REACHES[tap - (SKY_TAPS - 2u)]);
                    place = square_local(sky, rise);
                    height = (sky.height - rise.y) / SQUARE_DEPTH_UNITS;
                } else if tap >= 4u {
                    place = centre + f32(tap / 2u) * select(along, -along, (tap & 1u) != 0u);
                }
                open += select(1.0, sloped, tap >= 4u) * open_tap(book, lamp, held, sky.half_width, place, height);
            }
            lit = select(1.0, open.x / open.y, open.y > 0.0);
        }
        if round == 1u {
            return select(mix(finer, lit, pick.blend), finer, held.level > mip);
        }
        if pick.blend <= 0.0 || held.level > mip {
            return lit;
        }
        finer = lit;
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
// red stripes where the picked mip waits for its page, dark red where no page is held, blue for a lamp without pages.
fn page_view(book: Book, lamp: PagedLamp, position: vec3<f32>, side: f32, pixel: PixelShadow) -> vec3<f32> {
    if lamp.levels == 0u || pixel.pool.on < 0.5 {
        return vec3(0.1, 0.2, 0.9);
    }
    let from_lamp = position - lamp.position;
    let face = cube_face(from_lamp);
    let seen = face_view(from_lamp, face);
    let pick = page_pick(seen.z, lamp.levels, pixel.footprint, 0.0, pixel.pool.band);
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
