import bevy_render::view::View;
import bevy_render::color_operations::{linear_to_srgb, srgb_to_linear};

struct Quad {
    center: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> quads: array<Quad>;
@group(0) @binding(2) var corona_texture: texture_2d<f32>;
@group(0) @binding(3) var corona_sampler: sampler;
@group(0) @binding(4) var scene: texture_2d<f32>;
@group(0) @binding(5) var canvas: texture_2d<f32>;

const CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) color: vec3<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32, @builtin(instance_index) instance: u32) -> Corner {
    let quad = quads[instance];
    let corner = CORNERS[index];
    let at = quad.center.xyz + quad.right.xyz * corner.x + quad.up.xyz * corner.y;
    return Corner(view.clip_from_world * vec4(at, 1.0), vec2(0.5 + 0.5 * corner.x, 0.5 - 0.5 * corner.y), quad.color.rgb);
}

@fragment
fn quad(in: Corner) -> @location(0) vec4<f32> {
    let texel = textureSampleBias(corona_texture, corona_sampler, in.uv, view.mip_bias);
    return vec4(linear_to_srgb(texel.rgb) * in.color, 0.0);
}

struct FullscreenOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// Retail adds coronas to its 8-bit picture: the sum is taken in display light and stops at white.
@fragment
fn composite(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let at = vec2<i32>(in.position.xy);
    let shown = textureLoad(scene, at, 0);
    let added = textureLoad(canvas, at, 0).rgb;
    if all(added <= vec3(0.0)) {
        return shown;
    }
    return vec4(srgb_to_linear(min(linear_to_srgb(shown.rgb) + added, vec3(1.0))), shown.a);
}
