// The occlusion, sun contact and sky visibility maths are ported from NVForever (GPL-3.0-or-later).
import bevy_render::view::View;
import package::p2_render::screen_reads::SCREEN_AO_PIXELS;
import package::p2_render::screen_pass::{pattern, view_at, viewport_uv};
import package::p2_render::lamp_book::{book_header, bound_book, entry_lamp, lamp_brightness, lamp_color, lamp_fade, lamp_list, lamp_place, lamp_spot, lamp_spot_scale, list_word, screen_across, screen_run, screen_word};
import package::p2_render::lamp_falloff::{lamp_radial, spot_cone};

struct AoParams {
    sun_view: vec4<f32>,
    sun_light: f32,
    half_size: vec2<u32>,
    full_size: vec2<u32>,
    slices: u32,
    steps: u32,
    contact_steps: u32,
    sky_on: u32,
    ao_from: u32,
    radius: f32,
    sky_radius: f32,
}

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var normals: texture_2d<f32>;
@group(0) @binding(2) var pyramid0: texture_storage_2d<r32float, write>;
@group(0) @binding(3) var pyramid1: texture_storage_2d<r32float, write>;
@group(0) @binding(4) var pyramid: texture_2d<f32>;
@group(0) @binding(5) var<uniform> view: View;
@group(0) @binding(6) var<uniform> params: AoParams;
@group(0) @binding(7) var occlusion_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var occluded: texture_2d<f32>;
@group(0) @binding(9) var screen: texture_storage_2d<rgba32float, write>;
@group(0) @binding(10) var pyramid2: texture_storage_2d<r32float, write>;

const GROUP_SIDE: u32 = 8u;
const PYRAMID_SIDE: u32 = 16u;
const PYRAMID_LEVELS: u32 = 3u;
const PYRAMID_TILE: u32 = PYRAMID_SIDE * PYRAMID_SIDE;
const PI: f32 = 3.14159265;
const HALF_PI: f32 = 1.57079633;
const SKY_DISTANCE: f32 = 60000.0;
const OPEN_PACKED: f32 = 16777215.0;
const AO_WRITTEN_TEXEL = vec2<u32>(3u, 0u);
const PATTERN_CELLS: f32 = 16.0;
const FACING_LEAST: f32 = 0.05;
const DEPTH_BIAS: f32 = 0.0015;
const DEPTH_BIAS_MOST: f32 = 0.05;
const MIP_PIXELS: f32 = 4.0;
const SIDE_BASE: f32 = 0.55;
const SIDE_UP: f32 = 0.95;
const WORLD_UP = vec3<f32>(0.0, 1.0, 0.0);
const EVEN_SIDES = vec3<f32>(0.0);
const NONE_SKIPPED: f32 = 0.0;
const AO_STRENGTH: f32 = 0.92;
const AO_FADE_FROM: f32 = 4000.0;
const AO_FADE_TO: f32 = 7000.0;
const AO_SCREEN_SHARE: f32 = 80.0 / 1080.0;
const AO_FIRST_REACH: f32 = 1.0;
const AO_FALLOFF_FROM: f32 = 0.25;
const AO_THIN_DECAY: f32 = 0.25;
const AO_RISE: f32 = 1.0;
const SKY_SLICES: u32 = 2u;
const SKY_STEPS: u32 = 8u;
const SKY_SCREEN_SHARE: f32 = AO_SCREEN_SHARE * 1.6;
const SKY_FIRST_REACH: f32 = 3.0;
const SKY_LEAST_REACH: f32 = 4.0;
const SKY_FALLOFF_FROM: f32 = 0.35;
const SKY_FADE_FROM: f32 = 3200.0;
const SKY_FADE_TO: f32 = 6500.0;
const SKY_RISE: f32 = 0.22;
const SKY_DECAY: f32 = 0.55;
const CONTACT_LENGTH: f32 = 24.0;
const CONTACT_LENGTH_GROWTH = vec2<f32>(0.75, 0.0003);
const CONTACT_SHORTEST: f32 = 14.0;
const CONTACT_LONGEST: f32 = 32.0;
const CONTACT_NORMAL_LIFT = vec2<f32>(0.25, 0.001);
const CONTACT_SUN_LIFT = vec2<f32>(0.30, 0.0008);
const CONTACT_NEAR_MARGIN: f32 = 1.15;
const CONTACT_SPAN_PIXELS: f32 = 24.0;
const CONTACT_SIDE_PIXELS: f32 = 3.0;
const CONTACT_LEAST_GAP = vec2<f32>(0.30, 0.001);
const CONTACT_THICKNESS = vec2<f32>(3.2, 0.004);
const CONTACT_TAIL_FROM: f32 = 0.75;
const CONTACT_THICK_FADE: f32 = 0.7;
const CONTACT_EDGE_FADE: f32 = 0.06;
const CONTACT_HIT: f32 = 0.34;
const CONTACT_DARKEST: f32 = 0.28;
const CONTACT_FADE_FROM: f32 = 160.0;
const CONTACT_FADE_TO: f32 = 380.0;
const CONTACT_FACING_LEAST: f32 = 0.02;
const CONTACT_FACING_FULL: f32 = 0.14;
// Caps the cell list walk only: the lamp screen places a tile's entries in no fixed order, so a cap there would flicker.
const CONTACT_MOST_LAMPS: u32 = 64u;
const LUMINANCE: vec3<f32> = vec3(0.2126, 0.7152, 0.0722);
const DENOISE_TOLERANCE: f32 = 0.03;
const DENOISE_EDGE_TAP: f32 = 0.5;
const DENOISE_REACH: u32 = 2u;
const GROUP_THREADS: u32 = GROUP_SIDE * GROUP_SIDE;
const TILE_WIDE: u32 = GROUP_SIDE + 2u * DENOISE_REACH;
const TILE_TEXELS: u32 = TILE_WIDE * (GROUP_SIDE * SCREEN_AO_PIXELS + 2u * DENOISE_REACH);
const TILE_ROUNDS: u32 = (TILE_TEXELS + GROUP_THREADS - 1u) / GROUP_THREADS;
const STEP_REJECT: f32 = 0.2;
const NO_STEP: f32 = 3.4e38;

struct Pixel {
    centre: vec2<f32>,
    here: vec3<f32>,
    eye: vec3<f32>,
    normal: vec3<f32>,
    rotation: f32,
    offset: f32,
    dist: f32,
}

struct March {
    at: Pixel,
    bias: f32,
    radius: f32,
    falloff_from: f32,
    decay: f32,
    rise: f32,
    steps: u32,
    first: f32,
    on_screen: f32,
}

struct Slice {
    tangent: vec3<f32>,
    gamma: f32,
    sin_g: f32,
    cos_g: f32,
    share: f32,
}

struct Taps {
    front: vec3<f32>,
    back: vec3<f32>,
}

// Reverse-Z: the second-farthest of the block, so a surface covering at most half of it does not grow.
fn second_smallest(block: vec4<f32>) -> f32 {
    return min(max(min(block.x, block.y), min(block.z, block.w)), min(max(block.x, block.y), max(block.z, block.w)));
}

fn first_level(cell: vec2<u32>) -> f32 {
    let last = params.full_size - 1u;
    let at = cell * 2u;
    let block = vec4(
        textureLoad(depth, min(at, last), 0),
        textureLoad(depth, min(at + vec2(1u, 0u), last), 0),
        textureLoad(depth, min(at + vec2(0u, 1u), last), 0),
        textureLoad(depth, min(at + vec2(1u, 1u), last), 0),
    );
    return second_smallest(block);
}

var<workgroup> pyramid_tile: array<f32, PYRAMID_TILE>;

fn tile_level1(at: vec2<u32>) -> f32 {
    return pyramid_tile[at.y * PYRAMID_SIDE + at.x];
}

@compute @workgroup_size(PYRAMID_SIDE, PYRAMID_SIDE, 1)
fn pyramid_levels(@builtin(workgroup_id) chunk: vec3<u32>, @builtin(local_invocation_id) inside: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let size0 = params.half_size;
    let size1 = max(size0 >> vec2(1u), vec2(1u));
    let size2 = max(size0 >> vec2(2u), vec2(1u));
    let last0 = size0 - 1u;
    let cell1 = chunk.xy * PYRAMID_SIDE + inside.xy;
    let at = cell1 * 2u;
    let block = vec4(
        first_level(min(at, last0)),
        first_level(min(at + vec2(1u, 0u), last0)),
        first_level(min(at + vec2(0u, 1u), last0)),
        first_level(min(at + vec2(1u, 1u), last0)),
    );
    // No cell1 < size1 test here: an odd level 0's last column and row belong to threads past level 1's edge.
    for (var k = 0u; k < 4u; k++) {
        let texel = at + vec2(k & 1u, k >> 1u);
        if all(texel < size0) {
            textureStore(pyramid0, texel, vec4(block[k], 0.0, 0.0, 0.0));
        }
    }
    let level1 = second_smallest(block);
    if all(cell1 < size1) {
        textureStore(pyramid1, cell1, vec4(level1, 0.0, 0.0, 0.0));
    }
    pyramid_tile[lane] = level1;
    workgroupBarrier();
    let cell2 = chunk.xy * (PYRAMID_SIDE / 2u) + inside.xy;
    if all(inside.xy < vec2(PYRAMID_SIDE / 2u)) && all(cell2 < size2) {
        let last1 = size1 - 1u;
        let origin = chunk.xy * PYRAMID_SIDE;
        let at2 = cell2 * 2u;
        let quad = vec4(
            tile_level1(min(at2, last1) - origin),
            tile_level1(min(at2 + vec2(1u, 0u), last1) - origin),
            tile_level1(min(at2 + vec2(0u, 1u), last1) - origin),
            tile_level1(min(at2 + vec2(1u, 1u), last1) - origin),
        );
        textureStore(pyramid2, cell2, vec4(second_smallest(quad), 0.0, 0.0, 0.0));
    }
}

fn view_position(at: vec2<f32>, z: f32) -> vec3<f32> {
    return view_at(view.view_from_clip, viewport_uv(at, view.viewport), z);
}

fn screen_position(seen: vec3<f32>) -> vec2<f32> {
    let clip = view.clip_from_view * vec4(seen, 1.0);
    let ndc = clip.xy / clip.w;
    return view.viewport.xy + (vec2(ndc.x, -ndc.y) * 0.5 + 0.5) * view.viewport.zw;
}

fn screen_reach(radius: f32, dist: f32, most: f32) -> f32 {
    let height = view.viewport.w;
    return min(radius * view.clip_from_view[1][1] * 0.5 * height / dist, most * height);
}

fn depth_checked(at: vec2<i32>) -> f32 {
    if any(at < vec2(0)) || any(at >= vec2<i32>(params.full_size)) {
        return 0.0;
    }
    return textureLoad(depth, at, 0);
}

fn depth_near(q: vec2<f32>, mip: u32) -> vec3<f32> {
    if mip == 0u {
        let texel = vec2<u32>(q);
        return vec3(vec2<f32>(texel) + 0.5, textureLoad(depth, texel, 0));
    }
    let level = mip - 1u;
    let scale = f32(1u << mip);
    let cell = min(vec2<u32>(q / scale), max(params.half_size >> vec2(level), vec2(1u)) - 1u);
    return vec3((vec2<f32>(cell) + 0.5) * scale, textureLoad(pyramid, cell, level).r);
}

fn tap_offset(here: vec3<f32>, q: vec2<f32>, mip: u32) -> vec3<f32> {
    if any(q < vec2(0.0)) || any(q >= vec2<f32>(params.full_size)) {
        return vec3(0.0);
    }
    let found = depth_near(q, mip);
    if found.z <= 0.0 {
        return vec3(0.0);
    }
    return view_position(found.xy, found.z) - here;
}

fn horizon_sample(m: March, raw: vec3<f32>, lowest: f32) -> vec2<f32> {
    let raw_dd = dot(raw, raw);
    if raw_dd < 1e-8 {
        return vec2(lowest, 0.0);
    }
    let delta = raw - m.at.eye * m.bias;
    let cosine = dot(delta, m.at.eye) * inverseSqrt(max(dot(delta, delta), 1e-4));
    let weight = 1.0 - smoothstep(m.falloff_from, 1.0, raw_dd / (m.radius * m.radius));
    // Ground seen far behind an occluder is out of reach, so like the sky it says nothing about the occluder's thickness.
    return vec2(mix(lowest, cosine, weight), m.decay * weight);
}

// A lower sample pulls the horizon only part way down, so a thin occluder does not stand for a wall.
fn raised(h: f32, tap: vec2<f32>, lowest: f32, rise: f32) -> f32 {
    return select(mix(h, max(tap.x, lowest), tap.y), mix(h, tap.x, rise), tap.x > h);
}

fn slice_of(dir: vec2<f32>, normal: vec3<f32>, eye: vec3<f32>) -> Slice {
    let along = vec3(dir.x, -dir.y, 0.0);
    let tangent = normalize(along - eye * dot(along, eye));
    let nt = dot(normal, tangent);
    let nv = dot(normal, eye);
    let share = length(vec2(nt, nv));
    let gamma = select(0.0, atan2(nt, nv), share > 1e-6);
    return Slice(tangent, gamma, sin(gamma), cos(gamma), share);
}

fn step_reach(m: March, j: u32) -> f32 {
    let f = (f32(j) + m.at.offset) / f32(m.steps);
    return m.first + f * f * (m.on_screen - m.first);
}

fn taps_at(p: Pixel, dir: vec2<f32>, reach: f32) -> Taps {
    let mip = min(u32(max(floor(log2(reach / MIP_PIXELS)), 0.0)), PYRAMID_LEVELS);
    return Taps(tap_offset(p.here, p.centre + dir * reach, mip), tap_offset(p.here, p.centre - dir * reach, mip));
}

fn walked(m: March, h: vec2<f32>, t: Taps, s: Slice) -> vec2<f32> {
    return vec2(raised(h.x, horizon_sample(m, t.front, -s.sin_g), -s.sin_g, m.rise), raised(h.y, horizon_sample(m, t.back, s.sin_g), s.sin_g, m.rise));
}

fn walk(m: March, start: vec2<f32>, dir: vec2<f32>, s: Slice, skipped: f32) -> vec2<f32> {
    var h = start;
    for (var j = 0u; j < m.steps; j++) {
        let reach = step_reach(m, j);
        if reach > skipped {
            h = walked(m, h, taps_at(m.at, dir, reach), s);
        }
    }
    return h;
}

fn horizon_angles(h: vec2<f32>, s: Slice) -> vec2<f32> {
    return vec2(max(-acos(clamp(h.y, -1.0, 1.0)), s.gamma - HALF_PI), min(acos(clamp(h.x, -1.0, 1.0)), s.gamma + HALF_PI));
}

fn visible_arc(h: f32, s: Slice) -> f32 {
    return 0.25 * (s.cos_g - cos(2.0 * h - s.gamma) + 2.0 * h * s.sin_g);
}

fn slice_dir(p: Pixel, k: u32, slices: u32) -> vec2<f32> {
    let phi = (f32(k) + p.rotation) * PI / f32(slices);
    return vec2(cos(phi), sin(phi));
}

fn arc_shares(h: vec2<f32>, s: Slice, up: vec3<f32>) -> vec2<f32> {
    let lean = dot(s.tangent, up);
    let weights = SIDE_BASE + SIDE_UP * max(vec2(-lean, lean), vec2(0.0));
    return s.share * vec2(
        weights.x * visible_arc(h.x, s) + weights.y * visible_arc(h.y, s),
        weights.x * visible_arc(s.gamma - HALF_PI, s) + weights.y * visible_arc(s.gamma + HALF_PI, s),
    );
}

// Divided by the same slices with nothing in the way, so open ground is exactly 1 at any slice count.
fn open_share(sum: vec2<f32>) -> f32 {
    if sum.y <= 1e-5 {
        return 1.0;
    }
    return clamp(sum.x / sum.y, 0.0, 1.0);
}

fn visibility(m: March, slices: u32, up: vec3<f32>) -> f32 {
    var sum = vec2(0.0);
    for (var k = 0u; k < slices; k++) {
        let dir = slice_dir(m.at, k, slices);
        let s = slice_of(dir, m.at.normal, m.at.eye);
        sum += arc_shares(horizon_angles(walk(m, vec2(-s.sin_g, s.sin_g), dir, s, NONE_SKIPPED), s), s, up);
    }
    return open_share(sum);
}

// Within the occlusion's reach the sky reuses its taps, then walks on alone; both need the same slices.
fn shared_visibility(ao: March, sky: March, up: vec3<f32>) -> vec2<f32> {
    var near = vec2(0.0);
    var far = vec2(0.0);
    for (var k = 0u; k < SKY_SLICES; k++) {
        let dir = slice_dir(ao.at, k, SKY_SLICES);
        let s = slice_of(dir, ao.at.normal, ao.at.eye);
        var ao_h = vec2(-s.sin_g, s.sin_g);
        var sky_h = ao_h;
        for (var j = 0u; j < ao.steps; j++) {
            let t = taps_at(ao.at, dir, step_reach(ao, j));
            ao_h = walked(ao, ao_h, t, s);
            sky_h = walked(sky, sky_h, t, s);
        }
        near += arc_shares(horizon_angles(ao_h, s), s, EVEN_SIDES);
        far += arc_shares(horizon_angles(walk(sky, sky_h, dir, s, ao.on_screen), s), s, up);
    }
    return vec2(open_share(near), open_share(far));
}

// Ambient occlusion in x, sky visibility in y.
fn ambient_and_sky(p: Pixel) -> vec2<f32> {
    let ao_fade = 1.0 - smoothstep(AO_FADE_FROM, AO_FADE_TO, p.dist);
    let ao_reach = screen_reach(params.radius, p.dist, AO_SCREEN_SHARE);
    let ao_bias = min(length(p.here) * DEPTH_BIAS, params.radius * DEPTH_BIAS_MOST);
    let ao = March(p, ao_bias, params.radius, AO_FALLOFF_FROM, AO_THIN_DECAY, AO_RISE, params.steps, AO_FIRST_REACH, ao_reach);
    let sky_fade = 1.0 - smoothstep(SKY_FADE_FROM, SKY_FADE_TO, p.dist);
    let sky_reach = screen_reach(params.sky_radius, p.dist, SKY_SCREEN_SHARE);
    let sky_bias = min(length(p.here) * DEPTH_BIAS, params.sky_radius * DEPTH_BIAS_MOST);
    let sky = March(p, sky_bias, params.sky_radius, SKY_FALLOFF_FROM, SKY_DECAY, SKY_RISE, SKY_STEPS, SKY_FIRST_REACH, sky_reach);
    let up = normalize((view.view_from_world * vec4(WORLD_UP, 0.0)).xyz);
    let ao_on = params.slices > 0u && !(ao_fade <= 0.0 || ao_reach < AO_FIRST_REACH);
    let sky_on = params.sky_on == 1u && !(sky_fade <= 0.0 || sky_reach < SKY_LEAST_REACH);
    var open = vec2(1.0);
    if ao_on && sky_on && params.slices == SKY_SLICES {
        open = shared_visibility(ao, sky, up);
    } else {
        if ao_on {
            open.x = visibility(ao, params.slices, EVEN_SIDES);
        }
        if sky_on {
            open.y = visibility(sky, SKY_SLICES, up);
        }
    }
    let lit = vec2(mix(1.0, 1.0 - AO_STRENGTH * (1.0 - open.x), ao_fade), mix(1.0, open.y, sky_fade));
    return select(vec2(1.0), lit, vec2(ao_on, sky_on));
}

struct ContactStep {
    t: f32,
    probe_z: f32,
    at: vec2<f32>,
    z: f32,
}

// The one contact shadow marches toward the pixel's direct light: the sun and every lamp in reach, each by its
// unshadowed brightness; lights from opposite sides weaken it. Where the lamp screen holds the pixel, its lamps are the
// tile's entries in the pixel's list, so a lamp the screen found dark over the whole tile does not pull the way.
fn contact_way(p: Pixel) -> vec4<f32> {
    let world = (view.world_from_view * vec4(p.here, 1.0)).xyz;
    let normal = (view.world_from_view * vec4(p.normal, 0.0)).xyz;
    var way = vec3(0.0);
    var weight = 0.0;
    var strength = 0.0;
    let sun = normalize(params.sun_view.xyz);
    let sun_share = params.sun_light * max(dot(p.normal, sun), 0.0);
    if params.sun_view.w > 0.0 && sun_share > 0.0 {
        way += sun * sun_share;
        weight += sun_share;
        strength += sun_share * params.sun_view.w;
    }
    let book = bound_book(vec2(0.0));
    let header = book_header(book);
    let list = lamp_list(book, header, world);
    var walk = vec3(list.x, min(list.y, CONTACT_MOST_LAMPS), 0u);
    let across = screen_across(book, view.frame_count, view.clip_from_world[3]);
    if across != 0u {
        let run = screen_run(book, across, vec2<u32>(p.centre), list.x).xyz;
        walk = select(walk, run, run.z != 0u);
    }
    for (var i = 0u; i < walk.y; i++) {
        var lamp = header.lamp_count;
        if walk.z == 0u {
            lamp = list_word(book, walk.x + i);
        } else {
            lamp = entry_lamp(screen_word(book, walk.x + i), walk.z, lamp);
        }
        if lamp >= header.lamp_count {
            continue;
        }
        let place = lamp_place(book, lamp);
        let to_light = place.xyz - world;
        let x2 = dot(to_light, to_light) / (place.w * place.w);
        let to_lamp = to_light * inverseSqrt(max(dot(to_light, to_light), 1e-4));
        let facing = dot(normal, to_lamp);
        if x2 >= 1.0 || facing <= 0.0 {
            continue;
        }
        var cone = lamp_fade(book, lamp);
        let spot_scale = lamp_spot_scale(book, lamp);
        if spot_scale > 0.0 {
            let spot = lamp_spot(book, lamp);
            cone *= spot_cone(dot(-spot.xyz, to_lamp) * spot_scale + spot.w);
        }
        let share = dot(sqrt(lamp_color(book, lamp) * lamp_brightness(book, lamp)), LUMINANCE) * lamp_radial(sqrt(x2), x2) * cone * facing;
        way += (view.view_from_world * vec4(to_lamp, 0.0)).xyz * share;
        weight += share;
        strength += share;
    }
    if weight <= 1e-5 {
        return vec4(0.0);
    }
    return vec4(normalize(way), strength / weight * length(way) / weight);
}

fn light_contact(p: Pixel) -> f32 {
    if p.dist >= CONTACT_FADE_TO {
        return 1.0;
    }
    let toward = contact_way(p);
    let sun = toward.xyz;
    let facing = dot(p.normal, sun);
    if toward.w <= 0.0 || facing <= CONTACT_FACING_LEAST {
        return 1.0;
    }
    let grow = vec2(1.0, p.dist);
    let ray = clamp(CONTACT_LENGTH * dot(CONTACT_LENGTH_GROWTH, grow), CONTACT_SHORTEST, CONTACT_LONGEST);
    let start = p.here + p.normal * dot(CONTACT_NORMAL_LIFT, grow) + sun * dot(CONTACT_SUN_LIFT, grow);
    let near = view.clip_from_view[3][2];
    var reach = 1.0;
    if sun.z > 1e-4 {
        let room = -near * CONTACT_NEAR_MARGIN - start.z;
        if room <= 0.0 {
            return 1.0;
        }
        reach = min(1.0, room / (sun.z * ray));
    }
    let from_pixel = screen_position(start);
    let span_pixels = screen_position(start + sun * (ray * reach)) - from_pixel;
    let span = length(span_pixels);
    if span > CONTACT_SPAN_PIXELS {
        reach *= CONTACT_SPAN_PIXELS / span;
    }
    let along = select(vec2(1.0, 0.0), span_pixels / max(span, 1e-4), span > 1e-3);
    let side = vec2(-along.y, along.x) * CONTACT_SIDE_PIXELS;
    let least = dot(CONTACT_LEAST_GAP, grow);
    let thickness = dot(CONTACT_THICKNESS, grow);
    let size = vec2<f32>(params.full_size);
    var hit = 0.0;
    var ahead: ContactStep;
    for (var i = 0u; i <= params.contact_steps; i++) {
        let tap = ahead;
        if i < params.contact_steps {
            let t = (f32(i) + p.rotation) / f32(params.contact_steps) * reach;
            let probe = start + sun * (ray * t);
            let at = screen_position(probe);
            let z = textureLoad(depth, vec2<u32>(clamp(at, vec2(0.0), size - 1.0)), 0);
            ahead = ContactStep(t, probe.z, at, z);
        }
        if i == 0u {
            continue;
        }
        if any(tap.at < vec2(0.0)) || any(tap.at >= size) {
            break;
        }
        if tap.z <= 0.0 {
            continue;
        }
        let gap = -tap.probe_z - near / tap.z;
        if gap <= least || gap >= thickness {
            continue;
        }
        let left = depth_checked(vec2<i32>(floor(tap.at + side)));
        let right = depth_checked(vec2<i32>(floor(tap.at - side)));
        if left <= 0.0 || right <= 0.0 {
            continue;
        }
        let wide = -tap.probe_z - near / min(tap.z, min(left, right));
        if wide > least && wide < thickness {
            let uv = tap.at / size;
            let edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
            let confidence = (1.0 - smoothstep(CONTACT_TAIL_FROM, 1.0, tap.t)) * (1.0 - smoothstep(thickness * CONTACT_THICK_FADE, thickness, wide)) * smoothstep(0.0, CONTACT_EDGE_FADE, edge);
            hit += confidence * CONTACT_HIT;
        }
    }
    let strength = toward.w * (1.0 - smoothstep(CONTACT_FADE_FROM, CONTACT_FADE_TO, p.dist)) * smoothstep(CONTACT_FACING_LEAST, CONTACT_FACING_FULL, facing);
    return 1.0 - CONTACT_DARKEST * strength * min(hit, 1.0);
}

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn occlusion(@builtin(global_invocation_id) id: vec3<u32>) {
    let half = id.xy;
    if any(half >= params.half_size) {
        return;
    }
    let texel = min(half * 2u, params.full_size - 1u);
    let z = textureLoad(depth, texel, 0);
    if z <= 0.0 {
        textureStore(occlusion_out, half, vec4(1.0, SKY_DISTANCE, 1.0, 1.0));
        return;
    }
    let centre = vec2<f32>(texel) + 0.5;
    let here = view_position(centre, z);
    let eye = normalize(-here);
    let world = textureLoad(normals, texel, 0).xyz * 2.0 - 1.0;
    let seen = normalize((view.view_from_world * vec4(world, 0.0)).xyz);
    let normal = normalize(seen + eye * max(FACING_LEAST - dot(seen, eye), 0.0));
    let turn = pattern(half);
    let rotation = (f32(turn) + 0.5) / PATTERN_CELLS;
    let offset = (f32((turn * 7u + 5u) & 15u) + 0.5) / PATTERN_CELLS;
    let p = Pixel(centre, here, eye, normal, rotation, offset, -here.z);
    var held = vec3(ambient_and_sky(p), 1.0);
    if params.contact_steps > 0u {
        held.z = light_contact(p);
    }
    let safe = select(vec3(1.0), saturate(held), held >= vec3(0.0));
    textureStore(occlusion_out, half, vec4(safe.x, min(p.dist, SKY_DISTANCE), safe.y, safe.z));
}

fn axis_slope(z: f32, before: f32, after: f32) -> f32 {
    let back = select(NO_STEP, abs(z - before), before > 0.0);
    let ahead = select(NO_STEP, abs(after - z), after > 0.0);
    return select(0.0, select(z - before, after - z, ahead < back), min(back, ahead) <= max(z * STEP_REJECT, 1e-6));
}

var<workgroup> tile: array<vec4<f32>, TILE_TEXELS>;

fn tile_tap(at: vec2<i32>) -> vec4<f32> {
    return tile[u32(at.y) * TILE_WIDE + u32(at.x)];
}

// Depth is affine on screen for a plane under reverse-Z, so the plane's distance at a tap is own * z / expected.
fn denoised(half: vec2<u32>, origin: vec2<i32>) -> vec3<f32> {
    let texel = vec2<i32>(min(half * 2u, params.full_size - 1u));
    let z = textureLoad(depth, texel, 0);
    if z <= 0.0 {
        return vec3(1.0);
    }
    let mid = vec2<i32>(half) - origin;
    let own = tile_tap(mid).y;
    let slope = vec2(
        axis_slope(z, depth_checked(texel - vec2(1, 0)), depth_checked(texel + vec2(1, 0))),
        axis_slope(z, depth_checked(texel - vec2(0, 1)), depth_checked(texel + vec2(0, 1))),
    );
    let last = vec2<i32>(params.half_size) - 1;
    let full_last = vec2<i32>(params.full_size) - 1;
    var sum = vec3(0.0);
    var weight = 0.0;
    let reach = i32(DENOISE_REACH);
    for (var y = -reach; y <= reach; y++) {
        for (var x = -reach; x <= reach; x++) {
            let at = clamp(vec2<i32>(half) + vec2(x, y), vec2(0), last);
            let expected = z + dot(slope, vec2<f32>(min(at * 2, full_last) - texel));
            if expected <= 0.0 {
                continue;
            }
            let plane = own * z / expected;
            let tap = tile_tap(mid + vec2(x, y));
            let spatial = select(1.0, DENOISE_EDGE_TAP, abs(x) == reach) * select(1.0, DENOISE_EDGE_TAP, abs(y) == reach);
            let w = spatial * max(1.0 - abs(tap.y - plane) / (DENOISE_TOLERANCE * plane + 1.0), 0.0);
            sum += tap.xwz * w;
            weight += w;
        }
    }
    return select(vec3(1.0), sum / weight, weight > 0.0);
}

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn pack(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) chunk: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    if all(id.xy == vec2(0u)) {
        textureStore(screen, AO_WRITTEN_TEXEL, vec4(1.0, 0.0, 0.0, 0.0));
    }
    let origin = vec2<i32>(chunk.xy * vec2(GROUP_SIDE, GROUP_SIDE * SCREEN_AO_PIXELS)) - i32(DENOISE_REACH);
    let last = vec2<i32>(params.half_size) - 1;
    for (var sweep = 0u; sweep < TILE_ROUNDS; sweep++) {
        let i = lane + sweep * GROUP_THREADS;
        if i < TILE_TEXELS {
            tile[i] = textureLoad(occluded, clamp(origin + vec2<i32>(vec2(i % TILE_WIDE, i / TILE_WIDE)), vec2(0), last), 0);
        }
    }
    workgroupBarrier();
    let groups = (params.half_size.y + SCREEN_AO_PIXELS - 1u) / SCREEN_AO_PIXELS;
    if id.x >= params.half_size.x || id.y >= groups {
        return;
    }
    var packed = vec4(OPEN_PACKED);
    for (var c = 0u; c < SCREEN_AO_PIXELS; c++) {
        let half = vec2(id.x, id.y * SCREEN_AO_PIXELS + c);
        if half.y < params.half_size.y {
            let bytes = vec3<u32>(round(saturate(denoised(half, origin)) * 255.0));
            // A lane mask, not a vector written at the loop's index, which a driver has been seen to drop.
            packed = select(packed, vec4(f32(bytes.x | (bytes.y << 8u) | (bytes.z << 16u))), vec4(c) == vec4(0u, 1u, 2u, 3u));
        }
    }
    textureStore(screen, vec2(id.x, params.ao_from + id.y), packed);
}
