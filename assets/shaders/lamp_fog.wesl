import package::p2_render::screen_pass::{pattern, texel_at, view_at};
import package::p2_render::lamp_falloff::{lamp_radial, spot_cone};

struct FogLamp {
    place: vec4<f32>,
    color: vec4<f32>,
    along: vec4<f32>,
}

struct LampFog {
    view_from_clip: mat4x4<f32>,
    lamps: array<FogLamp, 4>,
    look: vec4<f32>,
    viewport: vec4<f32>,
}

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> fog: LampFog;
@group(0) @binding(2) var marched: texture_2d<f32>;

const DEPTH_EASE: f32 = 0.0001;

struct FullscreenOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

fn texel_of(uv: vec2<f32>) -> vec2<i32> {
    let size = vec2<i32>(textureDimensions(depth));
    return clamp(texel_at(uv, fog.viewport), vec2(0), size - 1);
}

fn ray_length(uv: vec2<f32>) -> f32 {
    let z = textureLoad(depth, texel_of(uv), 0);
    if z <= 0.0 {
        return fog.look.w;
    }
    return min(length(view_at(fog.view_from_clip, uv, z)), fog.look.w);
}

fn lamp_glow(lamp: FogLamp, p: vec3<f32>) -> vec3<f32> {
    let to_point = p - lamp.place.xyz;
    let d2 = dot(to_point, to_point);
    let reach = lamp.place.w;
    if d2 >= reach * reach {
        return vec3(0.0);
    }
    let d = sqrt(d2);
    let x = d / reach;
    var cone = 1.0;
    if lamp.color.w >= -1.0 {
        cone = spot_cone((dot(lamp.along.xyz, to_point / max(d, 1e-4)) - lamp.color.w) / max(1.0 - lamp.color.w, 1e-4));
    }
    return lamp.color.rgb * (lamp_radial(x, x * x) * cone);
}

@fragment
fn march(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let way = normalize(view_at(fog.view_from_clip, in.uv, 1.0));
    let whole = ray_length(in.uv);
    let count = min(u32(fog.look.y), 4u);
    var start = whole;
    var end = 0.0;
    var spans: array<vec2<f32>, 4>;
    for (var i = 0u; i < count; i++) {
        let lamp = fog.lamps[i];
        let along = dot(way, lamp.place.xyz);
        let gap = along * along - dot(lamp.place.xyz, lamp.place.xyz) + lamp.place.w * lamp.place.w;
        if gap > 0.0 {
            let chord = sqrt(gap);
            spans[i] = vec2(max(along - chord, 0.0), min(along + chord, whole));
            // A chord wholly behind the eye or past the wall gives no glow: it must not stretch the march.
            if spans[i].y > spans[i].x {
                start = min(start, spans[i].x);
                end = max(end, spans[i].y);
            }
        }
    }
    var sum = vec3(0.0);
    if end > start {
        let steps = i32(fog.look.z);
        let stride = (end - start) / f32(steps);
        let first = start + stride * (f32(pattern(vec2<u32>(in.position.xy))) + 0.5) / 16.0;
        for (var i = 0u; i < count; i++) {
            let span = spans[i];
            if span.y > span.x {
                let lamp = fog.lamps[i];
                let last = min(i32(floor((span.y - first) / stride)) + 1, steps - 1);
                for (var s = max(i32(ceil((span.x - first) / stride)) - 1, 0); s <= last; s++) {
                    sum += lamp_glow(lamp, way * (first + stride * f32(s)));
                }
            }
        }
        sum *= stride * fog.look.x;
    }
    return vec4(sum, whole);
}

@fragment
fn composite(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let here = ray_length(in.uv);
    let small = vec2<i32>(textureDimensions(marched));
    let corner = vec2<i32>(in.uv * vec2<f32>(small)) - 2;
    var sum = vec3(0.0);
    var weight = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let tap = textureLoad(marched, clamp(corner + vec2(x, y), vec2(0), small - 1), 0);
            let apart = (tap.a - here) / max(here, 1.0);
            let w = 1.0 / (DEPTH_EASE + apart * apart);
            sum += tap.rgb * w;
            weight += w;
        }
    }
    return vec4(sum / weight, 0.0);
}
