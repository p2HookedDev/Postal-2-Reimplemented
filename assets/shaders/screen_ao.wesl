// The occlusion, sun contact and sky visibility maths are ported from NVForever (GPL-3.0-or-later).
import bevy_render::view::View;
import package::p2_render::lamp_shadow::SCREEN_AO_PIXELS;
import package::p2_render::screen_pass::{pattern, view_at, viewport_uv};

struct AoParams {
    sun_view: vec4<f32>,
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
@group(0) @binding(2) var pyramid_out: texture_storage_2d<r32float, write>;
@group(0) @binding(3) var pyramid_in: texture_2d<f32>;
@group(0) @binding(4) var pyramid: texture_2d<f32>;
@group(0) @binding(5) var<uniform> view: View;
@group(0) @binding(6) var<uniform> params: AoParams;
@group(0) @binding(7) var occlusion_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var occluded: texture_2d<f32>;
@group(0) @binding(9) var screen: texture_storage_2d<rgba32float, write>;

const GROUP_SIDE: u32 = 8u;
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
const DENOISE_TOLERANCE: f32 = 0.03;
const DENOISE_EDGE_TAP: f32 = 0.5;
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

// Reverse-Z: the second-farthest of the block, so a surface covering at most half of it does not grow.
fn second_smallest(block: vec4<f32>) -> f32 {
    return min(max(min(block.x, block.y), min(block.z, block.w)), min(max(block.x, block.y), max(block.z, block.w)));
}

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn pyramid_first(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(pyramid_out)) {
        return;
    }
    let last = textureDimensions(depth) - 1u;
    let at = id.xy * 2u;
    let block = vec4(
        textureLoad(depth, min(at, last), 0),
        textureLoad(depth, min(at + vec2(1u, 0u), last), 0),
        textureLoad(depth, min(at + vec2(0u, 1u), last), 0),
        textureLoad(depth, min(at + vec2(1u, 1u), last), 0),
    );
    textureStore(pyramid_out, id.xy, vec4(second_smallest(block), 0.0, 0.0, 0.0));
}

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn pyramid_down(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(pyramid_out)) {
        return;
    }
    let last = textureDimensions(pyramid_in) - 1u;
    let at = id.xy * 2u;
    let block = vec4(
        textureLoad(pyramid_in, min(at, last), 0).r,
        textureLoad(pyramid_in, min(at + vec2(1u, 0u), last), 0).r,
        textureLoad(pyramid_in, min(at + vec2(0u, 1u), last), 0).r,
        textureLoad(pyramid_in, min(at + vec2(1u, 1u), last), 0).r,
    );
    textureStore(pyramid_out, id.xy, vec4(second_smallest(block), 0.0, 0.0, 0.0));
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
    let cell = min(vec2<u32>(q / scale), textureDimensions(pyramid, level) - 1u);
    return vec3((vec2<f32>(cell) + 0.5) * scale, textureLoad(pyramid, cell, level).r);
}

fn horizon_sample(m: March, q: vec2<f32>, lowest: f32, mip: u32) -> vec2<f32> {
    if any(q < vec2(0.0)) || any(q >= vec2<f32>(params.full_size)) {
        return vec2(lowest, 0.0);
    }
    let found = depth_near(q, mip);
    if found.z <= 0.0 {
        return vec2(lowest, 0.0);
    }
    let raw = view_position(found.xy, found.z) - m.at.here;
    let raw_dd = dot(raw, raw);
    if raw_dd < 1e-8 {
        return vec2(lowest, 0.0);
    }
    let delta = raw - m.at.eye * m.bias;
    let cosine = dot(delta, m.at.eye) * inverseSqrt(max(dot(delta, delta), 1e-4));
    let weight = 1.0 - smoothstep(m.falloff_from, 1.0, raw_dd / (m.radius * m.radius));
    let decay = select(m.decay * weight, m.decay, dot(raw, m.at.eye) < 0.0);
    return vec2(mix(lowest, cosine, weight), decay);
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

fn horizon_angles(m: March, dir: vec2<f32>, s: Slice) -> vec2<f32> {
    var ahead = -s.sin_g;
    var behind = s.sin_g;
    let levels = textureNumLevels(pyramid);
    for (var j = 0u; j < m.steps; j++) {
        let f = (f32(j) + m.at.offset) / f32(m.steps);
        let reach = m.first + f * f * (m.on_screen - m.first);
        let mip = min(u32(max(floor(log2(reach / MIP_PIXELS)), 0.0)), levels);
        ahead = raised(ahead, horizon_sample(m, m.at.centre + dir * reach, -s.sin_g, mip), -s.sin_g, m.rise);
        behind = raised(behind, horizon_sample(m, m.at.centre - dir * reach, s.sin_g, mip), s.sin_g, m.rise);
    }
    return vec2(max(-acos(clamp(behind, -1.0, 1.0)), s.gamma - HALF_PI), min(acos(clamp(ahead, -1.0, 1.0)), s.gamma + HALF_PI));
}

fn visible_arc(h: f32, s: Slice) -> f32 {
    return 0.25 * (s.cos_g - cos(2.0 * h - s.gamma) + 2.0 * h * s.sin_g);
}

// Divided by the same slices with nothing in the way, so open ground is exactly 1 at any slice count.
fn visibility(m: March, slices: u32, up: vec3<f32>) -> f32 {
    var visible = 0.0;
    var open = 0.0;
    for (var k = 0u; k < slices; k++) {
        let phi = (f32(k) + m.at.rotation) * PI / f32(slices);
        let dir = vec2(cos(phi), sin(phi));
        let s = slice_of(dir, m.at.normal, m.at.eye);
        let h = horizon_angles(m, dir, s);
        let lean = dot(s.tangent, up);
        let weights = SIDE_BASE + SIDE_UP * max(vec2(-lean, lean), vec2(0.0));
        visible += s.share * (weights.x * visible_arc(h.x, s) + weights.y * visible_arc(h.y, s));
        open += s.share * (weights.x * visible_arc(s.gamma - HALF_PI, s) + weights.y * visible_arc(s.gamma + HALF_PI, s));
    }
    if open <= 1e-5 {
        return 1.0;
    }
    return clamp(visible / open, 0.0, 1.0);
}

fn ambient(p: Pixel) -> f32 {
    let fade = 1.0 - smoothstep(AO_FADE_FROM, AO_FADE_TO, p.dist);
    let on_screen = screen_reach(params.radius, p.dist, AO_SCREEN_SHARE);
    if fade <= 0.0 || on_screen < AO_FIRST_REACH {
        return 1.0;
    }
    let bias = min(length(p.here) * DEPTH_BIAS, params.radius * DEPTH_BIAS_MOST);
    let march = March(p, bias, params.radius, AO_FALLOFF_FROM, AO_THIN_DECAY, AO_RISE, params.steps, AO_FIRST_REACH, on_screen);
    // No up: both sides of a slice weigh the same.
    let open = visibility(march, params.slices, vec3(0.0));
    return mix(1.0, 1.0 - AO_STRENGTH * (1.0 - open), fade);
}

fn sky_visibility(p: Pixel) -> f32 {
    let fade = 1.0 - smoothstep(SKY_FADE_FROM, SKY_FADE_TO, p.dist);
    let on_screen = screen_reach(params.sky_radius, p.dist, SKY_SCREEN_SHARE);
    if fade <= 0.0 || on_screen < SKY_LEAST_REACH {
        return 1.0;
    }
    let bias = min(length(p.here) * DEPTH_BIAS, params.sky_radius * DEPTH_BIAS_MOST);
    let march = March(p, bias, params.sky_radius, SKY_FALLOFF_FROM, SKY_DECAY, SKY_RISE, SKY_STEPS, SKY_FIRST_REACH, on_screen);
    let up = normalize((view.view_from_world * vec4(WORLD_UP, 0.0)).xyz);
    return mix(1.0, visibility(march, SKY_SLICES, up), fade);
}

fn sun_contact(p: Pixel) -> f32 {
    let sun = normalize(params.sun_view.xyz);
    let facing = dot(p.normal, sun);
    if facing <= CONTACT_FACING_LEAST || p.dist >= CONTACT_FADE_TO {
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
    for (var i = 0u; i < params.contact_steps; i++) {
        let t = (f32(i) + p.rotation) / f32(params.contact_steps) * reach;
        let probe = start + sun * (ray * t);
        let at = screen_position(probe);
        if any(at < vec2(0.0)) || any(at >= size) {
            break;
        }
        let z = textureLoad(depth, vec2<u32>(at), 0);
        if z <= 0.0 {
            continue;
        }
        let gap = -probe.z - near / z;
        if gap <= least || gap >= thickness {
            continue;
        }
        let left = depth_checked(vec2<i32>(floor(at + side)));
        let right = depth_checked(vec2<i32>(floor(at - side)));
        if left <= 0.0 || right <= 0.0 {
            continue;
        }
        let wide = -probe.z - near / min(z, min(left, right));
        if wide > least && wide < thickness {
            let uv = at / size;
            let edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
            let confidence = (1.0 - smoothstep(CONTACT_TAIL_FROM, 1.0, t)) * (1.0 - smoothstep(thickness * CONTACT_THICK_FADE, thickness, wide)) * smoothstep(0.0, CONTACT_EDGE_FADE, edge);
            hit += confidence * CONTACT_HIT;
        }
    }
    let strength = params.sun_view.w * (1.0 - smoothstep(CONTACT_FADE_FROM, CONTACT_FADE_TO, p.dist)) * smoothstep(CONTACT_FACING_LEAST, CONTACT_FACING_FULL, facing);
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
    var held = vec3(ambient(p), 1.0, 1.0);
    if params.sky_on == 1u {
        held.y = sky_visibility(p);
    }
    if params.contact_steps > 0u && params.sun_view.w > 0.0 {
        held.z = sun_contact(p);
    }
    let safe = select(vec3(1.0), saturate(held), held >= vec3(0.0));
    textureStore(occlusion_out, half, vec4(safe.x, min(p.dist, SKY_DISTANCE), safe.y, safe.z));
}

fn axis_slope(z: f32, before: f32, after: f32) -> f32 {
    let back = select(NO_STEP, abs(z - before), before > 0.0);
    let ahead = select(NO_STEP, abs(after - z), after > 0.0);
    return select(0.0, select(z - before, after - z, ahead < back), min(back, ahead) <= max(z * STEP_REJECT, 1e-6));
}

// Depth is affine on screen for a plane under reverse-Z, so the plane's distance at a tap is own * z / expected.
fn denoised(half: vec2<u32>) -> vec3<f32> {
    let texel = vec2<i32>(min(half * 2u, params.full_size - 1u));
    let z = textureLoad(depth, texel, 0);
    if z <= 0.0 {
        return vec3(1.0);
    }
    let own = textureLoad(occluded, half, 0).y;
    let slope = vec2(
        axis_slope(z, depth_checked(texel - vec2(1, 0)), depth_checked(texel + vec2(1, 0))),
        axis_slope(z, depth_checked(texel - vec2(0, 1)), depth_checked(texel + vec2(0, 1))),
    );
    let last = vec2<i32>(params.half_size) - 1;
    let full_last = vec2<i32>(params.full_size) - 1;
    var sum = vec3(0.0);
    var weight = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let at = clamp(vec2<i32>(half) + vec2(x, y), vec2(0), last);
            let expected = z + dot(slope, vec2<f32>(min(at * 2, full_last) - texel));
            if expected <= 0.0 {
                continue;
            }
            let plane = own * z / expected;
            let tap = textureLoad(occluded, at, 0);
            let spatial = select(1.0, DENOISE_EDGE_TAP, abs(x) == 2) * select(1.0, DENOISE_EDGE_TAP, abs(y) == 2);
            let w = spatial * max(1.0 - abs(tap.y - plane) / (DENOISE_TOLERANCE * plane + 1.0), 0.0);
            sum += tap.xwz * w;
            weight += w;
        }
    }
    return select(vec3(1.0), sum / weight, weight > 0.0);
}

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn pack(@builtin(global_invocation_id) id: vec3<u32>) {
    if all(id.xy == vec2(0u)) {
        textureStore(screen, AO_WRITTEN_TEXEL, vec4(1.0, 0.0, 0.0, 0.0));
    }
    let groups = (params.half_size.y + SCREEN_AO_PIXELS - 1u) / SCREEN_AO_PIXELS;
    if id.x >= params.half_size.x || id.y >= groups {
        return;
    }
    var packed = vec4(OPEN_PACKED);
    for (var c = 0u; c < SCREEN_AO_PIXELS; c++) {
        let half = vec2(id.x, id.y * SCREEN_AO_PIXELS + c);
        if half.y < params.half_size.y {
            let bytes = vec3<u32>(round(saturate(denoised(half)) * 255.0));
            packed[c] = f32(bytes.x | (bytes.y << 8u) | (bytes.z << 16u));
        }
    }
    textureStore(screen, vec2(id.x, params.ao_from + id.y), packed);
}
