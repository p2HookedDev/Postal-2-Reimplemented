@if(BINDLESS)
import package::p2_render::layer_types::LayerIndices;

@if(BINDLESS) {
@group(3) @binding(108) var<storage> layer_indices: array<LayerIndices>;
@group(3) @binding(134) var<storage> terrain_indices: array<array<u32, 42>>;
}
