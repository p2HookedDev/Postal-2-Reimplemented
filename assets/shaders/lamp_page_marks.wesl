import bevy_render::view::View;
import package::p2_render::lamp_book::{Book, book_header, bound_book, lamp_brightness, lamp_color, lamp_fade, lamp_list, lamp_pages, lamp_place, lamp_shadow, lamp_spot, lamp_spot_scale, list_word, states_eye, states_plain, states_pool};
import package::p2_render::lamp_falloff::{lamp_radial, spot_cone};
import package::p2_render::lamp_loop::LAMP_SMALLEST;
import package::p2_render::lamp_pages::{PagePick, face_uv, mip_coord, page_of, page_pick, page_word};
import package::p2_render::lamp_tiles::{SEARCH_SHARE, cube_face, face_view};
import package::p2_render::modern_base::LUMINANCE;
import package::p2_render::screen_pass::{view_at, viewport_uv};

struct Requests {
    count: atomic<u32>,
    words: array<u32>,
}

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> view: View;
@group(0) @binding(2) var<storage, read_write> marks: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> requests: Requests;
@group(0) @binding(4) var normals: texture_2d<f32>;

const GROUP_SIDE: u32 = 8u;
const MOST_REQUESTS: u32 = 16384u;
// The most lamps a group culls from its shared list; a longer list is walked by every pixel.
const MOST_GROUP_LAMPS: u32 = 256u;
// Half the shading's cut, so a rebuilt position or a normal not quite unit length never drops a page the shading reads.
const MARK_MARGIN: f32 = 0.5;
// The shading gives no light where its normal faces away from the lamp; the prepass normal may lack the relief, so
// only a surface turned clearly away skips its pages.
const BACK_FACING: f32 = -0.25;
// Marks a word as the blend band's next mip: the CPU gives it a slot only when no page a pixel reads loses one.
const OPTIONAL_WORD: u32 = 0x80000000u;

// The group's world bounds in whole units and the range of its pixels' lamp lists, to cull the list once a group.
var<workgroup> group_low: array<atomic<i32>, 3>;
var<workgroup> group_high: array<atomic<i32>, 3>;
var<workgroup> group_list_low: array<atomic<u32>, 2>;
var<workgroup> group_list_high: array<atomic<u32>, 2>;
var<workgroup> group_lamp_count: atomic<u32>;
var<workgroup> group_lamps: array<u32, MOST_GROUP_LAMPS>;

// `need`: 0 for a page a pixel reads, OPTIONAL_WORD for a blend band's next mip; each has its own half of the marks.
fn mark_word(word: u32, need: u32) {
    let half = arrayLength(&marks) / 2u;
    if (word >> 5u) >= half {
        return;
    }
    let index = (word >> 5u) + select(0u, half, need != 0u);
    let bit = 1u << (word & 31u);
    if (atomicLoad(&marks[index]) & bit) != 0u {
        return;
    }
    if (atomicOr(&marks[index], bit) & bit) != 0u {
        return;
    }
    let at = atomicAdd(&requests.count, 1u);
    if at < MOST_REQUESTS {
        requests.words[at] = word | need;
    }
}

fn mark_mip(pages: vec2<u32>, face: u32, uv: vec2<f32>, mip: u32, need: u32) {
    mark_word(page_word(pages.x, pages.y, face, mip, page_of(mip_coord(uv, pages.y, mip), pages.y, mip)), need);
}

fn mark_pick(pages: vec2<u32>, face: u32, uv: vec2<f32>, pick: PagePick) {
    mark_mip(pages, face, uv, pick.mip, 0u);
    if pick.blend > 0.0 {
        mark_mip(pages, face, uv, pick.mip + 1u, OPTIONAL_WORD);
    }
}

// The shading's share at full facing and full cone, before the falloff; brightness held at least 1 so a flickering
// lamp keeps its pages.
fn lamp_strength(book: Book, lamp: u32) -> f32 {
    return dot(sqrt(lamp_color(book, lamp) * max(lamp_brightness(book, lamp), 1.0)), LUMINANCE) * lamp_fade(book, lamp);
}

// Whether a lamp can mark a page for some point at least `nearest` units from it: the pixel test below at its best.
fn lamp_may_mark(book: Book, lamps: u32, lamp: u32, nearest: f32) -> bool {
    if lamp >= lamps || lamp_pages(book, lamp_shadow(book, lamp).owner).y == 0u || lamp_fade(book, lamp) <= 0.0 {
        return false;
    }
    let radius = lamp_place(book, lamp).w;
    let x = nearest / radius;
    return nearest < radius && lamp_strength(book, lamp) * lamp_radial(x, x * x) >= LAMP_SMALLEST * MARK_MARGIN;
}

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn mark(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) local_index: u32) {
    if local_index == 0u {
        for (var axis = 0u; axis < 3u; axis++) {
            atomicStore(&group_low[axis], 0x7FFFFFFF);
            atomicStore(&group_high[axis], -0x7FFFFFFF);
        }
        for (var part = 0u; part < 2u; part++) {
            atomicStore(&group_list_low[part], 0xFFFFFFFFu);
            atomicStore(&group_list_high[part], 0u);
        }
        atomicStore(&group_lamp_count, 0u);
    }
    workgroupBarrier();
    let pixel = id.xy;
    let size = textureDimensions(depth);
    let z = textureLoad(depth, min(pixel, size - 1u), 0);
    let book = bound_book(vec2(0.0));
    let pool = states_pool(book);
    let band = states_plain(book).y;
    let live = all(pixel < size) && z > 0.0 && pool.w != 0.0;
    let position = view_at(view.world_from_clip, viewport_uv(vec2<f32>(pixel) + 0.5, view.viewport), z);
    let footprint = distance(position, states_eye(book).xyz) * pool.x;
    // A view without a normal prepass binds one texel: every lamp then counts as facing.
    let facing_known = textureDimensions(normals).x > 1u;
    let normal = select(vec3(0.0), normalize(textureLoad(normals, min(pixel, size - 1u), 0).xyz * 2.0 - 1.0), facing_known);
    let header = book_header(book);
    let lamps = header.lamp_count;
    let list = select(vec2(0u), lamp_list(book, header, position), live);
    if list.y != 0u {
        let low = vec3<i32>(floor(position));
        let high = vec3<i32>(ceil(position));
        for (var axis = 0u; axis < 3u; axis++) {
            atomicMin(&group_low[axis], low[axis]);
            atomicMax(&group_high[axis], high[axis]);
        }
        for (var part = 0u; part < 2u; part++) {
            atomicMin(&group_list_low[part], list[part]);
            atomicMax(&group_list_high[part], list[part]);
        }
    }
    workgroupBarrier();
    let group_list = vec2(atomicLoad(&group_list_low[0]), atomicLoad(&group_list_low[1]));
    let one_list = all(group_list == vec2(atomicLoad(&group_list_high[0]), atomicLoad(&group_list_high[1]))) && group_list.y <= MOST_GROUP_LAMPS;
    if one_list {
        let low = vec3<f32>(vec3(atomicLoad(&group_low[0]), atomicLoad(&group_low[1]), atomicLoad(&group_low[2])));
        let high = vec3<f32>(vec3(atomicLoad(&group_high[0]), atomicLoad(&group_high[1]), atomicLoad(&group_high[2])));
        for (var i = local_index; i < min(group_list.y, lamps); i += GROUP_SIDE * GROUP_SIDE) {
            let lamp = list_word(book, group_list.x + i);
            let center = lamp_place(book, min(lamp, lamps - 1u)).xyz;
            if lamp_may_mark(book, lamps, lamp, length(max(max(low - center, center - high), vec3(0.0)))) {
                group_lamps[atomicAdd(&group_lamp_count, 1u)] = lamp;
            }
        }
    }
    workgroupBarrier();
    if !live || list.y == 0u {
        return;
    }
    let sparse = all((id.xy & vec2(1u)) == vec2(0u));
    // The lamps of one fixture sit together in a list and ask for the same pages: once one has asked, the rest skip.
    var marked = NO_OWNER;
    if one_list {
        let count = atomicLoad(&group_lamp_count);
        for (var i = 0u; i < count; i++) {
            marked = mark_lamp(book, group_lamps[i], position, normal, footprint, pool, band, sparse, marked);
        }
        return;
    }
    for (var i = 0u; i < min(list.y, lamps); i++) {
        let lamp = list_word(book, list.x + i);
        if lamp < lamps {
            marked = mark_lamp(book, lamp, position, normal, footprint, pool, band, sparse, marked);
        }
    }
}

const NO_OWNER: u32 = 0xffffffffu;

// The owner whose pages are now asked for: `marked` if this lamp asks for none.
fn mark_lamp(book: Book, lamp: u32, position: vec3<f32>, normal: vec3<f32>, footprint: f32, pool: vec4<f32>, band: f32, sparse: bool, marked: u32) -> u32 {
    let held = lamp_shadow(book, lamp);
    if held.owner == marked {
        return marked;
    }
    let pages = lamp_pages(book, held.owner);
    if pages.y == 0u {
        return marked;
    }
    let place = lamp_place(book, lamp);
    let from_lamp = position - place.xyz;
    let reach = length(from_lamp);
    let fade = lamp_fade(book, lamp);
    if reach >= place.w || fade <= 0.0 || dot(normal, from_lamp) > -BACK_FACING * reach {
        return marked;
    }
    var cone = 1.0;
    let spot_scale = lamp_spot_scale(book, lamp);
    if spot_scale > 0.0 {
        let spot = lamp_spot(book, lamp);
        let share = dot(spot.xyz, from_lamp / max(reach, 1e-4)) * spot_scale + spot.w;
        if share <= 0.0 {
            return marked;
        }
        cone = spot_cone(share);
    }
    let x = reach / place.w;
    if lamp_strength(book, lamp) * lamp_radial(x, x * x) * cone < LAMP_SMALLEST * MARK_MARGIN {
        return marked;
    }
    // The pages hold the shadow seen from the owner's place, as far as the owner's reach.
    let owned = lamp_shadow(book, held.owner);
    let from_owner = position - lamp_place(book, held.owner).xyz;
    if length(from_owner) >= owned.reach {
        return marked;
    }
    let face = cube_face(from_owner);
    let seen = face_view(from_owner, face);
    let uv = face_uv(seen);
    let size = owned.size * pool.y;
    let sharp = page_pick(seen.z, pages.y, footprint, 0.0, band);
    let widest = page_pick(seen.z, pages.y, footprint, size, band);
    mark_pick(pages, face, uv, sharp);
    // The search reads its pick's mip alone, never a blend partner.
    mark_mip(pages, face, uv, page_pick(seen.z, pages.y, footprint, SEARCH_SHARE * size, 0.0).mip, 0u);
    mark_pick(pages, face, uv, widest);
    // The filter reads a mip between these only where an edge's width falls there. A page there spans over a hundred
    // pixels, so one pixel in each 2x2 block asks for it.
    if sparse {
        for (var mip = sharp.mip + 1u; mip < widest.mip; mip++) {
            mark_mip(pages, face, uv, mip, 0u);
        }
    }
    return held.owner;
}
