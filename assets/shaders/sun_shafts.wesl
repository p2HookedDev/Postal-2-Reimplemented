// Adapted from NVForever's two-pass quarter-size sun shafts (GPL-3.0-or-later).

struct Shafts {
    sun: vec4<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@group(0) @binding(2) var<uniform> shafts: Shafts;

const BLOCK: i32 = 4;
const TAPS: i32 = 24;
const LENGTH: f32 = 0.85;
const COARSE_DECAY: f32 = 0.97;
const SOURCE_REACH: f32 = 0.45;
const BRIGHTEST: f32 = 2.0;

struct FullscreenOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

fn across(offset: vec2<f32>) -> f32 {
    return length(offset * vec2(shafts.sun.w, 1.0));
}

// The frame's alpha is 0 on the sky and 1 on the world.
@fragment
fn source(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let near = saturate(1.0 - across(shafts.sun.xy - in.uv) / SOURCE_REACH);
    let weight = near * near / f32(BLOCK * BLOCK);
    if weight == 0.0 {
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    let last = vec2<i32>(textureDimensions(picture)) - 1;
    let corner = vec2<i32>(in.position.xy) * BLOCK;
    var sky = vec3(0.0);
    for (var y = 0; y < BLOCK; y++) {
        for (var x = 0; x < BLOCK; x++) {
            let tap = textureLoad(picture, min(corner + vec2(x, y), last), 0);
            sky += min(tap.rgb, vec3(BRIGHTEST)) * (1.0 - tap.a);
        }
    }
    return vec4(sky * weight, 1.0);
}

fn toward_sun(uv: vec2<f32>, span: f32, decay: f32) -> vec4<f32> {
    let step = (shafts.sun.xy - uv) * (span / f32(TAPS));
    var at = uv;
    var weight = 1.0;
    var sum = vec3(0.0);
    for (var i = 0; i < TAPS; i++) {
        if all(at >= vec2(0.0)) && all(at <= vec2(1.0)) {
            sum += textureSampleLevel(picture, picture_sampler, at, 0.0).rgb * weight;
        } else {
            break;
        }
        weight *= decay;
        at += step;
    }
    return vec4(sum / f32(TAPS), 1.0);
}

@fragment
fn radial_fine(in: FullscreenOutput) -> @location(0) vec4<f32> {
    return toward_sun(in.uv, LENGTH / f32(TAPS), 1.0);
}

@fragment
fn radial_coarse(in: FullscreenOutput) -> @location(0) vec4<f32> {
    return toward_sun(in.uv, LENGTH, COARSE_DECAY);
}
