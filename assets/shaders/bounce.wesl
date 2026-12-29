import package::p2_render::modern_base::LUMINANCE;
import bevy_render::view::View;
import package::p2_render::screen_pass::{pattern, view_at, viewport_uv};

struct FullscreenOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct PrefilterOutput {
    @location(0) light: vec4<f32>,
    @location(1) depth_normal: vec2<u32>,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var light_sampler: sampler;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var normals: texture_2d<f32>;
@group(0) @binding(4) var<uniform> view: View;
@group(0) @binding(5) var frame: texture_2d<f32>;
@group(0) @binding(6) var depth_normal: texture_2d<u32>;

const PI: f32 = 3.14159265;
const HALF_PI: f32 = 1.57079633;
const SLICES: u32 = 2u;
const STEPS: u32 = 6u;
const SECTORS: f32 = 32.0;
const RADIUS: f32 = 192.0;
const THICKNESS: f32 = 32.0;
const MAX_REACH_PIXELS: f32 = 192.0;
const DEPTH_LIKENESS: f32 = 0.05;
const MIP_TEXEL_PIXELS: f32 = 2.0;
const MIP_WIDTH_PER_SPREAD: f32 = 0.7;
const STEP_SPREAD: f32 = 0.55;
const MIN_SPREAD: f32 = 2.0;
const MAX_SPREAD: f32 = 16.0;
const WIDEN_STRIDE: i32 = 3;
const PLANE_LIKENESS: f32 = 0.03;
const PLANE_FLOOR: f32 = 1.0;
const REFLECTANCE: f32 = 0.68;
const REFLECTANCE_KNEE: f32 = 0.006;
const BLACK_LOW: f32 = 0.0008;
const BLACK_HIGH: f32 = 0.006;
const CHROMA_LOW: f32 = 0.45;
const CHROMA_HIGH: f32 = 1.6;
const CHROMA_MIX: f32 = 0.3;
const EMITTER_LOW: f32 = 1.2;
const EMITTER_HIGH: f32 = 3.5;

fn view_position(texel: vec2<i32>, z: f32) -> vec3<f32> {
    return view_at(view.view_from_clip, viewport_uv(vec2<f32>(texel) + 0.5, view.viewport), z);
}

fn corner() -> vec2<i32> {
    return vec2<i32>(view.viewport.xy);
}

fn world_normal(packed: vec3<f32>) -> vec3<f32> {
    return normalize(packed * 2.0 - 1.0);
}

// Octahedral, two snorm16 halves; the input need not be unit length.
fn pack_normal(n: vec3<f32>) -> u32 {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    let folded = (1.0 - abs(p.yx)) * select(vec2(-1.0), vec2(1.0), p >= vec2(0.0));
    return pack2x16snorm(select(p, folded, n.z < 0.0));
}

fn unpack_normal(packed: u32) -> vec3<f32> {
    let e = unpack2x16snorm(packed);
    let z = 1.0 - abs(e.x) - abs(e.y);
    let xy = e - select(vec2(-1.0), vec2(1.0), e >= vec2(0.0)) * max(-z, 0.0);
    return normalize(vec3(xy, z));
}

fn view_normal(world: vec3<f32>) -> vec3<f32> {
    return normalize((view.view_from_world * vec4(world, 0.0)).xyz);
}

// The scene camera's reversed-z infinite perspective stores depth as near / -view z.
fn view_z(z: f32) -> f32 {
    return -view.clip_from_view[3][2] / z;
}

fn facing_likeness(normal: vec3<f32>, other: vec3<f32>) -> f32 {
    let cos1 = max(dot(normal, other), 1e-4);
    let cos2 = cos1 * cos1;
    let cos4 = cos2 * cos2;
    let cos8 = cos4 * cos4;
    return cos8 * cos8;
}

fn sector_bits(lo: f32, hi: f32) -> u32 {
    let start = u32(clamp(lo * SECTORS, 0.0, SECTORS));
    let count = min(u32(clamp(ceil((hi - lo) * SECTORS), 0.0, SECTORS)), 32u - start);
    if count == 0u {
        return 0u;
    }
    return (0xffffffffu >> (32u - count)) << start;
}

fn box_corner(i: i32) -> vec2<i32> {
    return vec2<i32>(i & 1, i >> 1);
}

@fragment
fn prefilter(in: FullscreenOutput) -> PrefilterOutput {
    let size = vec2<i32>(textureDimensions(depth));
    let first = vec2<i32>(in.position.xy) * 2 + corner();
    var sum = vec4(0.0);
    var surface = vec2(0u);
    for (var i = 0; i < 4; i++) {
        let at = min(first + box_corner(i), size - 1);
        let z = textureLoad(depth, at, 0);
        if i == 0 {
            surface = vec2(bitcast<u32>(z), pack_normal(textureLoad(normals, at, 0).xyz * 2.0 - 1.0));
        }
        if z > 0.0 {
            sum += vec4(textureLoad(source, at, 0).rgb, 1.0);
        }
    }
    return PrefilterOutput(sum * 0.25, surface);
}

@fragment
fn downsample(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(source));
    let first = vec2<i32>(in.position.xy) * 2;
    var sum = vec4(0.0);
    for (var i = 0; i < 4; i++) {
        sum += textureLoad(source, min(first + box_corner(i), size - 1), 0);
    }
    return sum * 0.25;
}

// Adapted from NVForever's SSGI (GPL-3.0-or-later): one mip as wide as the step, so small spots do not alias.
fn light_around(at: vec2<i32>, spread: f32) -> vec3<f32> {
    let top = f32(textureNumLevels(source) - 1u);
    let level = clamp(log2(MIP_WIDTH_PER_SPREAD * spread / MIP_TEXEL_PIXELS), 0.0, top);
    let uv = (vec2<f32>(at - corner()) + 0.5) / (MIP_TEXEL_PIXELS * vec2<f32>(textureDimensions(source)));
    let around = textureSampleLevel(source, light_sampler, uv, level);
    return select(vec3(0.0), around.rgb / around.a, around.a > 1e-4);
}

@fragment
fn gather(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let pixel = vec2<u32>(in.position.xy);
    let size = vec2<i32>(textureDimensions(depth));
    let half_size = vec2<i32>(textureDimensions(depth_normal));
    let texel = min(vec2<i32>(pixel * 2u) + corner(), size - 1);
    let surface = textureLoad(depth_normal, pixel, 0).xy;
    let z = bitcast<f32>(surface.x);
    if z <= 0.0 {
        return vec4(0.0);
    }
    let here = view_position(texel, z);
    let normal = view_normal(unpack_normal(surface.y));
    let eye = normalize(-here);
    let reach = min(RADIUS * view.clip_from_view[1][1] * 0.5 * view.viewport.w / -here.z, MAX_REACH_PIXELS);
    if reach < 2.0 {
        return vec4(0.0);
    }
    let turn = pattern(pixel);
    let jitter = f32((turn * 7u + 5u) & 15u) / 16.0 + 1.0 / 32.0;
    var light = vec3(0.0);
    for (var s = 0u; s < SLICES; s++) {
        let angle = (f32(s) + f32(turn) / 16.0) * PI / f32(SLICES);
        let along = vec2(cos(angle), sin(angle));
        let way = vec3(along.x, -along.y, 0.0);
        let axis = normalize(cross(way, eye));
        let projected = normal - axis * dot(normal, axis);
        let ortho = way - eye * dot(way, eye);
        let tilt = sign(dot(ortho, projected)) * acos(saturate(dot(projected, eye) / max(length(projected), 1e-4)));
        var occluded = 0u;
        var previous = vec2<i32>(0);
        for (var k = 0u; k < STEPS; k++) {
            if occluded == 0xffffffffu {
                break;
            }
            let t = (f32(k) + jitter) / f32(STEPS);
            let pixels = max(reach * t * t, 1.5);
            // A repeated offset visits the same texels, whose sector bits are already set.
            let offset = vec2<i32>(round(along * pixels * 0.5));
            if all(offset == previous) {
                continue;
            }
            previous = offset;
            let spread = clamp(2.0 * reach * t / f32(STEPS) * STEP_SPREAD, MIN_SPREAD, MAX_SPREAD);
            for (var j = 0u; j < 2u; j++) {
                let side = select(-1.0, 1.0, j == 1u);
                let half_at = vec2<i32>(pixel) + select(-offset, offset, j == 1u);
                if any(half_at < vec2(0)) || any(half_at >= half_size) {
                    continue;
                }
                let other = textureLoad(depth_normal, half_at, 0).xy;
                let at_z = bitcast<f32>(other.x);
                if at_z <= 0.0 {
                    continue;
                }
                let at = min(half_at * 2 + corner(), size - 1);
                let delta = view_position(at, at_z) - here;
                let gap_squared = dot(delta, delta);
                if gap_squared > RADIUS * RADIUS || gap_squared < 1e-6 {
                    continue;
                }
                let toward = delta / sqrt(gap_squared);
                let front = side * acos(clamp(dot(toward, eye), -1.0, 1.0));
                let back = side * acos(clamp(dot(normalize(delta - eye * THICKNESS), eye), -1.0, 1.0));
                let a = (front - tilt + HALF_PI) / PI;
                let b = (back - tilt + HALF_PI) / PI;
                let bits = sector_bits(saturate(min(a, b)), saturate(max(a, b)));
                let fresh = bits & ~occluded;
                occluded |= bits;
                if fresh == 0u {
                    continue;
                }
                let receiver = saturate(dot(normal, toward));
                if receiver == 0.0 {
                    continue;
                }
                let facing = saturate(dot(view_normal(unpack_normal(other.y)), -toward)) * receiver;
                if facing == 0.0 {
                    continue;
                }
                light += light_around(at, spread) * (f32(countOneBits(fresh)) / SECTORS * facing);
            }
        }
    }
    return vec4(max(light / f32(SLICES), vec3(0.0)), 1.0);
}

// Adapted from NVForever's SSGI wide denoise (GPL-3.0-or-later): off-plane or back-facing taps count little.
@fragment
fn widen(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let centre = vec2<i32>(in.position.xy);
    let full_size = vec2<i32>(textureDimensions(depth));
    let texel = min(centre * 2 + corner(), full_size - 1);
    let surface = textureLoad(depth_normal, centre, 0).xy;
    let z = bitcast<f32>(surface.x);
    if z <= 0.0 {
        return vec4(0.0);
    }
    let here = view_position(texel, z);
    let normal = unpack_normal(surface.y);
    let plane = view_normal(normal);
    let tolerance = PLANE_LIKENESS * abs(here.z) + PLANE_FLOOR;
    let size = vec2<i32>(textureDimensions(source));
    var sum = vec4(0.0);
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let at = clamp(centre + vec2(x, y) * WIDEN_STRIDE, vec2(0), size - 1);
            let full = min(at * 2 + corner(), full_size - 1);
            let other = textureLoad(depth_normal, at, 0).xy;
            let other_z = bitcast<f32>(other.x);
            if other_z <= 0.0 {
                continue;
            }
            let off_plane = abs(dot(plane, view_position(full, other_z) - here));
            let near = f32((3 - abs(x)) * (3 - abs(y)));
            let plane_weight = max(1.0 - off_plane / tolerance, 0.0);
            if plane_weight == 0.0 {
                continue;
            }
            let weight = near * plane_weight * facing_likeness(normal, unpack_normal(other.y));
            sum += vec4(textureLoad(source, at, 0).rgb * weight, weight);
        }
    }
    return vec4(sum.rgb / max(sum.w, 1e-4), 1.0);
}

fn tap_texel(centre: vec2<i32>, offset: vec2<i32>) -> vec2<i32> {
    return clamp(centre + offset, vec2(0), vec2<i32>(textureDimensions(source)) - 1);
}

fn weigh(surface: vec2<u32>, light: vec3<f32>, here_z: f32, normal: vec3<f32>) -> vec4<f32> {
    let like_depth = exp(-abs(view_z(bitcast<f32>(surface.x)) - here_z) / (DEPTH_LIKENESS * abs(here_z)));
    let like_facing = facing_likeness(normal, unpack_normal(surface.y));
    let weight = like_depth * like_facing;
    return vec4(light * weight, weight);
}

fn tap(centre: vec2<i32>, offset: vec2<i32>, here_z: f32, normal: vec3<f32>) -> vec4<f32> {
    let at = tap_texel(centre, offset);
    let surface = textureLoad(depth_normal, at, 0).xy;
    if bitcast<f32>(surface.x) <= 0.0 {
        return vec4(0.0);
    }
    return weigh(surface, textureLoad(source, at, 0).rgb, here_z, normal);
}

fn own_taps(centre: vec2<i32>, here_z: f32, normal: vec3<f32>) -> vec4<f32> {
    var sum = tap(centre, vec2(0), here_z, normal);
    for (var i = 1; i <= 2; i++) {
        sum += tap(centre, vec2(i, 0), here_z, normal) + tap(centre, vec2(-i, 0), here_z, normal);
        sum += tap(centre, vec2(0, i), here_z, normal) + tap(centre, vec2(0, -i), here_z, normal);
    }
    return sum;
}

@if(QUAD_TAPS)
struct Fetched {
    surface: vec2<u32>,
    light: vec3<f32>,
}

@if(QUAD_TAPS)
struct QuadTaps {
    usable: bool,
    right: Fetched,
    left: Fetched,
    below: Fetched,
    above: Fetched,
    far_right: Fetched,
    far_left: Fetched,
    far_below: Fetched,
    far_above: Fetched,
}

@if(QUAD_TAPS)
fn fetch_tap(centre: vec2<i32>, offset: vec2<i32>) -> Fetched {
    let at = tap_texel(centre, offset);
    return Fetched(textureLoad(depth_normal, at, 0).xy, textureLoad(source, at, 0).rgb);
}

// Runs before any lane returns so all four answer the broadcasts; lane = x parity + 2 * y parity.
@if(QUAD_TAPS)
fn quad_taps(pixel: vec2<u32>, centre: vec2<i32>) -> QuadTaps {
    let lane = (pixel.x & 1u) + 2u * (pixel.y & 1u);
    let base = quadBroadcast(centre, 0u);
    let flip = 1 - 2 * i32(lane & 1u);
    let way = select(vec2(flip, 0), vec2(0, flip), lane > 1u);
    let near = fetch_tap(base, way);
    let far = fetch_tap(base, way * 2);
    let size = vec2<u32>(textureDimensions(frame));
    // A quad over an odd target edge holds helper lanes, whose broadcasts are undefined.
    let straddles = any(((size & vec2(1u)) == vec2(1u)) & (pixel == size - 1u));
    return QuadTaps(
        all(centre == base) && !straddles,
        Fetched(quadBroadcast(near.surface, 0u), quadBroadcast(near.light, 0u)),
        Fetched(quadBroadcast(near.surface, 1u), quadBroadcast(near.light, 1u)),
        Fetched(quadBroadcast(near.surface, 2u), quadBroadcast(near.light, 2u)),
        Fetched(quadBroadcast(near.surface, 3u), quadBroadcast(near.light, 3u)),
        Fetched(quadBroadcast(far.surface, 0u), quadBroadcast(far.light, 0u)),
        Fetched(quadBroadcast(far.surface, 1u), quadBroadcast(far.light, 1u)),
        Fetched(quadBroadcast(far.surface, 2u), quadBroadcast(far.light, 2u)),
        Fetched(quadBroadcast(far.surface, 3u), quadBroadcast(far.light, 3u)),
    );
}

@if(QUAD_TAPS)
fn quad_tap(fetched: Fetched, here_z: f32, normal: vec3<f32>) -> vec4<f32> {
    if bitcast<f32>(fetched.surface.x) <= 0.0 {
        return vec4(0.0);
    }
    return weigh(fetched.surface, fetched.light, here_z, normal);
}

@if(QUAD_TAPS)
fn quad_sum(quad: QuadTaps, centre: vec2<i32>, here_z: f32, normal: vec3<f32>) -> vec4<f32> {
    if !quad.usable {
        return own_taps(centre, here_z, normal);
    }
    var sum = tap(centre, vec2(0), here_z, normal);
    sum += quad_tap(quad.right, here_z, normal) + quad_tap(quad.left, here_z, normal);
    sum += quad_tap(quad.below, here_z, normal) + quad_tap(quad.above, here_z, normal);
    sum += quad_tap(quad.far_right, here_z, normal) + quad_tap(quad.far_left, here_z, normal);
    sum += quad_tap(quad.far_below, here_z, normal) + quad_tap(quad.far_above, here_z, normal);
    return sum;
}

// Adapted from NVForever's SSGI composite (GPL-3.0-or-later): saturates fast; emitters take none.
fn reflectance(colour: vec3<f32>) -> vec3<f32> {
    let safe = select(vec3(0.0), max(colour, vec3(0.0)), colour == colour);
    let y = dot(safe, LUMINANCE);
    let magnitude = REFLECTANCE * y / (y + REFLECTANCE_KNEE) * smoothstep(BLACK_LOW, BLACK_HIGH, y);
    let chroma = clamp(safe / max(y, 1e-4), vec3(CHROMA_LOW), vec3(CHROMA_HIGH));
    return magnitude * mix(vec3(1.0), chroma, CHROMA_MIX) * (1.0 - smoothstep(EMITTER_LOW, EMITTER_HIGH, y));
}

@fragment
fn composite(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let texel = min(vec2<i32>(in.position.xy), vec2<i32>(textureDimensions(depth)) - 1);
    let here = textureLoad(frame, texel, 0);
    let inside = texel - corner();
    let centre = inside / 2;
@if(QUAD_TAPS)
    let quad = quad_taps(vec2<u32>(in.position.xy), centre);
    if any(inside < vec2(0)) || any(inside >= vec2<i32>(view.viewport.zw)) {
        return here;
    }
    let z = textureLoad(depth, texel, 0);
    if z <= 0.0 {
        return here;
    }
    let share = reflectance(here.rgb);
    if all(share == vec3(0.0)) {
        return here;
    }
    let here_z = view_z(z);
    let normal = world_normal(textureLoad(normals, texel, 0).xyz);
@if(QUAD_TAPS)
    let sum = quad_sum(quad, centre, here_z, normal);
@else
    let sum = own_taps(centre, here_z, normal);
    if sum.w < 1e-4 {
        return here;
    }
    return vec4(here.rgb + sum.rgb / sum.w * share, here.a);
}
