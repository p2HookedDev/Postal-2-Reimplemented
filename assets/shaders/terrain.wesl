import bevy_pbr::{
    render::{
        pbr_fragment::pbr_input_from_standard_material,
        forward_io::{VertexOutput, FragmentOutput},
        mesh_view_bindings::view,
    },
};
import package::p2_render::projector::{cluster_ranges, decal_list, pool_at, pool_mirror, project, wet_color, wet_normal, POOL_EVEN_TONE, TARGET_TERRAIN};
import package::p2_render::dynamic_light::dynamic_light;
import package::p2_render::layer_bindings::post_lighting;
import package::p2_render::modern::with_light;
import package::p2_render::modern_base::{LUMINANCE, MODERN_ON, NO_RELIEF};
import package::p2_render::relief::{RELIEF_SKEW_FROM, relief_from, relief_shows, relief_skew};
import package::p2_render::sun_shadow::{sun_found, sun_index};
import package::p2_render::shadow_common::world_lookup;
import package::p2_render::surface::{debug_shade, modern_light, pooled_surface_lit, retail_lit, shine_gain};
import package::p2_render::sky_view::sky_true_position;
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};
@if(BINDLESS)
import bevy_pbr::render::mesh_bindings::mesh;
@if(BINDLESS)
import package::p2_render::material_tables::terrain_indices;

const MAX_LAYERS: u32 = 8u;

struct TerrainParams {
    u: array<vec4<f32>, MAX_LAYERS>,
    v: array<vec4<f32>, MAX_LAYERS>,
    count: vec4<u32>,
    sky_eye: vec4<f32>,
    sky_turn: array<vec4<f32>, 3>,
}

@if(BINDLESS) {
@group(3) @binding(133) var<storage> params_array: array<TerrainParams>;
}
@else {
@group(3) @binding(100) var<uniform> params_data: TerrainParams;
@group(3) @binding(101) var texture_0: texture_2d<f32>;
@group(3) @binding(102) var texture_0_sampler: sampler;
@group(3) @binding(103) var texture_1: texture_2d<f32>;
@group(3) @binding(104) var texture_1_sampler: sampler;
@group(3) @binding(105) var texture_2: texture_2d<f32>;
@group(3) @binding(106) var texture_2_sampler: sampler;
@group(3) @binding(107) var texture_3: texture_2d<f32>;
@group(3) @binding(108) var texture_3_sampler: sampler;
@group(3) @binding(109) var texture_4: texture_2d<f32>;
@group(3) @binding(110) var texture_4_sampler: sampler;
@group(3) @binding(111) var texture_5: texture_2d<f32>;
@group(3) @binding(112) var texture_5_sampler: sampler;
@group(3) @binding(113) var texture_6: texture_2d<f32>;
@group(3) @binding(114) var texture_6_sampler: sampler;
@group(3) @binding(115) var texture_7: texture_2d<f32>;
@group(3) @binding(116) var texture_7_sampler: sampler;
@group(3) @binding(119) var alpha_map_1: texture_2d<f32>;
@group(3) @binding(120) var alpha_map_1_sampler: sampler;
@group(3) @binding(121) var alpha_map_2: texture_2d<f32>;
@group(3) @binding(122) var alpha_map_2_sampler: sampler;
@group(3) @binding(123) var alpha_map_3: texture_2d<f32>;
@group(3) @binding(124) var alpha_map_3_sampler: sampler;
@group(3) @binding(125) var alpha_map_4: texture_2d<f32>;
@group(3) @binding(126) var alpha_map_4_sampler: sampler;
@group(3) @binding(127) var alpha_map_5: texture_2d<f32>;
@group(3) @binding(128) var alpha_map_5_sampler: sampler;
@group(3) @binding(129) var alpha_map_6: texture_2d<f32>;
@group(3) @binding(130) var alpha_map_6_sampler: sampler;
@group(3) @binding(131) var alpha_map_7: texture_2d<f32>;
@group(3) @binding(132) var alpha_map_7_sampler: sampler;
}

@if(BINDLESS)
fn material_slot(in: VertexOutput) -> u32 {
    return mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
}

@if(BINDLESS)
fn params(in: VertexOutput) -> TerrainParams {
    return params_array[terrain_indices[material_slot(in)][0]];
}
@if(!BINDLESS)
fn params(in: VertexOutput) -> TerrainParams {
    return params_data;
}

// Rows come from the binding: indexing a `TerrainParams` value copies it into every pixel's local memory.
@if(BINDLESS)
fn layer_rows(in: VertexOutput, k: u32) -> mat2x4<f32> {
    let at = terrain_indices[material_slot(in)][0];
    return mat2x4(params_array[at].u[k], params_array[at].v[k]);
}
@if(!BINDLESS)
fn layer_rows(in: VertexOutput, k: u32) -> mat2x4<f32> {
    return mat2x4(params_data.u[k], params_data.v[k]);
}

@if(BINDLESS)
fn layer_texture(in: VertexOutput, k: u32, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> vec4<f32> {
    let s = material_slot(in);
    return textureSampleGrad(
        bindless_textures_2d[terrain_indices[s][1u + 2u * k]],
        bindless_samplers_filtering[terrain_indices[s][2u + 2u * k]],
        uv, gx, gy
    );
}
@if(BINDLESS)
fn layer_size(in: VertexOutput, k: u32) -> vec2<f32> {
    return vec2<f32>(textureDimensions(bindless_textures_2d[terrain_indices[material_slot(in)][1u + 2u * k]], 0));
}
@if(BINDLESS)
fn layer_alpha(in: VertexOutput, k: u32, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> f32 {
    let s = material_slot(in);
    return textureSampleGrad(
        bindless_textures_2d[terrain_indices[s][17u + 2u * k]],
        bindless_samplers_filtering[terrain_indices[s][18u + 2u * k]],
        uv, gx, gy
    ).r;
}
@if(!BINDLESS)
fn layer_texture(in: VertexOutput, k: u32, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> vec4<f32> {
    var texel: vec4<f32>;
    switch k {
        case 0u: { texel = textureSampleGrad(texture_0, texture_0_sampler, uv, gx, gy); }
        case 1u: { texel = textureSampleGrad(texture_1, texture_1_sampler, uv, gx, gy); }
        case 2u: { texel = textureSampleGrad(texture_2, texture_2_sampler, uv, gx, gy); }
        case 3u: { texel = textureSampleGrad(texture_3, texture_3_sampler, uv, gx, gy); }
        case 4u: { texel = textureSampleGrad(texture_4, texture_4_sampler, uv, gx, gy); }
        case 5u: { texel = textureSampleGrad(texture_5, texture_5_sampler, uv, gx, gy); }
        case 6u: { texel = textureSampleGrad(texture_6, texture_6_sampler, uv, gx, gy); }
        default: { texel = textureSampleGrad(texture_7, texture_7_sampler, uv, gx, gy); }
    }
    return texel;
}
@if(!BINDLESS)
fn layer_size(in: VertexOutput, k: u32) -> vec2<f32> {
    var size: vec2<u32>;
    switch k {
        case 0u: { size = textureDimensions(texture_0, 0); }
        case 1u: { size = textureDimensions(texture_1, 0); }
        case 2u: { size = textureDimensions(texture_2, 0); }
        case 3u: { size = textureDimensions(texture_3, 0); }
        case 4u: { size = textureDimensions(texture_4, 0); }
        case 5u: { size = textureDimensions(texture_5, 0); }
        case 6u: { size = textureDimensions(texture_6, 0); }
        default: { size = textureDimensions(texture_7, 0); }
    }
    return vec2<f32>(size);
}
@if(!BINDLESS)
fn layer_alpha(in: VertexOutput, k: u32, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> f32 {
    var texel: vec4<f32>;
    switch k {
        case 1u: { texel = textureSampleGrad(alpha_map_1, alpha_map_1_sampler, uv, gx, gy); }
        case 2u: { texel = textureSampleGrad(alpha_map_2, alpha_map_2_sampler, uv, gx, gy); }
        case 3u: { texel = textureSampleGrad(alpha_map_3, alpha_map_3_sampler, uv, gx, gy); }
        case 4u: { texel = textureSampleGrad(alpha_map_4, alpha_map_4_sampler, uv, gx, gy); }
        case 5u: { texel = textureSampleGrad(alpha_map_5, alpha_map_5_sampler, uv, gx, gy); }
        case 6u: { texel = textureSampleGrad(alpha_map_6, alpha_map_6_sampler, uv, gx, gy); }
        default: { texel = textureSampleGrad(alpha_map_7, alpha_map_7_sampler, uv, gx, gy); }
    }
    return texel.r;
}

// Modern: a layer is also projected from the two level sides and blended by the normal, so steep ground keeps the
// texture's proportions instead of stretching it down the slope. Ground up to about 30 degrees takes the top alone.
const SIDE_SHARPNESS: f32 = 8.0;
const TOP_ONLY: f32 = 0.98;
const SIDE_LEAST: f32 = 0.01;

fn with_sides(in: VertexOutput, k: u32, rows: mat2x4<f32>, top: vec4<f32>, position: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, normal: vec3<f32>, mip_scale: f32) -> vec4<f32> {
    let u = rows[0];
    let v = rows[1];
    let up = normalize(cross(u.xyz, v.xyz));
    let across = normalize(u.xyz - up * dot(u.xyz, up));
    let along = cross(up, across);
    let facing = pow(abs(vec3(dot(normal, up), dot(normal, across), dot(normal, along))), vec3(SIDE_SHARPNESS));
    let weights = facing / max(facing.x + facing.y + facing.z, 1e-6);
    if weights.x >= TOP_ONLY {
        return top;
    }
    let down = -up * length(v.xyz);
    var texel = top * weights.x;
    for (var side = 0u; side < 2u; side++) {
        let weight = select(weights.z, weights.y, side == 0u);
        let axis = select(across, along, side == 0u) * length(u.xyz);
        var seen = top;
        if weight > SIDE_LEAST {
            let uv = vec2(dot(axis, position) + u.w, dot(down, position) + v.w);
            seen = layer_texture(in, k, uv, vec2(dot(axis, dx), dot(down, dx)) * mip_scale, vec2(dot(axis, dy), dot(down, dy)) * mip_scale);
        }
        texel += seen * weight;
    }
    return texel;
}

@fragment
fn fragment(vertex_output: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var input = vertex_output;
    var light = vec3(0.5);
    @if(VERTEX_COLORS) {
        light = input.color.rgb;
        input.color = vec4(1.0);
    }
    var pbr_input = pbr_input_from_standard_material(input, is_front);

    let terrain = params(vertex_output);
@if(SKY_VIEW)
    let position = sky_true_position(vertex_output.world_position.xyz, view.world_position, terrain.sky_eye.xyz, mat3x3(terrain.sky_turn[0].xyz, terrain.sky_turn[1].xyz, terrain.sky_turn[2].xyz));
@else
    let position = vertex_output.world_position.xyz;
    let position_dx = dpdx(position);
    let position_dy = dpdy(position);
    let alpha_uv = vertex_output.uv_b;
    let mip_scale = exp2(view.mip_bias);
    let alpha_dx = dpdx(alpha_uv) * mip_scale;
    let alpha_dy = dpdy(alpha_uv) * mip_scale;

    let count = min(terrain.count.x, MAX_LAYERS);
    let sun = sun_index();
@if(RETAIL_LIGHT)
    let modern_on = false;
@else
    let modern_on = (terrain.count.y & MODERN_ON) != 0u;
    let modern = modern_on && sun_found(sun);
    let normal = normalize(pbr_input.world_normal);
    let ranges = cluster_ranges(pbr_input);
    let decals = decal_list(vertex_output, pbr_input, ranges, true);
    let pool = pool_at(pbr_input, decals, normal, TARGET_TERRAIN, POOL_EVEN_TONE, vec2(0.0), vertex_output.instance_index);
@if(POOL_MIRROR)
    let mirror = pool_mirror(pool);
    var dynamic = vec3(0.0);
    // Modern mode leaves dynamic light out of the vertex colours, so the sunless (and sky view) path adds it here.
@if(!RETAIL_LIGHT)
    if modern_on {
        dynamic = dynamic_light(vertex_output.world_position, normal, ranges);
    }
    let vertex_light = select(light, min(light + dynamic, vec3(1.0)), any(dynamic > vec3(0.0)));
    var color = vec3(0.0);
    var texture = vec3(0.0);
    // Modern: the layers' surface is blended first and lit once, adapted from NVForever's terrain.wesl.
    var surface_color = vec3(0.0);
    var surface_normal = vec3(0.0);
    // Blended top-down, each layer weighted by the share left uncovered; layers under an opaque one go unsampled.
    var uncovered = 1.0;
@if(!RETAIL_LIGHT)
    let relief_on = modern && (terrain.count.y & NO_RELIEF) == 0u;
    for (var i = 0u; i < count; i += 1u) {
        let k = select(i, count - 1u - i, modern);
        let rows = layer_rows(vertex_output, k);
@if(!RETAIL_LIGHT)
        var size = vec2(0.0);
@if(!RETAIL_LIGHT)
        if relief_on {
            size = layer_size(vertex_output, k);
        }
        var alpha = 1.0;
        if k > 0u {
            alpha = layer_alpha(vertex_output, k, alpha_uv, alpha_dx, alpha_dy);
            if alpha <= 0.0 {
                continue;
            }
        }
        let u = rows[0];
        let v = rows[1];
        let uv = vec2(dot(u.xyz, position) + u.w, dot(v.xyz, position) + v.w);
        let gx = vec2(dot(u.xyz, position_dx), dot(v.xyz, position_dx));
        let gy = vec2(dot(u.xyz, position_dy), dot(v.xyz, position_dy));
        var texel = layer_texture(vertex_output, k, uv, gx * mip_scale, gy * mip_scale);
@if(!RETAIL_LIGHT)
        if modern {
            texel = with_sides(vertex_output, k, rows, texel, position, position_dx, position_dy, normal, mip_scale);
        }
        var bumped = normal;
@if(!RETAIL_LIGHT)
        if relief_on {
            if relief_shows(position, gx, gy, size) {
                let skew = relief_skew(gx, gy);
                if skew <= RELIEF_SKEW_FROM {
                    bumped = normalize(normal);
                } else {
                    let step = max(1.0 / size, max(abs(gx), abs(gy)));
                    let l = dot(layer_texture(vertex_output, k, uv - vec2(step.x, 0.0), gx * mip_scale, gy * mip_scale).rgb, LUMINANCE);
                    let r = dot(layer_texture(vertex_output, k, uv + vec2(step.x, 0.0), gx * mip_scale, gy * mip_scale).rgb, LUMINANCE);
                    let t = dot(layer_texture(vertex_output, k, uv - vec2(0.0, step.y), gx * mip_scale, gy * mip_scale).rgb, LUMINANCE);
                    let b = dot(layer_texture(vertex_output, k, uv + vec2(0.0, step.y), gx * mip_scale, gy * mip_scale).rgb, LUMINANCE);
                    bumped = relief_from(normal, position, position_dx, position_dy, gx, gy, size, skew, vec2(r - l, b - t) / 2.0);
                }
            }
        }
        alpha *= select(1.0, texel.a, k > 0u);
        if alpha <= 0.0 {
            continue;
        }
        pbr_input.material.base_color = vec4(texel.rgb, 1.0);
        let wet = wet_color(texel.rgb, pool);
        if modern {
            let weight = alpha * uncovered;
            surface_color += wet * weight;
            surface_normal += bumped * weight;
            texture += texel.rgb * weight;
            uncovered -= weight;
            if uncovered <= 0.0 {
                break;
            }
        } else {
            color = mix(color, retail_lit(wet, vertex_light), alpha);
            texture = mix(texture, pbr_input.material.base_color.rgb, alpha);
        }
    }
@if(!RETAIL_LIGHT)
    if modern {
        let lit_normal = wet_normal(normalize(surface_normal), pool);
        let gain = shine_gain(pool, position, lit_normal);
        let flat = normalize(cross(position_dx, position_dy));
        let incoming = modern_light(vertex_output, pbr_input, sun, normal, normal, select(flat, -flat, dot(flat, normal) < 0.0), f32(terrain.count.y), vec4(0.0), false, pool, world_lookup());
@if(DEBUG_VIEWS) {
        if incoming.view != 0u {
            color = debug_shade(incoming, vec4(surface_color, 1.0), lit_normal, dynamic).rgb;
        } else {
            color = with_light(pooled_surface_lit(surface_color, position, lit_normal, incoming, gain), surface_color, dynamic);
        }
}
@else {
        color = with_light(pooled_surface_lit(surface_color, position, lit_normal, incoming, gain), surface_color, dynamic);
}
    }
    let projected = project(pbr_input, decals, texture, vec4(color, 1.0), TARGET_TERRAIN, true);
    pbr_input.material.base_color = projected;

    var out: FragmentOutput;
    out.color = post_lighting(pbr_input, projected);
@if(POOL_MIRROR)
    out.color.a = 1.0 + mirror;
    return out;
}
