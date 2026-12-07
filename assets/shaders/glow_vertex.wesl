import bevy_pbr::render::forward_io::{Vertex, VertexOutput};
import package::p2_render::glow::tag_glow;
import package::p2_render::mesh_vertex::mesh_vertex;
import package::p2_render::sky_view::sky_clip;

@vertex
fn vertex(vertex_in: Vertex, @location(8) zone_tint: vec4<f32>) -> VertexOutput {
    var out = mesh_vertex(vertex_in);
@if(SKY_VIEW)
    out.position = sky_clip(out.position);
    let glow = tag_glow(vertex_in.instance_index);
    let ambient = clamp(floor((zone_tint.rgb + glow) * 255.0), vec3(0.0), vec3(255.0)) * 0.5;
    let packed = u32(zone_tint.a);
    let tint = vec3(f32(packed >> 16u), f32((packed >> 8u) & 255u), f32(packed & 255u));
@if(VERTEX_COLORS)
    out.color = vec4(pow(2.0 * clamp(floor(vertex_in.color.rgb + ambient * tint / 255.0), vec3(0.0), vec3(255.0)) / 255.0, vec3(2.2)), vertex_in.color.a);
    return out;
}
