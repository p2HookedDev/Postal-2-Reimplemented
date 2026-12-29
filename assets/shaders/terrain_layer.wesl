import bevy_pbr::{
    render::{
        pbr_functions::alpha_discard,
        pbr_fragment::pbr_input_from_standard_material,
        forward_io::{VertexOutput, FragmentOutput},
        mesh_view_bindings::view,
    },
};
import package::p2_render::decal_walk::{cluster_ranges, decal_list, TARGET_TERRAIN};
import package::p2_render::liquid_pool::{pool_at, pool_mirror, wet_color, POOL_EVEN_TONE};
import package::p2_render::projector::project;
import package::p2_render::layer_bindings::{apply_layers_uv, combined_base, divides, moved_base_uv, moved_rows, moving_base, moving_glow, post_lighting, transformed_uv, MOVING_BASE};
import package::p2_render::layer_types::LIGHT_UNLIT;
import package::p2_render::material_layers::material_layers;
import package::p2_render::dynamic_light::dynamic_light;
import package::p2_render::modern::is_modern;
import package::p2_render::modern_flag::modern_flag;
import package::p2_render::sun_shadow::{sun_found, sun_index};
import package::p2_render::surface::{modern_surface, retail_lit};
@if(BINDLESS)
import package::p2_render::layer_bindings::indices;
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

@if(!BINDLESS) {
@group(3) @binding(109) var alpha_map: texture_2d<f32>;
@group(3) @binding(110) var alpha_map_sampler: sampler;
}

@fragment
fn fragment(vertex_output: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var input = vertex_output;
    var light = vec3(0.5);
    @if(VERTEX_COLORS) {
        light = input.color.rgb;
        input.color = vec4(1.0);
    }
    let layers = material_layers(vertex_output);
    let base_rows = moved_rows(vertex_output, layers.moving_row, MOVING_BASE, layers.base_u, layers.base_v);
    let moved = layers.moving_row != 0u && !divides(base_rows);
@if(VERTEX_UVS_A)
    input.uv = moved_base_uv(base_rows, moved, vertex_output.uv);
    var pbr_input = pbr_input_from_standard_material(input, is_front);
    if moved {
        pbr_input.material.uv_transform = moving_base(base_rows);
    }
    let base_uv = transformed_uv(vertex_output, pbr_input);
    pbr_input.material.base_color = combined_base(vertex_output, pbr_input, layers);
    let mapped = moving_glow(vertex_output);
    let glow_mask = pbr_input.material.base_color.a;
    if mapped {
        pbr_input.material.base_color.a = 1.0;
    }
    @if(BINDLESS) {
        let index = indices(vertex_output);
        pbr_input.material.base_color.a *= textureSampleBias(
            bindless_textures_2d[index.alpha_map],
            bindless_samplers_filtering[index.alpha_map_sampler],
            vertex_output.uv_b,
            view.mip_bias
        ).r;
    }
    @else {
        pbr_input.material.base_color.a *= textureSampleBias(alpha_map, alpha_map_sampler, vertex_output.uv_b, view.mip_bias).r;
    }
    let base_alpha = select(pbr_input.material.base_color.a, glow_mask, mapped || layers.detail.z == 3.0);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );

    let alpha = pbr_input.material.base_color.a;
    let ranges = cluster_ranges(pbr_input);
    let decals = decal_list(vertex_output, pbr_input, ranges, true);

    var surface: vec3<f32>;
    let sun = sun_index();
    let normal = normalize(pbr_input.world_normal);
    let pool = pool_at(pbr_input, decals, normal, TARGET_TERRAIN, POOL_EVEN_TONE, base_uv, vertex_output.instance_index);
    let wet = wet_color(pbr_input.material.base_color.rgb, pool);
@if(POOL_MIRROR)
    let mirror = pool_mirror(pool);
    if (layers.flags & LIGHT_UNLIT) != 0u {
        surface = wet;
    } else if is_modern(modern_flag(vertex_output)) && sun_found(sun) {
        surface = modern_surface(vertex_output, pbr_input, sun, normal, layers, pbr_input.material.base_color, wet, false, false, pool, vec3(0.0), dynamic_light(pbr_input.world_position, normal, ranges), base_uv).rgb;
    } else {
        surface = retail_lit(wet, light);
    }
    var out: FragmentOutput;
    let layered = apply_layers_uv(vertex_output, vec4(surface, alpha), base_alpha, pbr_input, layers, base_uv);
    out.color = post_lighting(pbr_input, project(pbr_input, decals, pbr_input.material.base_color.rgb, layered, TARGET_TERRAIN, true, false));
@if(POOL_MIRROR)
    out.color.a = 1.0 + mirror;
    return out;
}
