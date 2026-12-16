@if(BINDLESS)
import bevy_render::bindless::bindless_textures_2d;
@if(DEPTH_PREPASS)
import bevy_pbr::render::mesh_view_bindings::depth_prepass_texture;
@if(BINDLESS && DEPTH_PREPASS)
import bevy_pbr::render::view_transformations::depth_ndc_to_view_z;

const SCREEN_SUN_FROM: u32 = 1u;
const SCREEN_SUN_PIXELS: u32 = 4u;
const SCREEN_AO_PIXELS: u32 = 4u;
const SCREEN_AO_WRITTEN: u32 = 3u;
const SCREEN_AO_DEPTH_SHARE: f32 = 0.08;
const SCREEN_AO_DEPTH_UNITS: f32 = 10.0;
const SCREEN_AO_LEAST_WEIGHT: f32 = 1e-3;
const SCREEN_DEPTH_LEAST: f32 = 1e-6;
const SCREEN_DEPTH_UNREAD: f32 = -1.0;

const SCREEN_WRITTEN: u32 = 1u;
const SCREEN_AO_ROWS: u32 = 2u;
const SCREEN_SKY_PUBLISHED: u32 = 4u;
const SCREEN_HEADER: u32 = 5u;
const SCREEN_HEADER_MARK: f32 = -1.0;

// The marker tells a written header from a material's fallback image while the screen texture is missing.
fn screen_header(screen: u32) -> u32 {
@if(BINDLESS && DEPTH_PREPASS) {
    let held = textureLoad(bindless_textures_2d[screen], vec2(SCREEN_HEADER, 0u), 0);
    return select(0u, u32(held.x), held.y == SCREEN_HEADER_MARK);
}
    return 0u;
}

// How far a blended draw's fragment may lie from the prepass surface at its pixel and still read the screen passes there:
// a decal or a painted sheet a few units off its wall.
const SCREEN_PROBE_UNITS: f32 = 2.0;
const SCREEN_PROBE_SHARE: f32 = 0.005;

// A blended draw reads the screen passes only where it lies on the prepass surface.
@if(SCREEN_SUN || SCREEN_LAMPS)
fn on_screen_surface(frag: vec4<f32>) -> bool {
@if(SCREEN_PROBED && BINDLESS && DEPTH_PREPASS) {
    let own = screen_distance(frag.z);
    let held = screen_distance(textureLoad(depth_prepass_texture, vec2<u32>(frag.xy), 0));
    return abs(held - own) <= SCREEN_PROBE_UNITS + SCREEN_PROBE_SHARE * own;
}
@else {
    return true;
}
}

@if(SCREEN_SUN)
fn screen_sun(screen: u32, frag: vec2<f32>, header: u32) -> vec3<f32> {
    let pixel = vec2<u32>(frag);
    if (header & SCREEN_WRITTEN) == 0u {
        return vec3(1.0);
    }
    let row = SCREEN_SUN_FROM + pixel.y / SCREEN_SUN_PIXELS;
    let held = u32(textureLoad(bindless_textures_2d[screen], vec2(pixel.x, row), 0)[pixel.y % SCREEN_SUN_PIXELS]);
    return vec3<f32>(vec3(held, held >> 8u, held >> 16u) & vec3(255u)) / 255.0;
}

fn screen_sun_word(held: vec3<f32>) -> u32 {
    let bytes = vec3<u32>(round(saturate(held) * 255.0));
    return bytes.x | (bytes.y << 8u) | (bytes.z << 16u);
}

@if(BINDLESS && DEPTH_PREPASS)
fn screen_distance(depth: f32) -> f32 {
    return -depth_ndc_to_view_z(max(depth, SCREEN_DEPTH_LEAST));
}

@if(BINDLESS && DEPTH_PREPASS)
fn screen_ao_texel(screen: u32, at: vec2<u32>, ao_from: u32) -> vec3<f32> {
    let held = u32(textureLoad(bindless_textures_2d[screen], vec2(at.x, ao_from + at.y / SCREEN_AO_PIXELS), 0)[at.y % SCREEN_AO_PIXELS]);
    return vec3<f32>(vec3(held, held >> 8u, held >> 16u) & vec3(255u)) / 255.0;
}

fn screen_ao(screen: u32, frag: vec2<f32>, header: u32, depth: f32) -> vec3<f32> {
@if(BINDLESS && DEPTH_PREPASS) {
    if (header & SCREEN_AO_ROWS) == 0u {
        return vec3(1.0);
    }
    let pixel = vec2<u32>(frag);
    let full = textureDimensions(depth_prepass_texture);
    let last = (full + 1u) / 2u - 1u;
    let ao_from = SCREEN_SUN_FROM + (full.y + SCREEN_SUN_PIXELS - 1u) / SCREEN_SUN_PIXELS;
    var own_depth = depth;
    if own_depth == SCREEN_DEPTH_UNREAD {
        own_depth = textureLoad(depth_prepass_texture, pixel, 0);
    }
    let own = screen_distance(own_depth);
    let tolerance = SCREEN_AO_DEPTH_SHARE * own + SCREEN_AO_DEPTH_UNITS;
    let low = pixel / 2u;
    let between = vec2<f32>(pixel % 2u) * 0.5;
    var sum = vec3(0.0);
    var weight = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let corner = vec2(i & 1u, i >> 1u);
        let share = mix(1.0 - between, between, vec2<f32>(corner));
        if share.x * share.y <= 0.0 {
            continue;
        }
        let texel = min(low + corner, last);
        let at = min(texel * 2u, full - 1u);
        let ao = screen_ao_texel(screen, texel, ao_from);
        var there = own;
        if any(at != pixel) {
            there = screen_distance(textureLoad(depth_prepass_texture, at, 0));
        }
        let w = share.x * share.y * saturate(1.0 - abs(there - own) / tolerance);
        if w > 0.0 {
            sum += ao * w;
            weight += w;
        }
    }
    if weight < SCREEN_AO_LEAST_WEIGHT {
        return screen_ao_texel(screen, min(low, last), ao_from);
    }
    return sum / weight;
}
    return vec3(1.0);
}

const SCREEN_SKY_WRITTEN: u32 = 4u;
const SCREEN_SKY_SH: u32 = 8u;
const SCREEN_SKY_MIPS: u32 = 12u;
const SCREEN_SKY_SIZE: u32 = 16u;
const SCREEN_SKY_SHARE: f32 = 0.5;

fn sky_octahedral(d: vec3<f32>) -> vec2<f32> {
    let n = d / (abs(d.x) + abs(d.y) + abs(d.z));
    let side = select(vec2(-1.0), vec2(1.0), n.xz >= vec2(0.0));
    return select(n.xz, (1.0 - abs(n.zx)) * side, n.y < 0.0) * 0.5 + 0.5;
}

fn screen_sky_mean(screen: u32, header: u32) -> vec4<f32> {
@if(BINDLESS && DEPTH_PREPASS) {
    if (header & SCREEN_SKY_PUBLISHED) != 0u {
        return textureLoad(bindless_textures_2d[screen], vec2(SCREEN_SKY_SH, 0u), 0);
    }
}
    return vec4(0.0);
}

fn screen_sky_fill(screen: u32, normal: vec3<f32>, header: u32, l0: vec4<f32>) -> vec4<f32> {
@if(BINDLESS && DEPTH_PREPASS) {
    if (header & SCREEN_SKY_PUBLISHED) != 0u {
        let y = textureLoad(bindless_textures_2d[screen], vec2(SCREEN_SKY_SH + 1u, 0u), 0).rgb;
        let z = textureLoad(bindless_textures_2d[screen], vec2(SCREEN_SKY_SH + 2u, 0u), 0).rgb;
        let x = textureLoad(bindless_textures_2d[screen], vec2(SCREEN_SKY_SH + 3u, 0u), 0).rgb;
        let fill = l0.rgb + (y * normal.y + z * normal.z + x * normal.x) * (2.0 / 3.0);
        return vec4(max(fill, vec3(0.0)), saturate(l0.a / SCREEN_SKY_SHARE));
    }
}
    return vec4(0.0);
}

fn screen_sky_reflect(screen: u32, dir: vec3<f32>, mip: u32, header: u32) -> vec4<f32> {
@if(BINDLESS && DEPTH_PREPASS) {
    if (header & SCREEN_SKY_PUBLISHED) != 0u {
        let size = SCREEN_SKY_SIZE >> mip;
        var start = SCREEN_SKY_MIPS;
        for (var m = 0u; m < mip; m++) {
            start += (SCREEN_SKY_SIZE >> m) * (SCREEN_SKY_SIZE >> m);
        }
        let at = sky_octahedral(dir) * f32(size) - 0.5;
        let low = floor(at);
        let f = at - low;
        let last = vec2(i32(size) - 1);
        var sum = vec4(0.0);
        for (var i = 0u; i < 4u; i++) {
            let corner = vec2(i & 1u, i >> 1u);
            let texel = vec2<u32>(clamp(vec2<i32>(low) + vec2<i32>(corner), vec2(0), last));
            let w = mix(1.0 - f, f, vec2<f32>(corner));
            let held = textureLoad(bindless_textures_2d[screen], vec2(start + texel.y * size + texel.x, 0u), 0);
            let weight = w.x * w.y * held.a;
            sum += vec4(held.rgb * weight, weight);
        }
        return vec4(sum.rgb / max(sum.a, 1e-4), sum.a);
    }
}
    return vec4(0.0);
}
