import bevy_pbr::{
    render::{
        pbr_functions::{alpha_discard, apply_pbr_lighting},
        pbr_fragment::pbr_input_from_standard_material,
        forward_io::{VertexOutput, FragmentOutput},
        pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
    },
};
import package::p2_render::decal_walk::{cluster_ranges, decal_list, mesh_target};
import package::p2_render::projector::project;
import package::p2_render::layer_bindings::{apply_layers, base_vertex_alpha, combined_base, decoration_alpha, divides, moved_base_uv, moved_rows, moving_base, post_lighting, test_blend_alpha, MOVING_BASE};
import package::p2_render::layer_types::LIGHT_UNLIT;
import package::p2_render::material_layers::material_layers;

@fragment
fn fragment(vertex_output: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let layers = material_layers(vertex_output);
    let base_rows = moved_rows(vertex_output, layers.moving_row, MOVING_BASE, layers.base_u, layers.base_v);
    let moved = layers.moving_row != 0u && !divides(base_rows);
    var projected = vertex_output;
@if(VERTEX_COLORS && !COMBINER_STAGES)
    projected.color.a = base_vertex_alpha(projected.color.a, layers.flags);
@if(VERTEX_UVS_A)
    projected.uv = moved_base_uv(base_rows, moved, vertex_output.uv);
    var pbr_input = pbr_input_from_standard_material(projected, is_front);
    if moved {
        pbr_input.material.uv_transform = moving_base(base_rows);
    }
    pbr_input.material.base_color = combined_base(vertex_output, pbr_input, layers);
    let base_alpha = pbr_input.material.base_color.a;
    pbr_input.material.base_color.a *= decoration_alpha(vertex_output, layers.decoration);
    test_blend_alpha(layers.blend_cutoff, pbr_input.material.base_color.a);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );

    var color = pbr_input.material.base_color;
    if (layers.flags & LIGHT_UNLIT) == 0u && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        var lit_input = pbr_input;
        lit_input.material.emissive = vec4(0.0);
        color = apply_pbr_lighting(lit_input);
    }
    var out: FragmentOutput;
    let layered = apply_layers(vertex_output, color, base_alpha, pbr_input, layers);
    let ranges = cluster_ranges(pbr_input);
    let decals = decal_list(vertex_output, pbr_input, ranges, false);
    out.color = post_lighting(pbr_input, project(pbr_input, decals, pbr_input.material.base_color.rgb, layered, mesh_target(vertex_output.instance_index), false, false));
    return out;
}
