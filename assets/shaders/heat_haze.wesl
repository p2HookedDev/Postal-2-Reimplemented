struct Heat {
    look: vec4<f32>,
    places: array<vec4<f32>, 16>,
    kinds: array<vec4<f32>, 16>,
}

@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var frame_sampler: sampler;
@group(0) @binding(2) var<uniform> heat: Heat;
@group(0) @binding(3) var depth: texture_depth_2d;

struct FullscreenOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

const WAVE: f32 = 1.0;
const FIRE_BEND: f32 = 0.008;
const WAVE_BEND: f32 = 0.06;
const MOST_BEND: f32 = 0.02;
const FIRE_GRAIN: f32 = 3.0;
const FIRE_RISE: f32 = 4.0;
const WAVE_FIRST: f32 = 0.15;
const WAVE_WIDTH: f32 = 0.25;

fn hash(cell: vec2<f32>) -> f32 {
    return fract(sin(dot(cell, vec2(127.1, 311.7))) * 43758.5453);
}

fn smooth_noise(at: vec2<f32>) -> f32 {
    let cell = floor(at);
    let f = fract(at);
    let u = f * f * (3.0 - 2.0 * f);
    let low = mix(hash(cell), hash(cell + vec2(1.0, 0.0)), u.x);
    let high = mix(hash(cell + vec2(0.0, 1.0)), hash(cell + vec2(1.0, 1.0)), u.x);
    return mix(low, high, u.y);
}

fn bend(place: vec4<f32>, kind: vec4<f32>, uv: vec2<f32>, aspect: f32, seconds: f32) -> vec2<f32> {
    let radius = max(place.z, 1e-4);
    let q = (uv - place.xy) * vec2(aspect, 1.0) / radius;
    if kind.x == WAVE {
        let ring = mix(WAVE_FIRST, 1.0, sqrt(kind.z));
        let reach = length(q);
        let band = 1.0 - smoothstep(0.0, WAVE_WIDTH, abs(reach - ring));
        let fade = (1.0 - kind.z) * (1.0 - kind.z);
        return q / max(reach, 1e-4) * band * fade * WAVE_BEND * radius;
    }
    let column = (q - vec2(0.0, -0.8)) * vec2(1.3, 0.6);
    let mask = 1.0 - smoothstep(0.35, 1.0, length(column));
    let flow = q * FIRE_GRAIN + vec2(kind.w * 7.3, seconds * FIRE_RISE);
    let wobble = vec2(smooth_noise(flow), smooth_noise(flow + vec2(19.1, 3.7))) - 0.5;
    return wobble * mask * kind.y * FIRE_BEND;
}

@fragment
fn fragment(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let aspect = heat.look.z;
    let here = textureLoad(depth, vec2<i32>(in.position.xy), 0);
    var offset = vec2(0.0);
    var nearest = 0.0;
    for (var i = 0u; i < u32(heat.look.y); i++) {
        let place = heat.places[i];
        if here <= place.w {
            let shift = bend(place, heat.kinds[i], in.uv, aspect, heat.look.x);
            if any(shift != vec2(0.0)) {
                offset += shift;
                nearest = max(nearest, place.w);
            }
        }
    }
    var uv = in.uv;
    if any(offset != vec2(0.0)) {
        let pulled = in.uv - clamp(offset, vec2(-MOST_BEND), vec2(MOST_BEND)) * vec2(1.0 / aspect, 1.0);
        // Linear filtering can pull colour from any of the four surrounding texels.
        let footprint = textureGather(depth, frame_sampler, pulled);
        if all(footprint <= vec4(nearest)) {
            uv = pulled;
        }
    }
    return textureSampleLevel(frame, frame_sampler, uv, 0.0);
}