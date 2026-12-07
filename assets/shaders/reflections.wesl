// The normal prepass's alpha holds the reflecting class in two bits: 0 tile or glass, 1 metal, 2 wood, 3 none.

import package::p2_render::screen_pass::{gradient_noise, texel_at, view_at, viewport_uv};

struct Reflections {
    clip_from_view: mat4x4<f32>,
    view_from_clip: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    look: vec4<f32>,
    puddles: array<vec4<f32>, 16>,
    puddle_count: vec4<f32>,
    in_frame: vec4<f32>,
    from_frame: vec4<f32>,
}

@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var normals: texture_2d<f32>;
@group(0) @binding(4) var<uniform> reflections: Reflections;
@group(0) @binding(5) var traced: texture_2d<f32>;

const PIXELS_PER_STEP: f32 = 6.0;
const REFINE_STEPS: i32 = 5;
const EDGE_FADE: f32 = 0.08;
const THICKNESS: f32 = 1.5;
const ROUGH_FROM: f32 = 0.2;
const ROUGH_TO: f32 = 0.5;
const BLUR_PIXELS: f32 = 12.0;
const SPREAD_PIXELS: f32 = 3.0;
const PLANE_TOLERANCE: f32 = 0.01;
const UNTRACED: vec4<f32> = vec4(0.0, 0.0, 0.0, -1.0);

struct FullscreenOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// The default class's roughness and reflectance, and the materials level that reaches a class. Match
// `modern.wesl` and `modern_base.wesl`.
const DEFAULT_ROUGHNESS: f32 = 0.7;
const DEFAULT_REFLECTANCE: f32 = 0.04;
const MATERIALS_TOP: f32 = 10.0;

fn surface_of_code(code: u32) -> vec3<f32> {
    let scale = min(reflections.look.w / MATERIALS_TOP, 1.0);
    let picked = class_surface(code);
    return vec3(mix(DEFAULT_ROUGHNESS, picked.x, scale), mix(DEFAULT_REFLECTANCE, picked.y, scale), picked.z * scale);
}

fn class_surface(code: u32) -> vec3<f32> {
    switch code {
        case 0u: {
            return vec3(0.15, 0.05, 0.0);
        }
        case 1u: {
            return vec3(0.35, 1.0, 1.0);
        }
        case 2u: {
            return vec3(0.6, 0.04, 0.0);
        }
        default: {
            return vec3(1.0, 0.0, 0.0);
        }
    }
}

const PUDDLE_SURFACE: vec3<f32> = vec3(0.1, 0.04, 0.0);
const PUDDLE_DEPTH: f32 = 4.0;
const POOL_SURFACE: vec3<f32> = vec3(0.1, 0.02, 0.0);
const BLOOD_SHEEN: vec3<f32> = vec3(1.0, 0.6, 0.55);
const LEAST_RECORD: f32 = 1.0 / 256.0;
const BLOOD_RECORD: f32 = 2.0;

fn wetness(at: vec3<f32>, normal: vec3<f32>) -> f32 {
    let ground = smoothstep(0.7, 0.9, dot(normal, normalize(reflections.view_from_world[1].xyz)));
    if ground <= 0.0 {
        return 0.0;
    }
    var wet = 0.0;
    let count = u32(reflections.puddle_count.x);
    for (var i = 0u; i < count; i++) {
        let puddle = reflections.puddles[i];
        let off = at - puddle.xyz;
        let height = dot(off, normal);
        if abs(height) < PUDDLE_DEPTH {
            wet = max(wet, 1.0 - smoothstep(0.55 * puddle.w, 0.8 * puddle.w, length(off - normal * height)));
        }
    }
    return wet * ground;
}

fn uv_of(p: vec3<f32>) -> vec2<f32> {
    let c = reflections.clip_from_view * vec4(p, 1.0);
    let ndc = c.xy / c.w;
    return vec2(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

fn depth_at(uv: vec2<f32>, viewport: vec4<f32>, size: vec2<f32>) -> f32 {
    let texel = clamp(texel_at(uv, viewport), vec2(0), vec2<i32>(size) - 1);
    return textureLoad(depth, texel, 0);
}

fn surface_z(uv: vec2<f32>, z: f32) -> f32 {
    if z <= 0.0 {
        return -1e9;
    }
    return view_at(reflections.view_from_clip, uv, z).z;
}

fn march(origin: vec3<f32>, way: vec3<f32>, viewport: vec4<f32>, size: vec2<f32>, pixel: vec2<f32>) -> vec3<f32> {
    let start = uv_of(origin);
    let pixels_per_unit = max(length((uv_of(origin + way) - start) * viewport.zw), 1e-3);
    let stride = PIXELS_PER_STEP * reflections.look.y / pixels_per_unit;
    let steps = i32(reflections.look.z);
    var reach = 1e9;
    if way.z > 0.0 {
        reach = max(-origin.z - 1.0, 0.0) / way.z;
    }
    var last = 0.0;
    var t = stride * (0.5 + gradient_noise(pixel));
    var at = origin + way * t;
    var uv = uv_of(at);
    var z = depth_at(uv, viewport, size);
    for (var i = 0; i < steps; i++) {
        if t > reach {
            break;
        }
        if any(uv < vec2(0.0)) || any(uv > vec2(1.0)) {
            break;
        }
        let next_t = t + stride;
        let next_at = origin + way * next_t;
        let next_uv = uv_of(next_at);
        let next_z = depth_at(next_uv, viewport, size);
        let behind = surface_z(uv, z) - at.z;
        if behind > 0.0 && behind < stride * THICKNESS {
            var near = last;
            var far = t;
            for (var j = 0; j < REFINE_STEPS; j++) {
                let mid = 0.5 * (near + far);
                let m = origin + way * mid;
                let m_uv = uv_of(m);
                if surface_z(m_uv, depth_at(m_uv, viewport, size)) > m.z {
                    far = mid;
                } else {
                    near = mid;
                }
            }
            let found = uv_of(origin + way * far);
            let edge = min(min(found.x, 1.0 - found.x), min(found.y, 1.0 - found.y));
            return vec3(found, smoothstep(0.0, EDGE_FADE, edge) * (1.0 - f32(i) / f32(steps)));
        }
        last = t;
        t = next_t;
        at = next_at;
        uv = next_uv;
        z = next_z;
    }
    return vec3(0.0);
}

fn blurred(uv: vec2<f32>, rough: f32, size: vec2<f32>) -> vec3<f32> {
    let spread = rough * BLUR_PIXELS / size;
    var sum = textureSampleLevel(scene, scene_sampler, uv, 0.0).rgb;
    sum += textureSampleLevel(scene, scene_sampler, uv + vec2(spread.x, 0.0), 0.0).rgb;
    sum += textureSampleLevel(scene, scene_sampler, uv - vec2(spread.x, 0.0), 0.0).rgb;
    sum += textureSampleLevel(scene, scene_sampler, uv + vec2(0.0, spread.y), 0.0).rgb;
    sum += textureSampleLevel(scene, scene_sampler, uv - vec2(0.0, spread.y), 0.0).rgb;
    return sum / 5.0;
}

struct Spot {
    here: vec4<f32>,
    unmarked: vec4<f32>,
    origin: vec3<f32>,
    normal: vec3<f32>,
    surface: vec3<f32>,
    glossy: f32,
    mirror: f32,
    tint: vec3<f32>,
}

fn unmarked_spot(here: vec4<f32>, shown: vec4<f32>) -> Spot {
    return Spot(here, shown, vec3(0.0), vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 0.0), 0.0, 0.0, vec3(1.0));
}

fn viewport_of(size: vec2<f32>) -> vec4<f32> {
    return reflections.in_frame * vec4(size, size);
}

fn represented(at: vec2<i32>, viewport: vec4<f32>) -> vec2<i32> {
    return vec2<i32>(round(viewport.xy)) + min(at * 2, vec2<i32>(round(viewport.zw)) - 1);
}

fn spot_at(texel: vec2<i32>, viewport: vec4<f32>) -> Spot {
    let here = textureLoad(scene, texel, 0);
    let z = textureLoad(depth, texel, 0);
    let packed = textureLoad(normals, texel, 0);
    if here.a < 0.0 {
        return unmarked_spot(here, vec4(here.rgb, 1.0));
    }
    if z <= 0.0 {
        return unmarked_spot(here, here);
    }
    let shown = vec4(here.rgb, 1.0);
    if here.a < 1.0 - LEAST_RECORD {
        return unmarked_spot(here, shown);
    }
    var surface = surface_of_code(u32(round(packed.a * 3.0)));
    let record = here.a - 1.0;
    let blood = record > BLOOD_RECORD - 0.5;
    let gloss = select(record, record - BLOOD_RECORD, blood);
    let mirror = select(0.0, min(gloss, 1.0), gloss >= LEAST_RECORD);
    if surface.x >= ROUGH_TO && reflections.puddle_count.x == 0.0 && mirror == 0.0 {
        return unmarked_spot(here, shown);
    }
    let origin = view_at(reflections.view_from_clip, viewport_uv(vec2<f32>(texel) + 0.5, viewport), z);
    let ground = packed.xyz * 2.0 - 1.0;
    let level = select(ground, vec3(0.0, 1.0, 0.0), mirror > 0.0 && ground.y > 0.98);
    let normal = normalize((reflections.view_from_world * vec4(level, 0.0)).xyz);
    surface = mix(surface, PUDDLE_SURFACE, wetness(origin, normal));
    var glossy = 1.0 - smoothstep(ROUGH_FROM, ROUGH_TO, surface.x);
    var tint = vec3(1.0);
    if mirror > 0.0 {
        let wet = mix(surface, POOL_SURFACE, mirror);
        surface = vec3(wet.x, max(surface.y, wet.y), wet.z);
        glossy = max(glossy, mirror);
        tint = mix(vec3(1.0), select(vec3(1.0), BLOOD_SHEEN, blood), mirror);
    }
    return Spot(here, shown, origin, normal, surface, glossy, mirror, tint);
}

@fragment
fn trace(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(depth));
    let viewport = viewport_of(size);
    let spot = spot_at(represented(vec2<i32>(in.position.xy), viewport), viewport);
    if spot.glossy <= 0.0 {
        return UNTRACED;
    }
    let eye = normalize(-spot.origin);
    let hit = march(spot.origin, reflect(-eye, spot.normal), viewport, size, in.position.xy);
    if hit.z <= 0.0 {
        return vec4(0.0);
    }
    return vec4(blurred(hit.xy * reflections.in_frame.zw + reflections.in_frame.xy, spot.surface.x, size) * hit.z, hit.z);
}

// Adapted from NVForever's ssao.wesl `openness_at` (GPL-3.0-or-later): texels weighed by nearness to this plane.
fn upsampled(texel: vec2<i32>, spot: Spot, viewport: vec4<f32>) -> vec4<f32> {
    let base = (texel - vec2<i32>(round(viewport.xy))) / 2;
    let last = vec2<i32>(textureDimensions(traced)) - 1;
    let tolerance = PLANE_TOLERANCE * -spot.origin.z + 1.0;
    var sum = vec4(0.0);
    var weight = 0.0;
    var nearest = vec4(0.0);
    var nearest_gap = 3.4e38;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let at = clamp(base + vec2(dx, dy), vec2(0), last);
            let source = represented(at, viewport);
            let reach = abs(vec2<f32>(source - texel));
            let spatial = max(1.0 - reach.x / SPREAD_PIXELS, 0.0) * max(1.0 - reach.y / SPREAD_PIXELS, 0.0);
            if spatial <= 0.0 {
                continue;
            }
            let t = textureLoad(traced, at, 0);
            let z = textureLoad(depth, source, 0);
            if t.a < 0.0 {
                continue;
            }
            let p = view_at(reflections.view_from_clip, viewport_uv(vec2<f32>(source) + 0.5, viewport), z);
            let gap = abs(dot(p - spot.origin, spot.normal));
            let w = spatial * max(1.0 - gap / tolerance, 0.0);
            sum += t * w;
            weight += w;
            if gap < nearest_gap {
                nearest_gap = gap;
                nearest = t;
            }
        }
    }
    return select(nearest, sum / max(weight, 1e-6), weight > 0.0);
}

@fragment
fn composite(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(depth));
    let viewport = viewport_of(size);
    let texel = vec2<i32>(in.position.xy);
    let spot = spot_at(texel, viewport);
    if spot.glossy <= 0.0 {
        return spot.unmarked;
    }
    let found = upsampled(texel, spot, viewport);
    if found.a <= 0.0 {
        return spot.unmarked;
    }
    let here = spot.here;
    let eye = normalize(-spot.origin);
    let fresnel = spot.surface.y + (1.0 - spot.surface.y) * pow(1.0 - saturate(dot(spot.normal, eye)), 5.0);
    let tint = mix(vec3(1.0), here.rgb / max(max(here.r, max(here.g, here.b)), 1e-3), spot.surface.z) * spot.tint;
    if spot.mirror > 0.0 {
        return vec4(mix(here.rgb, found.rgb / found.a * tint, saturate(fresnel * spot.mirror * found.a * reflections.look.x)), 1.0);
    }
    return vec4(max(here.rgb, found.rgb * tint * (fresnel * spot.glossy * reflections.look.x)), 1.0);
}
