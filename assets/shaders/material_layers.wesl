import bevy_pbr::render::forward_io::VertexOutput;
import package::p2_render::layer_types::ShaderLayers;
@if(BINDLESS)
import package::p2_render::layer_bindings::{indices, layers_array};
@else
import package::p2_render::layer_bindings::layers_data;

fn material_layers(in: VertexOutput) -> ShaderLayers {
@if(BINDLESS)
    return layers_array[indices(in).data];
@else
    return layers_data;
}
