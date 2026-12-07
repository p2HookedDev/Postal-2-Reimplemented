import bevy_pbr::{
    render::{
        pbr_types,
        pbr_functions::alpha_discard,
        pbr_fragment::pbr_input_from_standard_material,
        mesh_functions::get_tag,
    },
};

@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@else
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};

@if(!PREPASS_PIPELINE)
import bevy_pbr::render::mesh_view_bindings::lights;
@if(!PREPASS_PIPELINE)
import bevy_render::color_operations::{linear_to_srgb, srgb_to_linear};
@if(!PREPASS_PIPELINE)
import package::p2_render::color::to_display;
@if(!PREPASS_PIPELINE)
import package::p2_render::sun_shadow::{sun_index, sun_map_visibility};
@if(!PREPASS_PIPELINE)
import package::p2_render::surface::material_levels;

@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

@if(MATERIAL_OIT_ENABLED)
import bevy_core_pipeline::oit::draw::oit_draw;

@if(BINDLESS)
import bevy_pbr::render::mesh_bindings::mesh;

// Matches `Loose::tints` in `debris.rs`: the linear tint, then the sprite's display colour and the sun's share in `w`.
struct PieceTint {
    tint: vec4<f32>,
    sun: vec4<f32>,
}

@if(BINDLESS) {
struct DebrisTints {
    at: array<PieceTint>,
}
@group(3) @binding(101) var<storage, read> tint_buffers: binding_array<DebrisTints>;
@group(3) @binding(102) var<storage> tint_indices: array<u32>;
}
@else {
@group(3) @binding(100) var<storage, read> tints: array<PieceTint>;
}

const SOLID_KEY: vec3<f32> = vec3(0.3, 0.9, 0.3);
const SOLID_SHADOW: f32 = 0.4;
const LIGHT_LIMIT: f32 = 2.0;

@if(!PREPASS_PIPELINE)
fn sunlit(in: VertexOutput, piece: PieceTint) -> vec4<f32> {
    let sun = sun_index();
    if piece.sun.w <= 0.0 || sun >= lights.n_directional_lights {
        return piece.tint;
    }
    let to_sun = lights.directional_lights[sun].direction_to_light;
    let seen = sun_map_visibility(material_levels(in), sun, in.world_position, to_sun, in.position.xy);
    let lit = linear_to_srgb(piece.tint.rgb) + piece.sun.rgb * to_display(lights.directional_lights[sun].color.rgb) * (seen * piece.sun.w);
    return vec4(srgb_to_linear(min(lit, piece.sun.rgb * LIGHT_LIMIT)), piece.tint.a);
}

@fragment
fn fragment(vertex_output: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var in = vertex_output;

@if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(in.position, in.visibility_range_dither);

@if(BINDLESS)
    let piece = tint_buffers[tint_indices[mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu]].at[get_tag(in.instance_index)];
@else
    let piece = tints[get_tag(in.instance_index)];
    var pbr_input = pbr_input_from_standard_material(in, is_front);
@if(PREPASS_PIPELINE)
    pbr_input.material.base_color *= piece.tint;
@else
    pbr_input.material.base_color *= sunlit(in, piece);

@if(VERTEX_COLORS && !PREPASS_PIPELINE) {
    let lit = SOLID_SHADOW + (1.0 - SOLID_SHADOW) * saturate(dot(normalize(in.world_normal), SOLID_KEY));
    pbr_input.material.base_color = vec4(pbr_input.material.base_color.rgb * lit, pbr_input.material.base_color.a);
}

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );

@if(PREPASS_PIPELINE)
    let out = deferred_output(in, pbr_input);
@if(!PREPASS_PIPELINE)
    var out: FragmentOutput;
@if(!PREPASS_PIPELINE)
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }

@if(!PREPASS_PIPELINE)
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);

@if(MATERIAL_OIT_ENABLED) {
    let alpha_mode = pbr_input.material.flags & pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    if alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_BLEND {
        oit_draw(in.position, vec4(out.color.rgb * out.color.a, out.color.a));
        discard;
    }
    if alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED
        || alpha_mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD {
        oit_draw(in.position, out.color);
        discard;
    }
}

    return out;
}
