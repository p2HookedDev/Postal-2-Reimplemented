import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_functions::get_world_from_local,
    mesh_view_bindings::view,
    pbr_bindings,
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types,
};
import package::p2_render::shader_layers::{detail, glow, specular};
import package::p2_render::color::{DISPLAY_GAMMA, to_display, to_linear};
import package::p2_render::modern::{GLASS_CLASS, is_see_through, mirrors_screen, sky_mask};
import package::p2_render::sky_view::sky_before_near;
import package::p2_render::layer_types::{DecorationParams, ShaderLayers, StageData, SWITCHABLE};
@if(BINDLESS)
import package::p2_render::layer_types::LayerIndices;
@if(BINDLESS)
import package::p2_render::material_tables::layer_indices;
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d, bindless_textures_cube};
@if(BINDLESS)
import bevy_pbr::render::{mesh_bindings::mesh, pbr_bindings::material_indices};

@if(BINDLESS)
@group(3) @binding(107) var<storage> layers_array: array<ShaderLayers>;
@if(!BINDLESS)
@group(3) @binding(100) var<uniform> layers_data: ShaderLayers;

@if(!BINDLESS) {
@group(3) @binding(101) var detail_texture: texture_2d<f32>;
@group(3) @binding(102) var detail_sampler: sampler;
@group(3) @binding(103) var specular_texture: texture_cube<f32>;
@group(3) @binding(104) var specular_sampler: sampler;
@group(3) @binding(105) var flat_specular_texture: texture_2d<f32>;
@group(3) @binding(106) var flat_specular_sampler: sampler;
@group(3) @binding(111) var stage_0_texture: texture_2d<f32>;
@group(3) @binding(112) var stage_0_sampler: sampler;
@group(3) @binding(113) var stage_1_texture: texture_2d<f32>;
@group(3) @binding(114) var stage_1_sampler: sampler;
@group(3) @binding(115) var stage_2_texture: texture_2d<f32>;
@group(3) @binding(116) var stage_2_sampler: sampler;
@group(3) @binding(117) var stage_3_texture: texture_2d<f32>;
@group(3) @binding(118) var stage_3_sampler: sampler;
@group(3) @binding(119) var stage_4_texture: texture_2d<f32>;
@group(3) @binding(120) var stage_4_sampler: sampler;
@group(3) @binding(121) var stage_5_texture: texture_2d<f32>;
@group(3) @binding(122) var stage_5_sampler: sampler;
@group(3) @binding(123) var stage_6_texture: texture_2d<f32>;
@group(3) @binding(124) var stage_6_sampler: sampler;
@group(3) @binding(125) var stage_7_texture: texture_2d<f32>;
@group(3) @binding(126) var stage_7_sampler: sampler;
@group(3) @binding(127) var stage_cube_texture: texture_cube<f32>;
@group(3) @binding(128) var stage_cube_sampler: sampler;
@group(3) @binding(129) var moving_texture: texture_2d<f32>;
}

@if(BINDLESS)
fn indices(in: VertexOutput) -> LayerIndices {
    return layer_indices[mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu];
}

// A row as `animated_materials.rs` writes it: base U and V, specular U and V, then each stage's U and V.
const MOVING_BASE: u32 = 0u;
const MOVING_SECONDARY: u32 = 2u;
const MOVING_STAGES: u32 = 4u;

fn moving_texel(in: VertexOutput, row: u32, texel: u32) -> vec4<f32> {
    let at = vec2(texel, row - 1u);
@if(BINDLESS)
    return textureLoad(bindless_textures_2d[indices(in).moving], at, 0);
@else
    return textureLoad(moving_texture, at, 0);
}

fn moving_base(rows: mat2x4<f32>) -> mat3x3<f32> {
    let u = rows[0];
    let v = rows[1];
    return mat3x3(vec3(u.x, v.x, 0.0), vec3(u.y, v.y, 0.0), vec3(u.z, v.z, 1.0));
}

// Read at each use: a copy of the whole `ShaderLayers` keeps its stage array in slow per-pixel memory.
fn moved_rows(in: VertexOutput, row: u32, texel: u32, u: vec4<f32>, v: vec4<f32>) -> mat2x4<f32> {
    if row == 0u {
        return mat2x4(u, v);
    }
    return mat2x4(moving_texel(in, row, texel), moving_texel(in, row, texel + 1u));
}

fn transformed_uv(in: VertexOutput, pbr_input: pbr_types::PbrInput) -> vec2<f32> {
@if(VERTEX_UVS_A)
    return (pbr_input.material.uv_transform * vec3(in.uv, 1.0)).xy;
@else
    return vec2(0.0);
}

fn premultiplied(flags: u32) -> bool {
    return (flags & pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS) == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED;
}

fn decoration_alpha(in: VertexOutput, placement: DecorationParams) -> f32 {
    if placement.enabled == 0u {
        return 1.0;
    }
    let origin = get_world_from_local(in.instance_index)[3].xyz;
    let d = distance(view.world_position.xyz, origin);
    let radius = placement.fadeout_radius;
    if d > radius.y {
        discard;
    }
    var alpha = f32(placement.color >> 24u);
    if d > radius.x {
        alpha = floor(alpha * (1.0 - (d - radius.x) / (radius.y - radius.x)));
    }
    return alpha / 255.0;
}

fn test_blend_alpha(cutoff: f32, alpha: f32) {
    if alpha < cutoff {
        discard;
    }
}

fn clear_texel(in: VertexOutput, flags: u32, color: vec4<f32>, material_class: f32) -> bool {
    if !is_see_through(flags) || color.a > 0.0 || material_class == GLASS_CLASS {
        return false;
    }
    return !premultiplied(flags) || (all(color.rgb <= vec3(0.0)) && u32(late_layers(in).specular.x + 0.5) == 0u);
}

fn clip_sky_near(world_position: vec3<f32>) {
@if(SKY_VIEW) {
    if sky_before_near(world_position, view.world_from_view, view.clip_from_view[3][2]) {
        discard;
    }
}
}

fn moving_glow(in: VertexOutput) -> bool {
@if(VERTEX_UVS_A)
    return late_layers(in).detail.z == 2.0;
@else
    return false;
}

fn secondary_uv(in: VertexOutput, uv: vec2<f32>) -> vec2<f32> {
    let late = late_layers(in);
    let rows = moved_rows(in, late.moving_row, MOVING_SECONDARY, late.secondary_u, late.secondary_v);
    return divided_uv(rows[0], rows[1], uv);
}

fn apply_layers(in: VertexOutput, color: vec4<f32>, base_alpha: f32, pbr_input: pbr_types::PbrInput, layers: ShaderLayers) -> vec4<f32> {
    return apply_layers_uv(in, color, base_alpha, pbr_input, layers, transformed_uv(in, pbr_input));
}

fn apply_layers_uv(in: VertexOutput, color: vec4<f32>, base_alpha: f32, pbr_input: pbr_types::PbrInput, layers: ShaderLayers, uv: vec2<f32>) -> vec4<f32> {
    let mapped = moving_glow(in);
    var glow_uv = uv;
    if mapped {
        glow_uv = secondary_uv(in, uv);
    }
    let emissive = glow(in, pbr_input.material.flags, glow_uv);
    let mode = u32(late_layers(in).specular.x + 0.5);
    // Bevy defines this only for the premultiplied, add and multiply alpha modes; the others never blend so.
    var multi_pass = false;
@if(PREMULTIPLY_ALPHA) {
    multi_pass = premultiplied(pbr_input.material.flags);
}
    var out = color.rgb;
    if mapped {
        out = to_linear(mix(to_display(out), to_display(emissive.rgb), base_alpha));
    } else if late_layers(in).detail.z == 4.0 {
        out = to_linear(mix(to_display(out), to_display(pbr_input.material.base_color.rgb), emissive.a));
    } else if !multi_pass {
        out += emissive.rgb;
    }
@if(VERTEX_UVS_A) {
    let detail_at = late_layers(in).detail;
    if detail_at.w != 0.0 {
        let detail_uv = uv * detail_at.x;
@if(BINDLESS)
        let index = indices(in);
@if(BINDLESS)
        let texel = textureSampleBias(bindless_textures_2d[index.detail], bindless_samplers_filtering[index.detail_sampler], detail_uv, detail_at.y);
@else
        let texel = textureSampleBias(detail_texture, detail_sampler, detail_uv, detail_at.y);
        out = detail(out, texel.rgb);
    }
}
    var alpha = color.a;
    if multi_pass && !mapped {
        let glow_mode = late_layers(in).detail.z;
        let base = pbr_input.material.base_color;
        let staged = glow_mode == 1.0;
        let repeated = glow_mode == 3.0;
        // A shared base supplies the glow mask itself. Emissive alpha can then hold specularity.
        let mask = select(select(emissive.a, 0.0, mode == 4u), base_alpha, repeated);
        let k = mask * select(color.a, base.a, staged || repeated);
        let light = select(color.a * emissive.rgb, k * base.rgb, staged || repeated);
        out = color.a * (1.0 - k) * out + light;
        alpha = 1.0 - (1.0 - color.a) * (1.0 - k);
    }
    if mode != 0u && !mirrors_screen(is_see_through(pbr_input.material.flags), layers.blend.y) {
        let late = late_layers(in);
        var mask = 1.0;
        switch mode {
            case 2u: { mask = base_alpha; }
            case 3u: { mask = late.specular.z; }
            case 4u: { mask = emissive.a; }
            default: {}
        }
        var reflection: vec3<f32>;
@if(SPECULAR_STAGES) {
        // The Combiner's own alpha is a stage argument. Only the Shader's mask weights the reflection.
        reflection = stage_result(in, pbr_input, layers).rgb;
}
@else {
        let direction = env_direction(pbr_input, late.specular.y >= 0.5);
@if(BINDLESS)
        let index = indices(in);
        var texel: vec4<f32>;
        if late.specular.w < 0.5 {
@if(BINDLESS)
            texel = textureSampleBias(bindless_textures_cube[index.specular], bindless_samplers_filtering[index.specular_sampler], direction, view.mip_bias);
@else
            texel = textureSampleBias(specular_texture, specular_sampler, direction, view.mip_bias);
        } else {
            var flat_uv = direction.xy;
@if(VERTEX_UVS_A)
            if late.specular.w > 1.5 {
                flat_uv = in.uv;
            }
            flat_uv = secondary_uv(in, flat_uv);
@if(BINDLESS)
            texel = textureSampleBias(bindless_textures_2d[index.flat_specular], bindless_samplers_filtering[index.flat_specular_sampler], flat_uv, view.mip_bias);
@else
            texel = textureSampleBias(flat_specular_texture, flat_specular_sampler, flat_uv, view.mip_bias);
        }
        reflection = to_display(texel.rgb);
}
        out = specular(out, reflection, mask);
    }
    if layers.decoration.enabled != 0u {
        let color = unpack4x8unorm(layers.decoration.color);
        out = lit_color(layers, out, to_linear(2.0 * color.rgb));
    }
    return vec4(out, alpha);
}

fn env_direction(pbr_input: pbr_types::PbrInput, world: bool) -> vec3<f32> {
    let normal = normalize(pbr_input.world_normal);
    let to_eye = normalize(view.world_position.xyz - pbr_input.world_position.xyz);
    let reflected = reflect(-to_eye, normal);
    if world {
        return reflected.xzy;
    }
    let camera = (view.view_from_world * vec4(reflected, 0.0)).xyz;
    return vec3(camera.x, camera.y, -camera.z);
}

const STAGE_CUBE: u32 = 9u;

fn stage_texel(in: VertexOutput, slot: u32, uv: vec2<f32>, direction: vec3<f32>) -> vec4<f32> {
@if(BINDLESS) {
    let entry = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    if slot == STAGE_CUBE {
        return textureSampleBias(bindless_textures_cube[layer_indices[entry].stage_cube], bindless_samplers_filtering[layer_indices[entry].stage_cube_sampler], direction, view.mip_bias);
    }
    let at = 2u * (slot - 1u);
    return textureSampleBias(bindless_textures_2d[layer_indices[entry].stages[at]], bindless_samplers_filtering[layer_indices[entry].stages[at + 1u]], uv, view.mip_bias);
}
@else {
    switch slot {
        case 1u: { return textureSampleBias(stage_0_texture, stage_0_sampler, uv, view.mip_bias); }
        case 2u: { return textureSampleBias(stage_1_texture, stage_1_sampler, uv, view.mip_bias); }
        case 3u: { return textureSampleBias(stage_2_texture, stage_2_sampler, uv, view.mip_bias); }
        case 4u: { return textureSampleBias(stage_3_texture, stage_3_sampler, uv, view.mip_bias); }
        case 5u: { return textureSampleBias(stage_4_texture, stage_4_sampler, uv, view.mip_bias); }
        case 6u: { return textureSampleBias(stage_5_texture, stage_5_sampler, uv, view.mip_bias); }
        case 7u: { return textureSampleBias(stage_6_texture, stage_6_sampler, uv, view.mip_bias); }
        case 8u: { return textureSampleBias(stage_7_texture, stage_7_sampler, uv, view.mip_bias); }
        default: { return textureSampleBias(stage_cube_texture, stage_cube_sampler, direction, view.mip_bias); }
    }
}
}

fn stage_uv(in: VertexOutput, stage: StageData, direction: vec3<f32>) -> vec2<f32> {
    var uv = direction.xy;
@if(VERTEX_UVS_A)
    if stage.ops.w == 0u {
        uv = in.uv;
    }
@if(VERTEX_UVS_B)
    if stage.ops.w == 1u {
        uv = in.uv_b;
    }
@if(VERTEX_UVS_A && !VERTEX_UVS_B)
    if stage.ops.w == 1u {
        uv = in.uv;
    }
    return divided_uv(stage.u, stage.v, uv);
}

fn divided_uv(u: vec4<f32>, v: vec4<f32>, uv: vec2<f32>) -> vec2<f32> {
    return vec2(dot(u.xyz, vec3(uv, 1.0)), dot(v.xyz, vec3(uv, 1.0))) / (1.0 + u.w * uv.x + v.w * uv.y);
}

fn divides(rows: mat2x4<f32>) -> bool {
    return rows[0].w != 0.0 || rows[1].w != 0.0;
}

fn projected_base_uv(rows: mat2x4<f32>, uv: vec2<f32>) -> vec2<f32> {
    if !divides(rows) {
        return uv;
    }
    return divided_uv(rows[0], rows[1], uv);
}

fn moved_base_uv(rows: mat2x4<f32>, moved: bool, uv: vec2<f32>) -> vec2<f32> {
    if moved {
        return (moving_base(rows) * vec3(uv, 1.0)).xy;
    }
    return projected_base_uv(rows, uv);
}

// Must match `p2_assets::combiner::Source` codes and `ARG_COMPLEMENT` in `shader_layers.rs`.
const ARG_CURRENT: u32 = 0u;
const ARG_TEXTURE: u32 = 1u;
const ARG_DIFFUSE: u32 = 2u;
const ARG_SOURCE_BITS: u32 = 15u;
const ARG_COMPLEMENT: u32 = 16u;

fn stage_arg(code: u32, current: vec4<f32>, texel: vec4<f32>, diffuse: vec4<f32>, factor: vec4<f32>) -> vec4<f32> {
    var value = factor;
    switch code & ARG_SOURCE_BITS {
        case ARG_CURRENT: { value = current; }
        case ARG_TEXTURE: { value = texel; }
        case ARG_DIFFUSE: { value = diffuse; }
        default: {}
    }
    return select(value, 1.0 - value, (code & ARG_COMPLEMENT) != 0u);
}

// `p2_assets::combiner::StageOp` codes (0 selects argument 1), clamped like D3D's fixed-function stages.
const OP_SELECT_ARG2: u32 = 1u;
const OP_MODULATE: u32 = 2u;
const OP_MODULATE_2X: u32 = 3u;
const OP_MODULATE_4X: u32 = 4u;
const OP_ADD: u32 = 5u;
const OP_SUBTRACT: u32 = 6u;
const OP_BLEND_DIFFUSE_ALPHA: u32 = 7u;
const OP_BLEND_TEXTURE_ALPHA: u32 = 8u;
const OP_BLEND_FACTOR_ALPHA: u32 = 9u;
const OP_BLEND_CURRENT_ALPHA: u32 = 10u;
const OP_MODULATE_ALPHA_ADD_COLOR: u32 = 11u;

fn stage_op(op: u32, a: vec4<f32>, b: vec4<f32>, current: vec4<f32>, texel: vec4<f32>, diffuse: vec4<f32>, factor: vec4<f32>) -> vec4<f32> {
    var out = a;
    switch op {
        case OP_SELECT_ARG2: { out = b; }
        case OP_MODULATE: { out = a * b; }
        case OP_MODULATE_2X: { out = a * b * 2.0; }
        case OP_MODULATE_4X: { out = a * b * 4.0; }
        case OP_ADD: { out = a + b; }
        case OP_SUBTRACT: { out = a - b; }
        case OP_BLEND_DIFFUSE_ALPHA: { out = mix(b, a, diffuse.a); }
        case OP_BLEND_TEXTURE_ALPHA: { out = mix(b, a, texel.a); }
        case OP_BLEND_FACTOR_ALPHA: { out = mix(b, a, factor.a); }
        case OP_BLEND_CURRENT_ALPHA: { out = mix(b, a, current.a); }
        case OP_MODULATE_ALPHA_ADD_COLOR: { out = a + a.a * b; }
        default: {}
    }
    return clamp(out, vec4(0.0), vec4(1.0));
}

// Read through the binding: a stage taken from a by-value copy keeps all eight stages live for every pixel.
fn stage_at(in: VertexOutput, i: u32) -> StageData {
@if(BINDLESS)
    return layers_array[indices(in).data].stages[i];
@else
    return layers_data.stages[i];
}

struct LateLayers {
    detail: vec4<f32>,
    specular: vec4<f32>,
    secondary_u: vec4<f32>,
    secondary_v: vec4<f32>,
    moving_row: u32,
}

fn late_layers(in: VertexOutput) -> LateLayers {
@if(BINDLESS)
    let layers = &layers_array[indices(in).data];
@else
    let layers = &layers_data;
    return LateLayers((*layers).detail, (*layers).specular, (*layers).secondary_u, (*layers).secondary_v, (*layers).moving_row);
}

fn base_vertex_alpha(alpha: f32, flags: u32) -> f32 {
    return select(alpha, 1.0, (flags & SWITCHABLE) != 0u);
}

fn combined_base(in: VertexOutput, pbr_input: pbr_types::PbrInput, layers: ShaderLayers) -> vec4<f32> {
@if(COMBINER_STAGES) {
    let current = stage_result(in, pbr_input, layers);
    // Bevy's base alpha also holds the vertex alpha, which reaches the stages only as an argument.
@if(BINDLESS)
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
@if(BINDLESS)
    let tint_alpha = pbr_bindings::material_array[material_indices[slot].material].base_color.a;
@else
    let tint_alpha = pbr_bindings::material.base_color.a;
    return vec4(pbr_input.material.base_color.rgb * to_linear(current.rgb), tint_alpha * current.a);
}
@else {
    return pbr_input.material.base_color;
}
}

@if(COMBINER_STAGES || SPECULAR_STAGES)
fn stage_result(in: VertexOutput, pbr_input: pbr_types::PbrInput, layers: ShaderLayers) -> vec4<f32> {
    let count = min(layers.stage_count, 8u);
    var diffuse = vec4(1.0);
@if(VERTEX_COLORS && COMBINER_STAGES && !LAMP_CHART)
    diffuse.a = in.color.a;
    let camera = env_direction(pbr_input, false);
    let world = env_direction(pbr_input, true);
    var current = diffuse;
    var stage = stage_at(in, 0u);
    var rows = moved_rows(in, layers.moving_row, MOVING_STAGES, stage.u, stage.v);
    for (var i = 0u; i < count; i++) {
        let k = min(i + 1u, count - 1u);
        let ahead = stage_at(in, k);
        let ahead_rows = moved_rows(in, layers.moving_row, MOVING_STAGES + 2u * k, ahead.u, ahead.v);
        stage.u = rows[0];
        stage.v = rows[1];
        var texel = vec4(1.0);
        if stage.ops.z != 0u {
            let direction = select(camera, world, stage.ops.w == 3u);
            let sampled = stage_texel(in, stage.ops.z, stage_uv(in, stage, direction), direction);
            texel = vec4(to_display(sampled.rgb), sampled.a);
        }
        let factor = layers.factor;
        let color = stage_op(stage.ops.x, stage_arg(stage.args.x, current, texel, diffuse, factor), stage_arg(stage.args.y, current, texel, diffuse, factor), current, texel, diffuse, factor);
        let alpha = stage_op(stage.ops.y, stage_arg(stage.args.z, current, texel, diffuse, factor), stage_arg(stage.args.w, current, texel, diffuse, factor), current, texel, diffuse, factor);
        current = vec4(color.rgb, alpha.a);
        stage = ahead;
        rows = ahead_rows;
    }
    return current;
}

// A standalone lighting extension can supply an already inverted image.
fn stored_inverse(layers: ShaderLayers) -> bool {
@if(P2_DARKEN)
    return false;
@else
    return layers.blend.x != 0.0;
}

fn lit_color(layers: ShaderLayers, stored: vec3<f32>, light: vec3<f32>) -> vec3<f32> {
    if !stored_inverse(layers) {
        return stored * light;
    }
    let lit = to_linear(1.0 - to_display(stored)) * light;
    return to_linear(1.0 - min(to_display(lit), vec3(1.0)));
}

// Retail fogs 1x static light as its own pass: subtract `light_pass_fog` after `post_lighting`.
fn fogged_light(pbr_input: pbr_types::PbrInput, light: vec3<f32>) -> vec3<f32> {
@if(P2_ADDITIVE || P2_BRIGHTEN || P2_DARKEN || P2_MODULATE || P2_ALPHA_MODULATE)
    return light;
@else
    return main_pass_post_lighting_processing(pbr_input, vec4(light, 1.0)).rgb;
}

fn light_pass_fog(pbr_input: pbr_types::PbrInput, fogged: vec3<f32>) -> vec3<f32> {
@if(P2_ADDITIVE || P2_BRIGHTEN || P2_DARKEN || P2_MODULATE || P2_ALPHA_MODULATE)
    return vec3(0.0);
@else
    return main_pass_post_lighting_processing(pbr_input, vec4(0.0, 0.0, 0.0, 1.0)).rgb * (1.0 - fogged);
}

// Bevy fogs to the full fog colour, but a premultiplied surface covers only its alpha; specular fogs to black
// (unverified).
fn post_lighting(pbr_input: pbr_types::PbrInput, color: vec4<f32>) -> vec4<f32> {
    clip_sky_near(pbr_input.world_position.xyz);
@if(P2_ADDITIVE || P2_BRIGHTEN || P2_DARKEN || P2_MODULATE || P2_ALPHA_MODULATE) {
    // Alpha one keeps Bevy from multiplying the colour by the texture alpha.
    let left = main_pass_post_lighting_processing(pbr_input, vec4(1.0)).rgb
        - main_pass_post_lighting_processing(pbr_input, vec4(0.0, 0.0, 0.0, 1.0)).rgb;
@if(P2_MODULATE) {
    // DstColor, SrcColor doubles the product, so middle grey must be neutral in the linear target.
    let factor = min(color.rgb * (0.5 * pow(2.0, DISPLAY_GAMMA)), vec3(1.0));
    return vec4(mix(vec3(0.5), factor, left), 0.0);
}
@elif(P2_DARKEN) {
    // The target takes OneMinusSrc in linear space.
    let keep = to_linear(1.0 - min(to_display(color.rgb), vec3(1.0)));
    return vec4((1.0 - keep) * left, 0.0);
}
@elif(P2_BRIGHTEN) {
    return vec4(clamp(color.rgb, vec3(0.0), vec3(1.0)) * left, 0.0);
}
@elif(P2_ALPHA_MODULATE) {
    return vec4(color.rgb * left, color.a);
}
@else {
    return vec4(color.rgb * left, 0.0);
}
}
@else {
@if(PREMULTIPLY_ALPHA) {
    if premultiplied(pbr_input.material.flags) {
        let out = main_pass_post_lighting_processing(pbr_input, color);
        let fog = main_pass_post_lighting_processing(pbr_input, vec4(0.0, 0.0, 0.0, color.a)).rgb;
        return vec4(out.rgb - (1.0 - color.a) * fog, out.a);
    }
}
    let out = main_pass_post_lighting_processing(pbr_input, color);
    return vec4(out.rgb, sky_mask(pbr_input.material.flags, out.a));
}
}
