import bevy_pbr::{
    render::{
        pbr_functions::alpha_discard,
        pbr_fragment::pbr_input_from_standard_material,
        forward_io::{VertexOutput, FragmentOutput},
    },
};
import package::p2_render::decal_walk::{cluster_ranges, decal_list, mesh_target, NO_PROJECTORS};
import package::p2_render::liquid_pool::{no_pool, pool_at, pool_mirror, wet_color, POOL_BASE_TONE};
import package::p2_render::projector::project;
import package::p2_render::dynamic_light::dynamic_light;
@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;
import package::p2_render::modern::{allows_relief, is_modern, is_see_through};
import package::p2_render::sun_shadow::{sun_found, sun_index};
import package::p2_render::shadow_common::world_lookup;
import package::p2_render::surface::{modern_light, modern_surface, pooled_unlit};
import package::p2_render::color::{to_display, to_linear};
import package::p2_render::layer_bindings::{apply_layers_uv, base_vertex_alpha, clear_texel, clip_sky_near, combined_base, decoration_alpha, divides, fogged_light, light_pass_fog, lit_color, moved_base_uv, moved_rows, moving_base, moving_glow, post_lighting, test_blend_alpha, transformed_uv, MOVING_BASE};
import package::p2_render::layer_types::{LIGHT_1X, LIGHT_UNLIT};
import package::p2_render::material_layers::material_layers;
import package::p2_render::glow::tag_glow;
import package::p2_render::modern_flag::modern_flag;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
@if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(in.position, in.visibility_range_dither);
    var plain = in;
@if(VERTEX_COLORS)
    plain.color = vec4(1.0);
    let layers = material_layers(in);
    let base_rows = moved_rows(in, layers.moving_row, MOVING_BASE, layers.base_u, layers.base_v);
    let moved = layers.moving_row != 0u && !divides(base_rows);
@if(VERTEX_UVS_A)
    plain.uv = moved_base_uv(base_rows, moved, in.uv);
    var pbr_input = pbr_input_from_standard_material(plain, is_front);
    if moved {
        pbr_input.material.uv_transform = moving_base(base_rows);
    }
    let base_uv = transformed_uv(in, pbr_input);
    pbr_input.material.base_color = combined_base(in, pbr_input, layers);
    var color = pbr_input.material.base_color;
    let texture = color.rgb;
    var pooled = layers.blend.x == 0.0;
    var mirror = 0.0;
    var light_fog = vec3(0.0);
@if(VERTEX_COLORS && !COMBINER_STAGES)
    color.a *= base_vertex_alpha(in.color.a, layers.flags);
    let mask_alpha = select(color.a, pbr_input.material.base_color.a, moving_glow(in) || layers.detail.z == 3.0);
    color.a *= decoration_alpha(in, layers.decoration);
    test_blend_alpha(layers.blend_cutoff, color.a);
@if(MAY_DISCARD && !DEBUG_VIEWS)
    _ = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, color);
@if((P2_SEE_THROUGH || BLEND_PREMULTIPLIED_ALPHA) && !DEBUG_VIEWS) {
    if clear_texel(in, pbr_input.material.flags, color, layers.blend.y) {
@if(P2_BLEND_WRITES_DEPTH) {
        clip_sky_near(pbr_input.world_position.xyz);
        return FragmentOutput(vec4(0.0));
}
@else {
        discard;
}
    }
}
    let ranges = cluster_ranges(pbr_input);
    let decals = decal_list(in, pbr_input, ranges, true);
    let flag = modern_flag(in);
@if(VERTEX_COLORS) {
    var light = in.color.rgb;
    let normal = normalize(pbr_input.world_normal);
    let sun = sun_index();
    let darken = layers.blend.x != 0.0;
    let unlit = (layers.flags & LIGHT_UNLIT) != 0u;
    let modern = !unlit && is_modern(flag) && sun_found(sun);
    let glass = modern && is_see_through(pbr_input.material.flags);
    pooled = pooled && !glass;
    var pool = no_pool(normal);
    if !darken {
        pool = pool_at(pbr_input, decals, normal, select(mesh_target(in.instance_index), NO_PROJECTORS, glass), POOL_BASE_TONE, base_uv, in.instance_index);
    }
@if(POOL_MIRROR)
    mirror = select(0.0, pool_mirror(pool), pooled);
    let wet = wet_color(color.rgb, pool);
    if unlit {
        color = vec4(wet, color.a);
    } else if modern {
        var glow = vec3(0.0);
@if(GLOW_LIFT)
        glow = vec3(max(tag_glow(in.instance_index), 0.0));
        color = modern_surface(in, pbr_input, sun, normal, layers, color, wet, darken, is_see_through(pbr_input.material.flags), pool, glow, dynamic_light(pbr_input.world_position, normal, ranges), base_uv);
    } else {
        let dynamic = dynamic_light(pbr_input.world_position, normal, ranges);
        if any(dynamic > vec3(0.0)) {
            let baked = to_display(light) / 2.0;
            light = to_linear(2.0 * min(baked + dynamic, vec3(1.0)));
        }
        if (layers.flags & LIGHT_1X) != 0u {
            light = fogged_light(pbr_input, to_linear(to_display(light) / 2.0));
            light_fog = light_pass_fog(pbr_input, light);
        }
        color = vec4(lit_color(layers, select(wet, color.rgb, darken), light), color.a);
    }
}
@else {
    if pooled {
        let normal = normalize(pbr_input.world_normal);
        let pool = pool_at(pbr_input, decals, normal, mesh_target(in.instance_index), POOL_BASE_TONE, base_uv, in.instance_index);
        color = vec4(wet_color(color.rgb, pool), color.a);
@if(POOL_MIRROR)
        mirror = pool_mirror(pool);
        let sun = sun_index();
        if (pool.wet > 0.0 || any(pool.glow > vec3(0.0))) && is_modern(flag) && sun_found(sun) {
            let incoming = modern_light(in, pbr_input, sun, normal, normal, normal, flag, layers.blend, layers.blend.x != 0.0, pool, world_lookup());
            color = vec4(pooled_unlit(color.rgb, incoming), color.a);
        }
    }
}
    color = apply_layers_uv(in, color, mask_alpha, pbr_input, layers, base_uv);
    pbr_input.material.base_color = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, color);
    var out: FragmentOutput;
    out.color = post_lighting(pbr_input, project(pbr_input, decals, texture, pbr_input.material.base_color, mesh_target(in.instance_index), pooled, allows_relief(flag)));
    out.color = vec4(out.color.rgb - light_fog, out.color.a);
@if(POOL_MIRROR)
    out.color.a = 1.0 + mirror;
    return out;
}
