import bevy_pbr::{
    render::{
        pbr_functions::alpha_discard,
        pbr_fragment::pbr_input_from_standard_material,
        forward_io::{VertexOutput, FragmentOutput},
    },
};
import package::p2_render::projector::{cluster_ranges, decal_list, mesh_target, no_pool, pool_at, pool_mirror, project, wet_color, wet_normal, NO_PROJECTORS};
import package::p2_render::dynamic_light::dynamic_light;
@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;
import package::p2_render::modern::{is_modern, is_see_through};
import package::p2_render::sun_shadow::{sun_found, sun_index, world_lookup};
import package::p2_render::surface::{modern_light, modern_surface, pooled_unlit};
import package::p2_render::color::{to_display, to_linear};
import package::p2_render::layer_bindings::{apply_layers, base_tone, combined_base, lit_color, moving_base, post_lighting, with_moves};
import package::p2_render::material_layers::material_layers;
import package::p2_render::glow::tag_glow;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
@if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(in.position, in.visibility_range_dither);
    var plain = in;
@if(VERTEX_COLORS)
    plain.color = vec4(1.0);
    let stored = material_layers(in);
@if(VERTEX_UVS_A) {
    if stored.moving_row != 0u {
        plain.uv = (moving_base(in, stored.moving_row) * vec3(in.uv, 1.0)).xy;
    }
}
    var pbr_input = pbr_input_from_standard_material(plain, is_front);
    if stored.moving_row != 0u {
        pbr_input.material.uv_transform = moving_base(in, stored.moving_row);
    }
    let layers = with_moves(in, stored);
    pbr_input.material.base_color = combined_base(in, pbr_input, layers);
    let ranges = cluster_ranges(pbr_input);
    let decals = decal_list(in, pbr_input, ranges, true);
    var color = pbr_input.material.base_color;
    let texture = color.rgb;
    let tone = base_tone(in, pbr_input, texture);
    var pooled = layers.blend.x == 0.0;
    var mirror = 0.0;
@if(VERTEX_COLORS) {
    if layers.stage_count == 0u {
        color.a *= in.color.a;
    }
    var light = in.color.rgb;
    let normal = normalize(pbr_input.world_normal);
    let sun = sun_index();
    let darken = layers.blend.x != 0.0;
    let glass = is_modern(layers.detail.z) && sun_found(sun) && is_see_through(pbr_input.material.flags);
    pooled = pooled && !glass;
    var pool = no_pool(normal);
    if !darken {
        pool = pool_at(pbr_input, decals, normal, select(mesh_target(in.instance_index), NO_PROJECTORS, glass), tone);
    }
@if(POOL_MIRROR)
    mirror = select(0.0, pool_mirror(pool), pooled);
    if is_modern(layers.detail.z) && sun_found(sun) {
        var glow = vec3(0.0);
@if(GLOW_LIFT)
        glow = vec3(max(tag_glow(in.instance_index), 0.0));
        color = modern_surface(in, pbr_input, sun, normal, layers, color, darken, is_see_through(pbr_input.material.flags), pool, glow, dynamic_light(pbr_input.world_position, normal, ranges));
    } else {
        let dynamic = dynamic_light(pbr_input.world_position, normal, ranges);
        if any(dynamic > vec3(0.0)) {
            let baked = to_display(light) / 2.0;
            light = to_linear(2.0 * min(baked + dynamic, vec3(1.0)));
        }
        color = vec4(lit_color(layers, select(wet_color(color.rgb, pool), color.rgb, darken), light), color.a);
    }
}
@else {
    if pooled {
        let normal = normalize(pbr_input.world_normal);
        let pool = pool_at(pbr_input, decals, normal, mesh_target(in.instance_index), tone);
        color = vec4(wet_color(color.rgb, pool), color.a);
@if(POOL_MIRROR)
        mirror = pool_mirror(pool);
        let sun = sun_index();
        if (pool.wet > 0.0 || any(pool.glow > vec3(0.0))) && is_modern(layers.detail.z) && sun_found(sun) {
            let incoming = modern_light(in, pbr_input, sun, normal, normal, normal, layers.detail.z, layers.blend, layers.blend.x != 0.0, pool, world_lookup());
            color = vec4(pooled_unlit(color.rgb, wet_normal(normal, pool), incoming), color.a);
        }
    }
}
    color = apply_layers(in, color, color.a, pbr_input, layers);
    pbr_input.material.base_color = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, color);
    var out: FragmentOutput;
    out.color = post_lighting(pbr_input, project(pbr_input, decals, texture, pbr_input.material.base_color, mesh_target(in.instance_index), pooled));
@if(POOL_MIRROR)
    out.color.a = 1.0 + mirror;
    return out;
}
