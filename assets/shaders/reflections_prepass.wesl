import bevy_pbr::{
    render::{
        pbr_prepass_functions,
        pbr_bindings,
        pbr_types,
        pbr_functions,
        pbr_functions::SampleBias,
        mesh_bindings::mesh,
        mesh_view_bindings::view,
    },
    prepass::io as prepass_io,
};

import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

@if(BINDLESS)
import bevy_pbr::render::pbr_bindings::material_indices;
import package::p2_render::layer_types::LIGHT_UNLIT;
@if(BINDLESS)
import package::p2_render::layer_bindings::layers_array;
@if(BINDLESS)
import package::p2_render::material_tables::layer_indices;
@if(!BINDLESS)
import package::p2_render::layer_bindings::layers_data;
@if(COMBINER_STAGES && MAY_DISCARD)
import bevy_pbr::render::forward_io;
@if(COMBINER_STAGES && MAY_DISCARD)
import package::p2_render::layer_bindings::combined_base;
@if(COMBINER_STAGES && MAY_DISCARD)
import package::p2_render::material_layers::material_layers;

fn class_code(blend: vec4<f32>) -> f32 {
    if blend.z <= 0.0 {
        return 1.0;
    }
    switch u32(round(blend.y)) {
        case 2u: {
            return 0.0;
        }
        case 1u: {
            return 1.0 / 3.0;
        }
        case 3u: {
            return 2.0 / 3.0;
        }
        default: {
            return 1.0;
        }
    }
}

@if(COMBINER_STAGES && MAY_DISCARD)
const SMALLEST_FACE: f32 = 1e-30;

// Depth-only passes have no vertex normal. Reflection is independent of the face's sign.
@if(COMBINER_STAGES && MAY_DISCARD)
fn face_normal(position: vec3<f32>) -> vec3<f32> {
    let face = cross(dpdx(position), dpdy(position));
    let size = dot(face, face);
    if size > SMALLEST_FACE {
        return face * inverseSqrt(size);
    }
    return vec3(0.0, 1.0, 0.0);
}

// Must cut the same texels as the main pass.
@if(COMBINER_STAGES && MAY_DISCARD)
fn discard_staged_alpha(in: prepass_io::VertexOutput, world_normal: vec3<f32>) {
    var drawn: forward_io::VertexOutput;
@if(VERTEX_UVS_A)
    drawn.uv = in.uv;
@if(VERTEX_UVS_B)
    drawn.uv_b = in.uv_b;
@if(VERTEX_COLORS)
    drawn.color = in.color;
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    drawn.instance_index = in.instance_index;

@if(BINDLESS)
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
@if(BINDLESS)
    let material = &pbr_bindings::material_array[material_indices[slot].material];
@if(!BINDLESS)
    let material = &pbr_bindings::material;
    var pbr_input = pbr_types::pbr_input_new();
    pbr_input.material.base_color = (*material).base_color;
    pbr_input.world_position = in.world_position;
    pbr_input.world_normal = world_normal;
    let color = combined_base(drawn, pbr_input, material_layers(drawn));
    pbr_prepass_functions::prepass_alpha_discard((*material).flags, (*material).alpha_cutoff, color);
}

@if(PREPASS_FRAGMENT)
@fragment
fn fragment(in: prepass_io::VertexOutput, @builtin(front_facing) is_front: bool) -> prepass_io::FragmentOutput {
@if(BINDLESS)
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
@if(BINDLESS)
    let flags = pbr_bindings::material_array[material_indices[slot].material].flags;
@if(BINDLESS)
    let uv_transform = pbr_bindings::material_array[material_indices[slot].material].uv_transform;
@if(!BINDLESS)
    let flags = pbr_bindings::material.flags;
@if(!BINDLESS)
    let uv_transform = pbr_bindings::material.uv_transform;

@if(VISIBILITY_RANGE_DITHER)
    pbr_functions::visibility_range_dither(in.position, in.visibility_range_dither);

@if(NORMAL_PREPASS) {
    let double_sided = (flags & pbr_types::STANDARD_MATERIAL_FLAGS_DOUBLE_SIDED_BIT) != 0u;
    let mesh_flags = mesh[in.instance_index].flags;
    let is_logically_front = pbr_functions::winding_corrected_front_facing(mesh_flags, is_front);
    let world_normal = pbr_functions::prepare_world_normal(in.world_normal, double_sided, is_logically_front);
}

@if(COMBINER_STAGES && MAY_DISCARD) {
@if(NORMAL_PREPASS)
    discard_staged_alpha(in, world_normal);
@else
    discard_staged_alpha(in, face_normal(in.world_position.xyz));
}
@else
    pbr_prepass_functions::prepass_sample_color_and_alpha_discard(in);

    var out: prepass_io::FragmentOutput;

@if(UNCLIPPED_DEPTH_ORTHO_EMULATION)
    out.frag_depth = in.unclipped_depth;

@if(NORMAL_PREPASS) {
@if(BINDLESS)
    let layers = &layers_array[layer_indices[slot].data];
@else
    let layers = &layers_data;
    if ((*layers).flags & LIGHT_UNLIT) == 0u && (flags & pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        var normal = world_normal;

@if(VERTEX_UVS) {
@if(VERTEX_TANGENTS) {
@if(STANDARD_MATERIAL_NORMAL_MAP) {
@if(STANDARD_MATERIAL_NORMAL_MAP_UV_B)
        let uv = (uv_transform * vec3(in.uv_b, 1.0)).xy;
@else
        let uv = (uv_transform * vec3(in.uv, 1.0)).xy;
        var bias: SampleBias;
        bias.mip_bias = view.mip_bias;
@if(BINDLESS)
        let texture = bindless_textures_2d[material_indices[slot].normal_map_texture];
@else
        let texture = pbr_bindings::normal_map_texture;
@if(BINDLESS)
        let sampler_ = bindless_samplers_filtering[material_indices[slot].normal_map_sampler];
@else
        let sampler_ = pbr_bindings::normal_map_sampler;
        let Nt = textureSampleBias(texture, sampler_, uv, bias.mip_bias).rgb;
        let TBN = pbr_functions::calculate_tbn_mikktspace(normal, in.world_tangent);
        normal = pbr_functions::apply_normal_mapping(flags, TBN, double_sided, is_logically_front, Nt);
}
}
}

        out.normal = vec4(normal * 0.5 + vec3(0.5), class_code((*layers).blend));
    } else {
@if(ACTOR_SHADING)
        out.normal = vec4(in.world_normal * 0.5 + vec3(0.5), 1.0);
@else
        out.normal = vec4(world_normal * 0.5 + vec3(0.5), 1.0);
    }
}

@if(MOTION_VECTOR_PREPASS)
    out.motion_vector = pbr_prepass_functions::calculate_motion_vector(in.world_position, in.previous_world_position);

    return out;
}
@else
@fragment
fn fragment(in: prepass_io::VertexOutput) {
@if(COMBINER_STAGES && MAY_DISCARD)
    discard_staged_alpha(in, face_normal(in.world_position.xyz));
@else
    pbr_prepass_functions::prepass_sample_color_and_alpha_discard(in);
}
