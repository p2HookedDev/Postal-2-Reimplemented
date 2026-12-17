import bevy_pbr::render::forward_io::VertexOutput;
@if(BINDLESS)
import bevy_pbr::render::mesh_bindings::mesh;
@if(BINDLESS && TERRAIN_INDICES)
import package::p2_render::material_tables::terrain_indices;
@if(BINDLESS && !TERRAIN_INDICES)
import package::p2_render::material_tables::layer_indices;

@if(BINDLESS)
enable wgpu_binding_array;

// Mirrors `ModernFlags` in `modern/flags.rs`.
struct ModernFlags {
    bits: u32,
}

@if(BINDLESS) {
@group(3) @binding(154) var<storage, read> modern_flags_array: binding_array<ModernFlags>;
}
@else {
@group(3) @binding(135) var<storage, read> modern_flags_data: ModernFlags;
}

const TERRAIN_FLAGS_SLOT: u32 = 35u;

fn modern_flag(in: VertexOutput) -> u32 {
@if(BINDLESS) {
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
@if(TERRAIN_INDICES) {
    return modern_flags_array[terrain_indices[slot][TERRAIN_FLAGS_SLOT]].bits;
}
@else {
    return modern_flags_array[layer_indices[slot].modern_flags].bits;
}
}
@else {
    return modern_flags_data.bits;
}
}
