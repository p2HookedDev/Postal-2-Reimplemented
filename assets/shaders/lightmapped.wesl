import bevy_pbr::{
    render::{
        pbr_functions::alpha_discard,
        pbr_fragment::pbr_input_from_standard_material,
        forward_io::{VertexOutput, FragmentOutput},
        pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
        mesh_view_bindings::{view, clustered_lights},
        clustered_forward as clustering,
    },
};
import package::p2_render::decal_walk::{cluster_ranges, decal_list, NO_PROJECTORS, TARGET_BSP};
import package::p2_render::liquid_pool::{no_pool, pool_at, pool_mirror, wet_color, POOL_BASE_TONE};
import package::p2_render::projector::project;
import package::p2_render::dynamic_light::{LE_NONE, LE_NON_INCIDENCE};
import package::p2_render::layer_bindings::{apply_layers_uv, clear_texel, clip_sky_near, combined_base, divides, lit_color, moved_base_uv, moved_rows, moving_base, moving_glow, post_lighting, stored_inverse, test_blend_alpha, transformed_uv, MOVING_BASE};
import package::p2_render::layer_types::LIGHT_UNLIT;
import package::p2_render::material_layers::material_layers;
import package::p2_render::color::{to_display, to_linear};
import package::p2_render::modern::{allows_relief, is_modern, is_see_through, with_light};
import package::p2_render::sun_shadow::{sun_found, sun_index};
import package::p2_render::surface::modern_surface;
import package::p2_render::modern_flag::modern_flag;
@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

// Retail's 64-texel attenuation texture maps the light's circle to 32 texels, zero at 30.5 from its centre.
const ATTENUATION_SCALE: f32 = 32.0 / 30.5;

fn light_pass(light_id: u32, position: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let light = clustered_lights.data[light_id];
    let effect = u32(light.shadow_depth_bias + 0.5);
    if effect != LE_NONE && effect != LE_NON_INCIDENCE {
        return vec3(0.0);
    }
    let radius = light.range;
    let to_point = position - light.position_radius.xyz;
    let h = dot(to_point, normal);
    if abs(h) >= radius {
        return vec3(0.0);
    }
    let color = min(light.color_inverse_square_range.rgb * sqrt(1.0 - abs(h) / radius), vec3(1.0));
    let circle = sqrt(radius * radius - h * h);
    let rho = length(to_point - h * normal);
    return color * max(1.0 - ATTENUATION_SCALE * rho / circle, 0.0);
}

@fragment
fn fragment(vertex_output: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
@if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(vertex_output.position, vertex_output.visibility_range_dither);
    var plain = vertex_output;
@if(VERTEX_COLORS)
    plain.color = vec4(1.0);
    let layers = material_layers(plain);
    let base_rows = moved_rows(plain, layers.moving_row, MOVING_BASE, layers.base_u, layers.base_v);
    let moved = layers.moving_row != 0u && !divides(base_rows);
    var projected = plain;
@if(VERTEX_UVS_A)
    projected.uv = moved_base_uv(base_rows, moved, plain.uv);
    var pbr_input = pbr_input_from_standard_material(projected, is_front);
    if moved {
        pbr_input.material.uv_transform = moving_base(base_rows);
    }
    let base_uv = transformed_uv(plain, pbr_input);
    pbr_input.material.base_color = combined_base(vertex_output, pbr_input, layers);
    let base_alpha = pbr_input.material.base_color.a;
    test_blend_alpha(layers.blend_cutoff, base_alpha);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );
    if (layers.flags & LIGHT_UNLIT) != 0u {
        pbr_input.material.flags |= STANDARD_MATERIAL_FLAGS_UNLIT_BIT;
    }
    let ranges = cluster_ranges(pbr_input);
    let decals = decal_list(plain, pbr_input, ranges, true);

    var out: FragmentOutput;
    let color = pbr_input.material.base_color;
@if((P2_SEE_THROUGH || BLEND_PREMULTIPLIED_ALPHA) && !DEBUG_VIEWS) {
    if clear_texel(plain, pbr_input.material.flags, color, layers.blend.y) {
@if(P2_BLEND_WRITES_DEPTH) {
        clip_sky_near(pbr_input.world_position.xyz);
        return FragmentOutput(vec4(0.0));
}
@else {
        discard;
}
    }
}
    let normal = normalize(pbr_input.world_normal);
    let unlit = (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u;
    let sun = sun_index();
    let flag = modern_flag(vertex_output);
    let modern = !unlit && is_modern(flag) && sun_found(sun);
    let darken = layers.blend.x != 0.0;
    let glass = modern && is_see_through(pbr_input.material.flags);
    let pooled = !darken && !glass;
    var pool = no_pool(normal);
    if !darken {
        pool = pool_at(pbr_input, decals, normal, select(TARGET_BSP, NO_PROJECTORS, glass), POOL_BASE_TONE, base_uv, plain.instance_index);
    }
    let wet = wet_color(color.rgb, pool);
@if(POOL_MIRROR)
    let mirror = select(0.0, pool_mirror(pool), pooled);
    var surface: vec3<f32>;
    var alpha = color.a;
    if modern {
        let shaded = modern_surface(vertex_output, pbr_input, sun, normal, layers, color, wet, darken, is_see_through(pbr_input.material.flags), pool, vec3(0.0), vec3(0.0), base_uv);
        surface = shaded.rgb;
        alpha = shaded.a;
    } else {
        let light = select(view.exposure * pbr_input.lightmap_light, vec3(1.0), unlit);
        surface = lit_color(layers, select(wet, color.rgb, darken), light);
    }
    let layered = apply_layers_uv(plain, vec4(surface, alpha), base_alpha, pbr_input, layers, base_uv);
    var lit = layered.rgb;

    var passes = vec3(0.0);
    if !unlit {
        for (var i = ranges.first_point_light_index_offset; i < ranges.first_spot_light_index_offset; i++) {
            passes += light_pass(clustering::get_clusterable_object_id(i), pbr_input.world_position.xyz, normal);
        }
    }
    if any(passes > vec3(0.0)) {
        if moving_glow(plain) {
            passes *= 1.0 - base_alpha;
        } else if layers.detail.z == 3.0 {
            passes *= alpha * (1.0 - base_alpha * base_alpha);
        }
        let shown = select(color.rgb, wet, pooled);
        let texture = to_display(shown);
        if stored_inverse(layers) {
            lit = to_linear(max(to_display(lit) - (1.0 - texture) * passes, vec3(0.0)));
        } else if modern {
            lit = with_light(lit, shown, passes);
        } else {
            lit = to_linear(min(to_display(lit) + texture * passes, vec3(1.0)));
        }
    }
    out.color = post_lighting(pbr_input, project(pbr_input, decals, color.rgb, vec4(lit, layered.a), TARGET_BSP, pooled, allows_relief(flag)));
@if(POOL_MIRROR)
    out.color.a = 1.0 + mirror;
    return out;
}
