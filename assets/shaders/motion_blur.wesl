import package::p2_render::color::{to_display, to_linear};

struct Blur {
    weight: vec4<f32>,
}

@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var history: texture_2d<f32>;
@group(0) @binding(2) var<uniform> blur: Blur;

struct FullscreenOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct Blended {
    @location(0) screen: vec4<f32>,
    @location(1) history: vec4<f32>,
}

// Retail mixes the 8-bit picture it shows, so the frames are mixed as display colours.
@fragment
fn fragment(in: FullscreenOutput) -> Blended {
    let at = vec2<i32>(in.position.xy);
    let now = to_display(textureLoad(frame, at, 0).rgb);
    let before = to_display(textureLoad(history, at, 0).rgb);
    let shown = vec4(to_linear(mix(before, now, blur.weight.x)), 1.0);
    return Blended(shown, shown);
}
