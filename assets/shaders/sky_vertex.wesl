import bevy_pbr::{
    render::forward_io::{Vertex, VertexOutput},
    prepass::io as prepass_io,
};
import package::p2_render::mesh_vertex::mesh_vertex;
import package::p2_render::sky_view::sky_clip;

@vertex
fn vertex(vertex_no_morph: Vertex) -> VertexOutput {
    var out = mesh_vertex(vertex_no_morph);
@if(VERTEX_POSITIONS)
    out.position = sky_clip(out.position);
    return out;
}

@vertex
fn prepass_vertex() -> prepass_io::VertexOutput {
    var out: prepass_io::VertexOutput;
    return out;
}
