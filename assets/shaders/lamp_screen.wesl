import bevy_render::view::View;
import package::p2_render::lamp_book::{
    BLOCK_WORDS, Book, CODE_FIRST_BLOCK, CODE_LIT, ENTRY_CODE_SHIFT, ENTRY_MASK_SHIFT, ENTRY_RECORD, PoolParams, SCREEN_HEAD_QUADS, SCREEN_TILE_SIDE, TILE_INLINE, TILE_OWNERS_SHIFT, TILE_QUADS,
    book_header, bound_book, lamp_brightness, lamp_color, lamp_fade, lamp_list, lamp_pages, lamp_place, lamp_shadow, lamp_spot, lamp_spot_scale, list_word, pass_atlas, pool_params,
    states_eye,
};
import package::p2_render::lamp_falloff::{lamp_radial, spot_cone};
import package::p2_render::lamp_loop::{FAINT_SHARE, LAMP_SMALLEST, SEARCH_LEAST_SHARE, UNSEEN_SHARE, lamp_at};
import package::p2_render::lamp_pages::{face_uv, grazed_footprint};
import package::p2_render::lamp_tiles::{PixelShadow, cube_face, face_view, owner_point, owner_verdict, paged_shadow};
import package::p2_render::modern_base::LUMINANCE;
import package::p2_render::page_marks::{BACK_FACING, mark_owner, requests};
import package::p2_render::relief::RELIEF_MAX_TILT;
import package::p2_render::screen_pass::{view_at, viewport_uv};
import package::p2_render::shadow_common::world_lookup;

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> view: View;
@group(0) @binding(4) var normals: texture_2d<f32>;
@group(1) @binding(14) var<storage, read_write> screen_tiles: array<vec4<u32>>;
@group(1) @binding(15) var<storage, read_write> screen_blocks: array<u32>;

const GROUP_THREADS: u32 = SCREEN_TILE_SIDE * SCREEN_TILE_SIDE;
const MOST_TILE_LISTS: u32 = 4u;
const MOST_TILE_LAMPS: u32 = 256u;
const MOST_TILE_OWNERS: u32 = 64u;
const OWNER_BLOCKS: u32 = MOST_TILE_OWNERS * BLOCK_WORDS;
const NO_KEY: u32 = 0xffffffffu;
// The shared sets, NO_KEY in a free slot: the tile's list starts, its shadow owners, then its lamps.
const OWNER_KEYS: u32 = MOST_TILE_LISTS;
const LAMP_KEYS: u32 = OWNER_KEYS + MOST_TILE_OWNERS;
const TILE_KEYS: u32 = LAMP_KEYS + MOST_TILE_LAMPS;
const PIXEL_WORDS: u32 = 6u;
// A set ran out of slots, so the tile is walked inline.
const SET_FULL: u32 = 1u;
// Half the shading's cut, so a rebuilt position or a normal not quite unit length never drops a page the shading reads.
const MARK_MARGIN: f32 = 0.5;

// The tile's world bounds in whole units, to cull its lists once a tile.
var<workgroup> group_low: array<atomic<i32>, 3>;
var<workgroup> group_high: array<atomic<i32>, 3>;
var<workgroup> tile_keys: array<atomic<u32>, TILE_KEYS>;
var<workgroup> tile_list_lengths: array<atomic<u32>, MOST_TILE_LISTS>;
// Each tile lamp's bit a list it is on.
var<workgroup> tile_masks: array<atomic<u32>, MOST_TILE_LAMPS>;
var<workgroup> tile_entries: array<u32, MOST_TILE_LAMPS>;
// Each pixel's list slot, two bits a pixel in words 0 to 3, and a bit a pixel that walked a list in words 4 and 5.
var<workgroup> tile_pixels: array<atomic<u32>, PIXEL_WORDS>;
var<workgroup> tile_count: atomic<u32>;
var<workgroup> tile_over: atomic<u32>;
var<workgroup> tile_run: u32;
// Each owner's block in its slot's place, and a bit an owner slot where some pixel saw it lit at all or less than fully.
var<workgroup> owner_blocks: array<atomic<u32>, OWNER_BLOCKS>;
var<workgroup> owners_shown: array<atomic<u32>, 2>;
var<workgroup> owners_shaded: array<atomic<u32>, 2>;
// A bit an owner slot whose shadow the bounds settle dark, or lit, over the whole tile.
var<workgroup> owners_dark: array<atomic<u32>, 2>;
var<workgroup> owners_lit: array<atomic<u32>, 2>;
// Each owner slot's code, NO_KEY for an owner whose lamps leave the entries.
var<workgroup> owner_codes: array<u32, MOST_TILE_OWNERS>;
var<workgroup> tile_blocks: atomic<u32>;
var<workgroup> tile_kept: atomic<u32>;
var<workgroup> tile_placed: atomic<u32>;
// The tile's lamps listed, lighting and looked up, summed over its pixels for the frame's counts.
var<workgroup> tile_walk: array<atomic<u32>, 3>;

// The shading's share at full facing and full cone, before the falloff; brightness held at least 1 so a flickering
// lamp keeps its pages.
fn lamp_strength(book: Book, lamp: u32) -> f32 {
    return dot(sqrt(lamp_color(book, lamp) * max(lamp_brightness(book, lamp), 1.0)), LUMINANCE) * lamp_fade(book, lamp);
}

// Whether a lamp can light some point at least `nearest` units from it: the pixel test below at its best.
fn lamp_may_light(book: Book, lamps: u32, lamp: u32, nearest: f32) -> bool {
    if lamp >= lamps || lamp_fade(book, lamp) <= 0.0 {
        return false;
    }
    let radius = lamp_place(book, lamp).w;
    let x = nearest / radius;
    return nearest < radius && lamp_strength(book, lamp) * lamp_radial(x, x * x) >= LAMP_SMALLEST * MARK_MARGIN;
}

// The slot of `key` in the shared set of `size` slots from `first`, probed from `near`, taken if new; NO_KEY when the
// set is full.
fn set_slot(key: u32, near: u32, first: u32, size: u32) -> u32 {
    var probe = 0u;
    while probe < size {
        let at = first + (near + probe) % size;
        let held = atomicCompareExchangeWeak(&tile_keys[at], NO_KEY, key);
        if held.exchanged || held.old_value == key {
            return at;
        }
        if held.old_value != NO_KEY {
            probe++;
        }
    }
    return NO_KEY;
}

// The owner's slot, read without a write once the owner set is final; MOST_TILE_OWNERS where the set lacks it.
fn owner_slot(owner: u32) -> u32 {
    for (var probe = 0u; probe < MOST_TILE_OWNERS; probe++) {
        let at = (owner + probe) % MOST_TILE_OWNERS;
        let held = atomicLoad(&tile_keys[OWNER_KEYS + at]);
        if held == owner || held == NO_KEY {
            return select(MOST_TILE_OWNERS, at, held == owner);
        }
    }
    return MOST_TILE_OWNERS;
}

// A pixel's visibility of the owner in `slot`, kept as round(sqrt(v) x 255) with no dither in its byte of the owner's
// block, and whether the owner showed this pixel any light and any shade.
fn keep_visibility(slot: u32, pixel: u32, seen: f32) {
    let byte = u32(round(sqrt(saturate(seen)) * 255.0));
    atomicOr(&owner_blocks[slot * BLOCK_WORDS + pixel / 4u], byte << (8u * (pixel % 4u)));
    let bit = 1u << (slot & 31u);
    if byte > 0u {
        atomicOr(&owners_shown[slot >> 5u], bit);
    }
    if byte < 255u {
        atomicOr(&owners_shaded[slot >> 5u], bit);
    }
}

// One invocation's part: the tile's record and the run of its kept entries and blocks, and the head with the first
// tile. A view larger than the tiles buffer writes nothing, so its materials walk their own lists.
fn write_tile(workgroup: vec2<u32>, groups: vec2<u32>) {
    tile_run = NO_KEY;
    if SCREEN_HEAD_QUADS + TILE_QUADS * groups.x * groups.y > arrayLength(&screen_tiles) {
        return;
    }
    let count = atomicLoad(&tile_kept);
    let words = count + BLOCK_WORDS * atomicLoad(&tile_blocks);
    var inline_walk = atomicLoad(&tile_over) != 0u;
    var run = 0u;
    if !inline_walk && words > 0u {
        run = atomicAdd(&requests.run_words, words);
        inline_walk = run + words > arrayLength(&screen_blocks);
        tile_run = select(run, NO_KEY, inline_walk);
    }
    if inline_walk {
        atomicAdd(&requests.inline_tiles, 1u);
    }
    atomicAdd(&requests.listed, atomicLoad(&tile_walk[0]));
    atomicAdd(&requests.lighting, atomicLoad(&tile_walk[1]));
    atomicAdd(&requests.lookups, atomicLoad(&tile_walk[2]));
    var owners = 0u;
    for (var at = OWNER_KEYS; at < LAMP_KEYS; at++) {
        owners += u32(atomicLoad(&tile_keys[at]) != NO_KEY);
    }
    let counts = count | (owners << TILE_OWNERS_SHIFT) | select(0u, TILE_INLINE, inline_walk);
    let first = SCREEN_HEAD_QUADS + TILE_QUADS * (workgroup.y * groups.x + workgroup.x);
    screen_tiles[first] = vec4(counts, atomicLoad(&tile_keys[0]), atomicLoad(&tile_keys[1]), atomicLoad(&tile_keys[2]));
    screen_tiles[first + 1u] = vec4(atomicLoad(&tile_keys[3]), run, atomicLoad(&tile_pixels[0]), atomicLoad(&tile_pixels[1]));
    screen_tiles[first + 2u] = vec4(atomicLoad(&tile_pixels[2]), atomicLoad(&tile_pixels[3]), atomicLoad(&tile_pixels[4]), atomicLoad(&tile_pixels[5]));
    if all(workgroup == vec2(0u)) {
        screen_tiles[0] = vec4(view.frame_count, groups.x, 0u, 0u);
        screen_tiles[1] = bitcast<vec4<u32>>(view.clip_from_world[3]);
    }
}

@compute @workgroup_size(SCREEN_TILE_SIDE, SCREEN_TILE_SIDE, 1)
fn mark(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) local_index: u32, @builtin(workgroup_id) workgroup: vec3<u32>, @builtin(num_workgroups) workgroups: vec3<u32>) {
    let book = bound_book(vec2<f32>(textureDimensions(pass_atlas)));
    let header = book_header(book);
    let lamps = header.lamp_count;
    // A view without a normal prepass binds one texel: every lamp then counts as facing.
    let facing_known = textureDimensions(normals).x > 1u;
    for (var at = local_index; at < TILE_KEYS; at += GROUP_THREADS) {
        atomicStore(&tile_keys[at], NO_KEY);
    }
    for (var at = local_index; at < MOST_TILE_LAMPS; at += GROUP_THREADS) {
        atomicStore(&tile_masks[at], 0u);
    }
    for (var at = local_index; at < OWNER_BLOCKS; at += GROUP_THREADS) {
        atomicStore(&owner_blocks[at], 0u);
    }
    if local_index < PIXEL_WORDS {
        atomicStore(&tile_pixels[local_index], 0u);
    }
    if local_index == 0u {
        for (var axis = 0u; axis < 3u; axis++) {
            atomicStore(&group_low[axis], 0x7FFFFFFF);
            atomicStore(&group_high[axis], -0x7FFFFFFF);
        }
        for (var word = 0u; word < 2u; word++) {
            atomicStore(&owners_shown[word], 0u);
            atomicStore(&owners_shaded[word], 0u);
            atomicStore(&owners_dark[word], 0u);
            atomicStore(&owners_lit[word], 0u);
        }
        atomicStore(&tile_count, 0u);
        atomicStore(&tile_blocks, 0u);
        atomicStore(&tile_kept, 0u);
        atomicStore(&tile_placed, 0u);
        for (var count = 0u; count < 3u; count++) {
            atomicStore(&tile_walk[count], 0u);
        }
        // More lamp records than an entry holds, or no normals to walk the lamps with: every tile is walked inline.
        atomicStore(&tile_over, select(0u, SET_FULL, lamps > ENTRY_RECORD || !facing_known));
    }
    workgroupBarrier();
    let pixel = id.xy;
    let size = textureDimensions(depth);
    let z = textureLoad(depth, min(pixel, size - 1u), 0);
    let pool = pool_params(book);
    let eye = states_eye(book);
    let live = all(pixel < size) && z > 0.0 && pool.on != 0.0;
    let position = view_at(view.world_from_clip, viewport_uv(vec2<f32>(pixel) + 0.5, view.viewport), z);
    let footprint = distance(position, eye.xyz) * pool.footprint;
    let normal = select(vec3(0.0), normalize(textureLoad(normals, min(pixel, size - 1u), 0).xyz * 2.0 - 1.0), facing_known);
    let list = select(vec2(0u), lamp_list(book, header, position), live);
    if list.y != 0u {
        let low = vec3<i32>(floor(position));
        let high = vec3<i32>(ceil(position));
        for (var axis = 0u; axis < 3u; axis++) {
            atomicMin(&group_low[axis], low[axis]);
            atomicMax(&group_high[axis], high[axis]);
        }
        let slot = set_slot(list.x, list.x, 0u, MOST_TILE_LISTS);
        if slot == NO_KEY {
            atomicOr(&tile_over, SET_FULL);
        } else {
            atomicStore(&tile_list_lengths[slot], list.y);
            atomicOr(&tile_pixels[local_index / 16u], slot << (2u * (local_index % 16u)));
            atomicOr(&tile_pixels[4u + local_index / 32u], 1u << (local_index % 32u));
        }
    }
    workgroupBarrier();
    if atomicLoad(&tile_over) == 0u {
        let low = vec3<f32>(vec3(atomicLoad(&group_low[0]), atomicLoad(&group_low[1]), atomicLoad(&group_low[2])));
        let high = vec3<f32>(vec3(atomicLoad(&group_high[0]), atomicLoad(&group_high[1]), atomicLoad(&group_high[2])));
        for (var held = 0u; held < MOST_TILE_LISTS; held++) {
            let start = atomicLoad(&tile_keys[held]);
            let listed = select(min(atomicLoad(&tile_list_lengths[held]), lamps), 0u, start == NO_KEY);
            for (var i = local_index; i < listed; i += GROUP_THREADS) {
                let lamp = list_word(book, start + i);
                let center = lamp_place(book, min(lamp, lamps - 1u)).xyz;
                if lamp_may_light(book, lamps, lamp, length(max(max(low - center, center - high), vec3(0.0)))) {
                    // Probed from its owner, so the lamps of a fixture lie together, as in the lists.
                    let at = set_slot(lamp, lamp_shadow(book, lamp).owner, LAMP_KEYS, MOST_TILE_LAMPS);
                    if at == NO_KEY {
                        atomicOr(&tile_over, SET_FULL);
                    } else {
                        atomicOr(&tile_masks[at - LAMP_KEYS], 1u << held);
                    }
                }
            }
        }
    }
    workgroupBarrier();
    if atomicLoad(&tile_over) == 0u {
        for (var at = local_index; at < MOST_TILE_LAMPS; at += GROUP_THREADS) {
            let lamp = atomicLoad(&tile_keys[LAMP_KEYS + at]);
            if lamp != NO_KEY {
                let owner = lamp_shadow(book, lamp).owner;
                let held = set_slot(owner, owner, OWNER_KEYS, MOST_TILE_OWNERS);
                if held == NO_KEY {
                    atomicOr(&tile_over, SET_FULL);
                }
                // Until the owners are classified, an entry's code holds its owner's slot.
                tile_entries[atomicAdd(&tile_count, 1u)] = lamp | (atomicLoad(&tile_masks[at]) << ENTRY_MASK_SHIFT) | ((held - OWNER_KEYS) << ENTRY_CODE_SHIFT);
            }
        }
    }
    workgroupBarrier();
    if atomicLoad(&tile_over) == 0u {
        let low = vec3<f32>(vec3(atomicLoad(&group_low[0]), atomicLoad(&group_low[1]), atomicLoad(&group_low[2])));
        let high = vec3<f32>(vec3(atomicLoad(&group_high[0]), atomicLoad(&group_high[1]), atomicLoad(&group_high[2])));
        for (var at = local_index; at < MOST_TILE_OWNERS; at += GROUP_THREADS) {
            let owner = atomicLoad(&tile_keys[OWNER_KEYS + at]);
            if owner != NO_KEY {
                let settled = owner_verdict(book, owner, low, high, eye.xyz, pool);
                if settled == 0.0 {
                    atomicOr(&owners_dark[at >> 5u], 1u << (at & 31u));
                } else if settled == 1.0 {
                    atomicOr(&owners_lit[at >> 5u], 1u << (at & 31u));
                }
            }
        }
    }
    workgroupBarrier();
    // Each pixel walks its own list in its own order as the shading does, marking the pages its lamps read and, where
    // the tile keeps its lamps, keeping each owner's visibility. Facing is given the relief's most tilt, so the walk
    // reaches every lamp the shading may light; the search gate takes the share without it, as the shading does.
    let shading = atomicLoad(&tile_over) == 0u;
    let sparse = all((pixel & vec2(1u)) == vec2(0u));
    let listed = min(list.y, lamps);
    let stored_fade = eye.w == 1.0 && all(eye.xyz == view.world_position);
    // The lamps of one fixture sit together in a list and ask for the same pages: once one has asked, the rest skip.
    var marked = NO_OWNER;
    var brightest = 0.0;
    // The owner slots whose visibility this pixel kept: the first lamp of a fixture to reach the pixel keeps it.
    var walked = vec2(0u);
    let dark = vec2(atomicLoad(&owners_dark[0]), atomicLoad(&owners_dark[1]));
    let lit = vec2(atomicLoad(&owners_lit[0]), atomicLoad(&owners_lit[1]));
    var lighting = 0u;
    var lookups = 0u;
    for (var i = 0u; i < listed; i++) {
        let record = list_word(book, list.x + i);
        if record >= lamps {
            continue;
        }
        let lamp = lamp_at(book, record, position, normal, view.world_position, stored_fade, RELIEF_MAX_TILT);
        let share = dot(lamp.shown, LUMINANCE) * max(lamp.facing, 0.0);
        let faint = shading && share < FAINT_SHARE * brightest;
        let unseen = shading && share < UNSEEN_SHARE * brightest;
        if !unseen {
            marked = mark_lamp(book, record, position, normal, footprint, pool, sparse, marked, faint);
        }
        if !shading || lamp.share < LAMP_SMALLEST {
            continue;
        }
        lighting++;
        brightest = max(brightest, share);
        let owner = lamp_shadow(book, record).owner;
        let slot = owner_slot(owner);
        let bit = select(vec2(1u << (slot & 31u), 0u), vec2(0u, 1u << (slot & 31u)), slot >= 32u);
        if slot >= MOST_TILE_OWNERS || any((walked & bit) != vec2(0u)) {
            continue;
        }
        walked |= bit;
        var seen = 0.0;
        if any((lit & bit) != vec2(0u)) {
            seen = 1.0;
        } else if any((dark & bit) != vec2(0u)) {
            seen = 0.0;
        } else if unseen {
            seen = 1.0;
        } else {
            lookups++;
            seen = paged_shadow(book, owner_point(book, owner, position, normal, PixelShadow(footprint, share >= SEARCH_LEAST_SHARE * brightest, faint, pool)), world_lookup());
        }
        keep_visibility(slot, local_index, seen);
    }
    atomicAdd(&tile_walk[0], listed);
    atomicAdd(&tile_walk[1], lighting);
    atomicAdd(&tile_walk[2], lookups);
    workgroupBarrier();
    // An owner dark at every pixel that walked it leaves the entries, unless it has no pages and so lights unshadowed;
    // one fully lit at all of them reads lit; any other gets a block of its pixels' bytes.
    if shading {
        for (var at = local_index; at < MOST_TILE_OWNERS; at += GROUP_THREADS) {
            let owner = atomicLoad(&tile_keys[OWNER_KEYS + at]);
            let bit = 1u << (at & 31u);
            let shown = (atomicLoad(&owners_shown[at >> 5u]) & bit) != 0u;
            let shaded = (atomicLoad(&owners_shaded[at >> 5u]) & bit) != 0u;
            var code = CODE_LIT;
            if owner == NO_KEY || (!shown && lamp_pages(book, owner).y != 0u) {
                code = NO_KEY;
            } else if shown && shaded {
                code = CODE_FIRST_BLOCK + atomicAdd(&tile_blocks, 1u);
            }
            owner_codes[at] = code;
        }
    }
    workgroupBarrier();
    let count = atomicLoad(&tile_count);
    if shading {
        for (var at = local_index; at < count; at += GROUP_THREADS) {
            if owner_codes[tile_entries[at] >> ENTRY_CODE_SHIFT] != NO_KEY {
                atomicAdd(&tile_kept, 1u);
            }
        }
    }
    workgroupBarrier();
    if local_index == 0u {
        write_tile(workgroup.xy, workgroups.xy);
    }
    workgroupBarrier();
    if tile_run == NO_KEY {
        return;
    }
    let kept = atomicLoad(&tile_kept);
    for (var at = local_index; at < count; at += GROUP_THREADS) {
        let entry = tile_entries[at];
        let code = owner_codes[entry >> ENTRY_CODE_SHIFT];
        if code != NO_KEY {
            screen_blocks[tile_run + atomicAdd(&tile_placed, 1u)] = (entry & ((1u << ENTRY_CODE_SHIFT) - 1u)) | (code << ENTRY_CODE_SHIFT);
        }
    }
    for (var at = local_index; at < OWNER_BLOCKS; at += GROUP_THREADS) {
        let code = owner_codes[at / BLOCK_WORDS];
        if code != CODE_LIT && code != NO_KEY {
            screen_blocks[tile_run + kept + BLOCK_WORDS * (code - CODE_FIRST_BLOCK) + at % BLOCK_WORDS] = atomicLoad(&owner_blocks[at]);
        }
    }
}

const NO_OWNER: u32 = 0xffffffffu;

// The owner whose pages are now asked for: `marked` if this lamp asks for none. A `faint` lamp asks for its faint
// shadow's page alone.
fn mark_lamp(book: Book, lamp: u32, position: vec3<f32>, normal: vec3<f32>, footprint: f32, pool: PoolParams, sparse: bool, marked: u32, faint: bool) -> u32 {
    // Most listed lamps miss the pixel: their place alone rules them out, before the shadow records are read.
    let place = lamp_place(book, lamp);
    let from_lamp = position - place.xyz;
    let reach = length(from_lamp);
    if reach >= place.w || dot(normal, from_lamp) > -BACK_FACING * reach || lamp_fade(book, lamp) <= 0.0 {
        return marked;
    }
    let held = lamp_shadow(book, lamp);
    if held.owner == marked {
        return marked;
    }
    let pages = lamp_pages(book, held.owner);
    if pages.y == 0u {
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
    let grazed = grazed_footprint(footprint, normal, -from_owner / max(length(from_owner), 1e-4));
    mark_owner(pages, face, face_uv(seen), seen.z, grazed, owned.size * pool.light_scale, pool, sparse, pages.y - 1u, 0u, faint);
    return held.owner;
}
