import package::p2_render::shadow_common::{SHADOW_BIAS, SHADOW_NORMAL_OFFSET, SOFT_EDGE_DISK, SOFT_EDGE_TAPS, ShadowLookup};
import package::p2_render::lamp_book::{Book, list_word, overlay_of, states_eye, states_plain, states_pool};
import package::p2_render::lamp_pages::{PAGE_APRON, PAGE_CONTENT, PAGE_TEXELS, WORD_MIP, WORD_MIP_SHIFT, WORD_PRESENT, WORD_SLOT, face_uv, mip_coord, mip_texel, page_of, page_pick, page_word, pages_across};
@if(LAMP_MASK_PASS)
import package::p2_render::lamp_book::{pass_atlas, pass_atlas_sampler};
import bevy_pbr::render::pbr_bindings;
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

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

// A filter under about 1.5 texels shows the texel grid as stair steps where the lamp grazes the wall.
const LAMP_EDGE_LEAST_TEXELS: f32 = 1.5;
const LAMP_SETTLE_SHARE: f32 = 0.75;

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

// `step`: the point's depth over half the face's width in texels.
fn receiver_depth(seen: vec3<f32>, normal: vec3<f32>, reach: f32, plane: f32, by: vec2<f32>, step: f32, texel_world: f32, margin: f32, radius: f32) -> f32 {
    let ray = vec3(seen.x + by.x * step, seen.y - by.y * step, seen.z);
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

// The page pool: the atlas's bottom `side` rows, slots of PAGE_TEXELS with a one-texel apron.
// `size`: the light's size the shadow's edges are cast from, in world units.
struct PagedLamp {
    first: u32,
    levels: u32,
    position: vec3<f32>,
    radius: f32,
    distance_to: f32,
    size: f32,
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

// The tap's own page at `mip`, else the nearest coarser resident one, as its table word names it; `coord` is in
// `mip`'s texels.
fn page_texel(book: Book, lamp: PagedLamp, face: u32, mip: u32, coord: vec2<f32>, side: f32) -> PageTexel {
    let word = list_word(book, page_word(lamp.first, lamp.levels, face, mip, page_of(coord, lamp.levels, mip)));
    if (word & WORD_PRESENT) == 0u {
        return PageTexel(false, vec2(0.0), vec2(0.0), 0u, vec2(0u), vec2(-1.0));
    }
    let level = (word >> WORD_MIP_SHIFT) & WORD_MIP;
    let at = ldexp(coord, vec2(i32(mip) - i32(level)));
    let page = page_of(at, lamp.levels, level);
    let overlay = overlay_of(book, word & WORD_SLOT);
    // The static and overlay slots' corners; the pool's slots across are a power of two.
    let across = u32(side / PAGE_TEXELS);
    let slots = vec2(word & WORD_SLOT, max(overlay, 1u) - 1u);
    let column = vec2<f32>(slots & vec2(across - 1u)) * PAGE_TEXELS;
    let row = vec2<f32>(slots >> vec2(countTrailingZeros(across))) * PAGE_TEXELS + book.height - states_pool(book).w;
    let low = vec2(column.x, row.x);
    let movers = select(vec2(-1.0), vec2(column.y, row.y), overlay != 0u);
    return PageTexel(true, low + PAGE_APRON + (at - vec2<f32>(page) * PAGE_CONTENT), low, level, page, movers);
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

// The four texels around a tap and the tap's place among them; `found` false where the pool holds no page.
struct TapQuad {
    found: bool,
    blend: vec2<f32>,
    quad: vec4<f32>,
}

// `held`: the centre's page at `mip`; a tap inside it skips the table read.
fn tap_quad(book: Book, lamp: PagedLamp, face: u32, mip: u32, coord: vec2<f32>, side: f32, held: PageTexel) -> TapQuad {
    var texel = held;
    var spot = vec2(0.0);
    if all(page_of(coord, lamp.levels, mip) == held.page) {
        spot = page_spot(held, coord);
    } else {
        texel = page_texel(book, lamp, face, mip, coord, side);
        if !texel.found {
            return TapQuad(false, vec2(0.0), vec4(1.0));
        }
        spot = clamp(texel.at, texel.low + 1.0, texel.low + PAGE_TEXELS - 1.0) - 0.5;
    }
    let base = floor(spot);
    return TapQuad(true, spot - base, page_quad(book, side, texel, base));
}

// A face's mip set up for taps around a point: the point's texel, its receiving plane and its bias. Bias and taps
// follow the mip the pool holds, which may be coarser than the one wanted.
// `step`: how far a tap one texel over turns the ray, the point's depth over half the mip's width in texels.
struct PageFrame {
    held: PageTexel,
    texel_world: f32,
    seen: vec3<f32>,
    tilted: vec3<f32>,
    coord: vec2<f32>,
    step: f32,
    reach: f32,
    plane: f32,
    margin: f32,
}

// The point and its normal as one cube face sees them, shared by every frame of the face: the normal offset only moves
// the point along `tilted`.
struct FacePoint {
    face: u32,
    centre: vec3<f32>,
    tilted: vec3<f32>,
    tilt: f32,
}

// Per pixel, the same for every lamp: the pixel's footprint, and whether the lamp gives enough of the
// pixel's light for its penumbra to show.
struct PixelShadow {
    footprint: f32,
    search: bool,
}

fn page_frame(book: Book, lamp: PagedLamp, at: FacePoint, wanted: u32, side: f32, lookup: ShadowLookup) -> PageFrame {
    let held = page_texel(book, lamp, at.face, wanted, mip_coord(face_uv(at.centre), lamp.levels, wanted), side);
    let texel_world = mip_texel(at.centre.z, lamp.levels, held.level);
    let seen = at.centre + at.tilted * (texel_world * SHADOW_NORMAL_OFFSET * lookup.offset);
    let margin = texel_world * SHADOW_BIAS * (1.0 + 0.5 * at.tilt) * lookup.offset + lamp.distance_to * DEPTH_STEP;
    let span = 0.5 * PAGE_CONTENT * f32(pages_across(lamp.levels, held.level));
    return PageFrame(held, texel_world, seen, at.tilted, mip_coord(face_uv(seen), lamp.levels, held.level), seen.z / span, length(seen), dot(at.tilted, seen), margin);
}

// The receiving plane's depth at a tap `by` texels from the point.
fn frame_depth(frame: PageFrame, by: vec2<f32>, radius: f32) -> f32 {
    return receiver_depth(frame.seen, frame.tilted, frame.reach, frame.plane, by, frame.step, frame.texel_world, frame.margin, radius);
}

fn frame_tap(book: Book, lamp: PagedLamp, face: u32, frame: PageFrame, by: vec2<f32>, side: f32) -> vec2<f32> {
    let tap = tap_quad(book, lamp, face, frame.held.level, frame.coord + by, side, frame.held);
    if !tap.found {
        return vec2(1.0, 16.0);
    }
    return quad_lit(tap.blend, tap.quad, frame_depth(frame, by, lamp.radius));
}

const SEARCH_SHARE: f32 = 0.5;
// Past the coarsest mip a wide light's disk would spread twelve taps over many texels and read as grain.
const PAGE_EDGE_MOST_TEXELS: f32 = 4.0;

// Four quads at `reach` texels around the point: their light summed in x, their lit texels counted in y (16 all lit,
// 0 all shaded). Two quads that already disagree end the count early.
fn frame_settle(book: Book, lamp: PagedLamp, face: u32, frame: PageFrame, reach: f32, side: f32) -> vec2<f32> {
    var settled = vec2(0.0);
    for (var corner = 0; corner < 4; corner++) {
        settled += frame_tap(book, lamp, face, frame, settle_corner(corner, reach), side);
        if corner == 1 && settled.y > 0.5 && settled.y < 7.5 {
            break;
        }
    }
    return settled;
}

fn settle_corner(corner: i32, reach: f32) -> vec2<f32> {
    return vec2(select(-reach, reach, corner == 1 || corner == 2), select(-reach, reach, corner % 2 == 1));
}

// The caster search over the settle's four quads: their lit texels counted in x as `frame_settle` counts them, and
// over the same 16 texels the casters' depth sum in y and count in z.
fn search_settle(book: Book, lamp: PagedLamp, face: u32, frame: PageFrame, reach: f32, side: f32) -> vec3<f32> {
    var found = vec3(0.0);
    for (var corner = 0; corner < 4; corner++) {
        let by = settle_corner(corner, reach);
        let tap = tap_quad(book, lamp, face, frame.held.level, frame.coord + by, side, frame.held);
        let casters = quad_casters(tap.quad, frame_depth(frame, by, lamp.radius));
        found += vec3(select(16.0, 4.0 - casters.y, tap.found), casters);
    }
    return found;
}

// One mip's filtered light through the pool and the mip read.
// `width`: the filter's radius in world units.
fn page_filtered(book: Book, lamp: PagedLamp, face: u32, frame: PageFrame, width: f32, side: f32) -> vec2<f32> {
    let half = clamp(width / frame.texel_world, LAMP_EDGE_LEAST_TEXELS, PAGE_EDGE_MOST_TEXELS);
    let settled = frame_settle(book, lamp, face, frame, LAMP_SETTLE_SHARE * half, side);
    let level = f32(frame.held.level);
    if settled.y < 0.5 || settled.y > 15.5 {
        return vec2(settled.x * 0.25, level);
    }
    var lit = 0.0;
    for (var tap = 0; tap < SOFT_EDGE_TAPS; tap++) {
        lit += frame_tap(book, lamp, face, frame, SOFT_EDGE_DISK[tap] * half, side).x;
    }
    return vec2(lit / f32(SOFT_EDGE_TAPS), level);
}

// The casters over a quad's four texels: the sum of their depths in x, their count in y.
fn quad_casters(quad: vec4<f32>, depth: f32) -> vec2<f32> {
    let closer = vec4(1.0) - step(vec4(depth), quad);
    return vec2(dot(quad, closer), dot(closer, vec4(1.0)));
}

// A light S across casts an edge S x (receiver - blocker) / blocker wide, sharp where a caster touches and wider as it
// rises away; the filter's radius is half that. No caster found sets no bound: the light's size.
fn edge_radius(lamp: PagedLamp, frame: PageFrame, casters: vec2<f32>) -> f32 {
    if casters.y <= 0.0 {
        return lamp.size;
    }
    let blocker = casters.x / casters.y;
    return clamp(0.5 * lamp.size * (frame.reach / lamp.radius - blocker) / max(blocker, 1e-4), 0.0, lamp.size);
}

// The filter's radius. Casters are searched in four quads three quarters of S around the point, which find every one
// at least a third of the way from the lamp; a wide light searches a coarse mip whose bias cannot see a wall the point
// stands right behind, so the `sharp` mip's casters at the point itself bound the edge too. No caster at all leaves
// the edge sharp.
fn hardened_width(book: Book, lamp: PagedLamp, face: u32, sharp: PageFrame, search: PageFrame, side: f32) -> f32 {
    var casters = vec2(0.0);
    if search.held.found {
        let half = min(lamp.size / search.texel_world, PAGE_EDGE_MOST_TEXELS);
        // Every texel over the light's size lit: no caster to widen an edge. Every one shaded: the point lies deep in
        // shadow, where a wider edge cannot reach. A caster too thin for this mip still shows through the sharp filter.
        let settled = search_settle(book, lamp, face, search, LAMP_SETTLE_SHARE * half, side);
        if settled.x < 0.5 || settled.x > 15.5 {
            return 0.0;
        }
        casters = settled.yz;
    }
    let at = quad_casters(tap_quad(book, lamp, face, sharp.held.level, sharp.coord, side, sharp.held).quad, frame_depth(sharp, vec2(0.0), lamp.radius));
    if at.y + casters.y <= 0.0 {
        return 0.0;
    }
    return min(edge_radius(lamp, sharp, at), edge_radius(lamp, search, casters));
}

// A lamp's wall shadow through the page pool, lit while the pool holds none of its pages yet.
fn page_shadow(book: Book, lamp: PagedLamp, position: vec3<f32>, normal: vec3<f32>, tilt: f32, side: f32, lookup: ShadowLookup, pixel: PixelShadow) -> f32 {
    let from_lamp = position - lamp.position;
    let face = cube_face(from_lamp);
    let at = FacePoint(face, face_view(from_lamp, face), face_view(normal, face), tilt);
    let along = at.centre.z;
    let sharp_mip = page_pick(along, lamp.levels, pixel.footprint, 0.0, 0.0).mip;
    let sharp = page_frame(book, lamp, at, sharp_mip, side, lookup);
    // No page from the sharp mip up is held: no coarser search or filter frame finds one either.
    if !sharp.held.found {
        return 1.0;
    }
    var width = 0.0;
    var search_mip = sharp_mip;
    var search = sharp;
    // A see-through sheet (a decal, a window) needs no penumbra; neither does a light too small to widen the edge past
    // the filter's least width, nor one too dim beside the pixel's brightest for its penumbra to show.
@if(!P2_SEE_THROUGH) {
    if pixel.search && lamp.size > LAMP_EDGE_LEAST_TEXELS * mip_texel(along, lamp.levels, sharp_mip) {
        search_mip = page_pick(along, lamp.levels, pixel.footprint, SEARCH_SHARE * lamp.size, 0.0).mip;
        if search_mip != sharp_mip {
            search = page_frame(book, lamp, at, search_mip, side, lookup);
        }
        width = hardened_width(book, lamp, face, sharp, search, side);
    }
}
    let pick = page_pick(along, lamp.levels, pixel.footprint, width, states_plain(book).y);
    // One filter call site in a loop, not two inlined copies: the blend band's second filter reuses its registers.
    var finer = 1.0;
    var mip = pick.mip;
    for (var round = 0u; round < 2u; round++) {
        var frame = search;
        if mip == sharp_mip {
            frame = sharp;
        } else if mip != search_mip {
            frame = page_frame(book, lamp, at, mip, side, lookup);
        }
        // An owner without a pinned coarsest page may hold only pages finer than the pick: read the sharp one.
        if !frame.held.found {
            frame = sharp;
        }
        let lit = page_filtered(book, lamp, face, frame, width, side);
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
fn page_view(book: Book, lamp: PagedLamp, position: vec3<f32>, side: f32) -> vec3<f32> {
    if lamp.levels == 0u || states_pool(book).w < 0.5 {
        return vec3(0.1, 0.2, 0.9);
    }
    let pool = states_pool(book);
    let from_lamp = position - lamp.position;
    let face = cube_face(from_lamp);
    let seen = face_view(from_lamp, face);
    let pick = page_pick(seen.z, lamp.levels, distance(position, states_eye(book).xyz) * pool.x, 0.0, states_plain(book).y);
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
