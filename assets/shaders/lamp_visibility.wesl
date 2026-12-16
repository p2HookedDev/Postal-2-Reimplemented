import package::p2_render::lamp_book::{Book, bound_book, lamp_place, lamp_shadow, lamp_tile, list_word, pass_atlas, states_plain};
import package::p2_render::lamp_tiles::{DEPTH_STEP, LAMP_EDGE_LEAST_TEXELS, LAMP_SETTLE_SHARE, atlas_quad, cube_face, face_view, quad_lit, receiver_depth, settle_corner};
import package::p2_render::shadow_common::{SHADOW_BIAS, SHADOW_NORMAL_OFFSET, SOFT_EDGE_DISK, SOFT_EDGE_TAPS, SOFT_EDGE_UNITS, shadow_tilt};

// Matches `PatchJob` in `lamps/visibility.rs`. Block texel (i, j) is the point `origin + i * u + j * v`.
struct PatchJob {
    origin: vec3<f32>,
    groups: u32,
    u: vec3<f32>,
    list: u32,
    v: vec3<f32>,
    size: u32,
    normal: vec3<f32>,
    atlas: u32,
}

@group(1) @binding(0) var<storage, read> jobs: array<PatchJob>;
@group(1) @binding(1) var visibility: texture_storage_2d<rgba8unorm, write>;

const GROUP_SIDE: u32 = 8u;
const BLOCK_TILES: u32 = 3u;
const MOST_GROUPS: u32 = 65535u;
const EMPTY_SLOT: u32 = 0xffffffffu;
const LAMP_EDGE_MOST_TEXELS: f32 = 2.0;
// Constants here mirror `lamps/atlas.rs`.
const ATLAS_GUARD: f32 = 3.0;
const ATLAS_UNMAPPED: u32 = 7u;

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn cache(@builtin(workgroup_id) w: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let job = jobs[w.y + w.z * MOST_GROUPS];
    let texel = vec2(w.x % BLOCK_TILES, w.x / BLOCK_TILES) * GROUP_SIDE + l.xy;
    if any(texel >= vec2(job.size)) {
        return;
    }
    let book = bound_book(vec2<f32>(textureDimensions(pass_atlas)));
    let unit = states_plain(book).x;
    let at = vec2(job.atlas & 0xffffu, job.atlas >> 16u) + texel;
    for (var g = 0u; g < job.groups; g++) {
        var shown = vec4(1.0);
        for (var c = 0u; c < 4u; c++) {
            shown[c] = lamp_visibility(book, list_word(book, job.list + 4u * g + c), job, vec2<f32>(texel), unit);
        }
        textureStore(visibility, at + vec2(g * job.size, 0u), shown);
    }
}

fn lamp_visibility(book: Book, slot: u32, job: PatchJob, texel: vec2<f32>, unit: f32) -> f32 {
    if slot == EMPTY_SLOT {
        return 1.0;
    }
    let place = lamp_place(book, slot);
    let tile = plain_tile(lamp_tile(book, slot), unit);
    if tile.z <= 0.0 {
        return 1.0;
    }
    let radius = place.w;
    var seen = 0.0;
    for (var quarter = 0u; quarter < 4u; quarter++) {
        let by = texel + vec2(f32(quarter % 2u), f32(quarter / 2u)) * 0.5 - 0.25;
        let spot = job.origin + job.u * by.x + job.v * by.y;
        let to_light = place.xyz - spot;
        let distance_to = sqrt(max(dot(to_light, to_light), 1e-4));
        if distance_to >= radius {
            seen += 1.0;
            continue;
        }
        let to_lamp = to_light / distance_to;
        let normal = select(-job.normal, job.normal, dot(job.normal, to_lamp) >= 0.0);
        seen += tile_shadow(book, tile.xy, tile.z, spot, normal, place.xyz, lamp_shadow(book, slot).reach, distance_to, shadow_tilt(normal, to_lamp));
    }
    return seen * 0.25;
}

fn plain_tile(packed: u32, unit: f32) -> vec3<f32> {
    let level = (packed >> 16u) & 15u;
    if level == ATLAS_UNMAPPED {
        return vec3(0.0);
    }
    return vec3(vec2(f32(packed & 255u), f32((packed >> 8u) & 255u)) * unit, unit * f32(1u << level));
}

fn atlas_blended(book: Book, low: vec2<f32>, size: f32, at: vec2<f32>, depth: f32) -> vec2<f32> {
    let spot = clamp(at, low + 1.0, low + size - 1.0) - 0.5;
    let base = floor(spot);
    return quad_lit(spot - base, atlas_quad(book, book.side, base), depth);
}

fn square_shadow(book: Book, low: vec2<f32>, size: f32, seen: vec3<f32>, tilted: vec3<f32>, radius: f32, texel_world: f32, margin: f32) -> f32 {
    let span = 0.5 * size - ATLAS_GUARD;
    let at = low + 0.5 * size + vec2(seen.x, -seen.y) / max(seen.z, 1e-4) * span;
    let half = clamp(SOFT_EDGE_UNITS / texel_world, LAMP_EDGE_LEAST_TEXELS, LAMP_EDGE_MOST_TEXELS);
    let reach = length(seen);
    let plane = dot(tilted, seen);
    let step = seen.z / span;
    // The sun's disk, not turned per pixel. Four quads that cover its footprint settle a point all lit or all shaded
    // first; fewer leave gaps an edge slips through, and those pixels snap to hard texel blocks.
    var settled = vec2(0.0);
    for (var corner = 0; corner < 4; corner++) {
        let by = settle_corner(corner, LAMP_SETTLE_SHARE * half);
        settled += atlas_blended(book, low, size, at + by, receiver_depth(seen, tilted, reach, plane, by, step, texel_world, margin, radius));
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
        lit += atlas_blended(book, low, size, at + by, receiver_depth(seen, tilted, reach, plane, by, step, texel_world, margin, radius)).x;
    }
    return lit / f32(SOFT_EDGE_TAPS);
}

fn tile_shadow(book: Book, corner: vec2<f32>, size: f32, position: vec3<f32>, normal: vec3<f32>, lamp_position: vec3<f32>, lamp_radius: f32, distance_to: f32, tilt: f32) -> f32 {
    let texel_world = 2.0 * distance_to / size;
    let from_lamp = position + normal * (texel_world * SHADOW_NORMAL_OFFSET) - lamp_position;
    let margin = texel_world * SHADOW_BIAS * (1.0 + 0.5 * tilt) + distance_to * DEPTH_STEP;
    let face = cube_face(from_lamp);
    return square_shadow(book, corner + vec2(f32(face % 3u), f32(face / 3u)) * size, size, face_view(from_lamp, face), face_view(normal, face), lamp_radius, texel_world, margin);
}
