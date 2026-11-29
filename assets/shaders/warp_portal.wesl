import bevy_pbr::render::{forward_io::VertexOutput, mesh_view_bindings::view};

@group(3) @binding(0) var far_side: texture_2d<f32>;
@group(3) @binding(1) var far_sampler: sampler;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = (in.position.xy - view.viewport.xy) / view.viewport.zw;
    return vec4<f32>(textureSampleLevel(far_side, far_sampler, uv, 0.0).rgb, 1.0);
}
