import bevy_pbr::render::{
    pbr_functions::alpha_discard,
    pbr_fragment::pbr_input_from_standard_material,
    forward_io::{VertexOutput, FragmentOutput},
};
import bevy_pbr::render::mesh_view_bindings::view;
import package::p2_render::dynamic_light::dynamic_light;
@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;
import package::p2_render::projector::{actor_target, cluster_ranges, decal_list, pool_mirror, project, splat_pool};
import package::p2_render::color::to_linear;
import package::p2_render::modern::{
    Around, actor_highlight, actor_sun, allows_gloss, direct_occlusion, is_modern, lit_surface, sky_from_ambient, surface_of,
};
import package::p2_render::modern_base::to_eye;
import package::p2_render::sun_shadow::{ROOFED_SKY, SKY_FACING_FADE, SUN_FACING_FADE, ShadowLookup, sun_found, sun_index, world_lookup};
import package::p2_render::lamp_loop::{add_lamp, lamp_shown, no_lamps};
import package::p2_render::lamp_book::{Book, book_of, lamp_brightness};
import package::p2_render::lamp_falloff::spot_cone;
import package::p2_render::screen_reads::screen_header;
import package::p2_render::surface::{add_dynamic, captured_sky, material_screen, material_screen_ao, material_sun_visibility, modern_light, shade_surface};
import package::p2_render::layer_bindings::{apply_layers, combined_base, fogged_light, light_pass_fog, lit_color, post_lighting, projected_base_uv};
import package::p2_render::layer_types::HardwareLight;
import package::p2_render::tone_curve::pbr_neutral;
@if(BINDLESS)
import package::p2_render::layer_bindings::{indices, shading_array};
@else
import package::p2_render::layer_bindings::shading_data;

const SPOT_KIND: u32 = 1u;
const SUN_KIND: u32 = 2u;
const LAMP_KIND: u32 = 3u;
const FILL_KIND: u32 = 4u;
// A spot shades a fixed 45 degree cone, not its own (unverified).
const SPOT_CONE_COS: f32 = 0.70710678;
const OVERLAY_WORLD_LIT: u32 = 2u;
const POKE_SPAN: f32 = 16.0;
const FREE_EYE_MARGIN: f32 = 0.5;

@if(OVERLAY_ACTOR)
fn within_free(position: vec3<f32>, free: f32) -> vec3<f32> {
    let eye = view.world_position.xyz;
    let from_eye = position - eye;
    let distance = max(length(from_eye), 1e-4);
    return eye + from_eye * (max(min(distance, free) - FREE_EYE_MARGIN, 0.0) / distance);
}

// One light at a time from the binding: a `Lighting` passed by value is copied into every pixel's local memory.
fn slot_light(slot: u32, i: u32) -> HardwareLight {
@if(BINDLESS)
    return shading_array[slot].lighting.lights[i];
@else
    return shading_data.lighting.lights[i];
}

// A lamp's light carries the lamp's number plus one in its colour's w, so it follows the lamp's pulse and flicker.
fn lamp_scaled(light: HardwareLight, book: Book) -> HardwareLight {
    if light.kind == SUN_KIND || light.kind == FILL_KIND || light.color.a <= 0.0 {
        return light;
    }
    let brightness = lamp_brightness(book, u32(light.color.a) - 1u);
    var scaled = light;
    scaled.color = vec4(light.color.rgb * select(sqrt(brightness), brightness, light.kind == LAMP_KIND), light.color.a);
    return scaled;
}

@if(OVERLAY_ACTOR)
fn eye_sky(slot: u32, count: u32) -> f32 {
    for (var i = 0u; i < count; i++) {
        let light = slot_light(slot, i);
        if light.kind == SUN_KIND {
            return light.attenuation.x;
        }
    }
    return 1.0;
}

@if(OVERLAY_ACTOR)
fn overlay_surface(color: vec3<f32>, position: vec3<f32>, normal: vec3<f32>, screen: vec3<f32>, screen_index: u32, gloss: bool, slot: u32, ambient: vec3<f32>, count: u32, book: Book) -> vec3<f32> {
    let surface = surface_of(0.0);
    let eye = to_eye(position);
    var around = Around(vec3(0.0), vec3(0.0, 1.0, 0.0), ambient, vec3(0.0), vec3(0.0), vec3(0.0), captured_sky(screen_index, screen_header(screen_index), position, normal, gloss, surface.x));
    var seen = vec3(0.0, 1.0, 1.0);
    var lamps = no_lamps();
    var fill_count = 0.0;
    for (var i = 0u; i < count; i++) {
        let light = lamp_scaled(slot_light(slot, i), book);
        let way = -light.direction;
        if light.kind == SUN_KIND {
            let facing = dot(normal, way);
            around.sun_color = light.color.rgb;
            around.to_sun = way;
            seen = vec3(light.color.a * screen.y * saturate(facing / SUN_FACING_FADE), mix(1.0, light.color.a, saturate(facing / SKY_FACING_FADE)), mix(ROOFED_SKY, 1.0, light.attenuation.x));
        } else if light.kind == FILL_KIND {
            around.sky += light.color.rgb;
            fill_count += 1.0;
            around.fills += sqrt(light.color.rgb) * saturate(dot(normal, way));
        } else if light.kind == LAMP_KIND {
            let to_light = light.position.xyz - position;
            let d2 = dot(to_light, to_light);
            let x2 = d2 / (light.position.w * light.position.w);
            let distance_to = sqrt(max(d2, 1e-4));
            let to_lamp = to_light / distance_to;
            let facing = dot(normal, to_lamp);
            if x2 >= 1.0 || facing <= 0.0 {
                continue;
            }
            var cone = 1.0;
            if light.attenuation.y > 0.5 {
                cone = spot_cone((dot(light.direction, -to_lamp) - light.attenuation.x) / max(1.0 - light.attenuation.x, 1e-4));
            }
            let a = saturate(surface.x * surface.x + light.attenuation.z / (2.0 * distance_to));
            add_lamp(&lamps, lamp_shown(light.color.rgb, x2, cone), light.color.rgb, x2, cone, saturate(facing / SUN_FACING_FADE), facing, to_lamp, normal, eye, gloss, a);
        }
    }
    around.sky /= max(fill_count, 1.0);
    if fill_count == 0.0 && any(around.sun_color > vec3(0.0)) {
        sky_from_ambient(&around, normal);
    }
    return lit_surface(color, position, normal, seen, screen.x, screen.z, gloss, lamps, surface, around);
}

fn light_at(light: HardwareLight, position: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let kind = light.kind;
    if kind >= LAMP_KIND {
        return vec3(0.0);
    }
    if kind == SUN_KIND {
        return light.color.rgb * max(dot(normal, -light.direction), 0.0);
    }
    let to_light = light.position.xyz - position;
    let distance = length(to_light);
    if distance > light.position.w || distance < 1e-6 {
        return vec3(0.0);
    }
    let l = to_light / distance;
    if kind == SPOT_KIND && -dot(l, light.direction) <= SPOT_CONE_COS {
        return vec3(0.0);
    }
    let falloff = max(light.attenuation.x + light.attenuation.y * distance, 1e-6);
    return light.color.rgb * max(dot(normal, l), 0.0) / falloff;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
@if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(in.position, in.visibility_range_dither);
@if(BINDLESS)
    let slot = indices(in).data;
@else
    let slot = 0u;
@if(BINDLESS)
    let shading = &shading_array[slot];
@else
    let shading = &shading_data;
    var plain = in;
@if(VERTEX_UVS_A)
    plain.uv = projected_base_uv(mat2x4((*shading).layers.base_u, (*shading).layers.base_v), in.uv);
    var pbr_input = pbr_input_from_standard_material(plain, is_front);
    pbr_input.material.base_color = combined_base(in, pbr_input, (*shading).layers);
    let base_alpha = pbr_input.material.base_color.a;
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );
    let lighting = &(*shading).lighting;
    let book = book_of(in);
    let normal = normalize(in.world_normal);
    let count = min((*lighting).count, 8u);
    let base = pbr_input.material.base_color;
    let flag = (*shading).layers.detail.z;
    let modern = is_modern(flag);
    let ranges = cluster_ranges(pbr_input);
    let decals = decal_list(in, pbr_input, ranges, true);
    var out: FragmentOutput;
    var lit = vec3(0.0);
@if(OVERLAY_ACTOR)
    let overlay = (*shading).overlay != 0u;
@else
    let overlay = false;
@if(OVERLAY_ACTOR)
    let world_lit = (*shading).overlay == OVERLAY_WORLD_LIT;
@else
    let world_lit = false;
    let sun_id = sun_index();
    let sun_on = sun_found(sun_id);
    var pooled = false;
    var mirror = 0.0;
    var light_fog = vec3(0.0);
    if modern && (sun_on || overlay) {
        let darken = (*shading).layers.blend.x != 0.0;
        let dynamic = dynamic_light(in.world_position, normal, ranges);
@if(OVERLAY_ACTOR)
        var eye_share = 1.0;
        if sun_on && (!overlay || world_lit) {
            pooled = !darken;
            let wounds = splat_pool(pbr_input, decals, normal, actor_target(in.instance_index));
@if(POOL_MIRROR && !OVERLAY_ACTOR)
            mirror = select(0.0, pool_mirror(wounds), pooled);
            var lit_input = pbr_input;
@if(OVERLAY_ACTOR)
            eye_share = 0.0;
            var lookup = world_lookup();
@if(OVERLAY_ACTOR)
            if world_lit {
                lit_input.world_position = vec4(within_free(in.world_position.xyz, (*shading).free), 1.0);
                eye_share = saturate(((*shading).reach - (*shading).free) / POKE_SPAN);
                lookup = ShadowLookup(0.0, eye_sky(slot, count), floor(in.position.xy));
            }
            var incoming = modern_light(in, lit_input, sun_id, normal, normal, normal, flag, (*shading).layers.blend, darken, wounds, lookup);
            incoming.glow = vec3((*shading).glow);
            lit = shade_surface(incoming, (*shading).layers, base, normal, darken, false, dynamic).rgb;
        }
@if(OVERLAY_ACTOR)
        if eye_share > 0.0 {
            let gloss = allows_gloss(flag) && !darken;
            let surface = overlay_surface(select(base.rgb, vec3(1.0), darken), in.world_position.xyz, normal, material_screen_ao(in, pbr_input.frag_coord.xy), material_screen(in), gloss, slot, (*lighting).ambient, count, book);
            lit = mix(lit, add_dynamic((*shading).layers, surface, base.rgb, darken, dynamic), eye_share);
        }
    } else {
        var light = (*lighting).ambient;
        var shine = vec3(0.0);
        let glossy = allows_gloss(flag);
        var eye = vec3(0.0);
        if glossy {
            eye = to_eye(in.world_position.xyz);
        }
        var sun = 1.0;
        var direct_ao = 1.0;
        if modern {
            let screen = material_screen_ao(in, pbr_input.frag_coord.xy);
            light *= screen.x;
            direct_ao = direct_occlusion(screen.x);
            sun = material_sun_visibility(in, sun_id, in.world_position, normal, pbr_input.frag_coord.xy) * screen.y;
        }
        for (var i = 0u; i < count; i++) {
            var one = light_at(lamp_scaled((*lighting).lights[i], book), in.world_position.xyz, normal);
            let kind = (*lighting).lights[i].kind;
            if kind == SUN_KIND {
                one *= actor_sun(sun, dot(normal, -(*lighting).lights[i].direction));
            }
            light += one * select(direct_ao, 1.0, kind == SUN_KIND);
            if glossy && any(one > vec3(0.0)) {
                var to_light = -(*lighting).lights[i].direction;
                if kind != SUN_KIND {
                    to_light = normalize((*lighting).lights[i].position.xyz - in.world_position.xyz);
                }
                shine += actor_highlight(one, normal, to_light, eye);
            }
        }
        light += dynamic_light(in.world_position, normal, ranges);
        var factor = to_linear(2.0 * clamp(light, vec3(0.0), vec3(1.0)));
        if (*shading).layers.static_light_1x != 0u {
            factor = fogged_light(pbr_input, to_linear(clamp(light, vec3(0.0), vec3(1.0))));
            light_fog = light_pass_fog(pbr_input, factor);
        }
        lit = base.rgb * factor + 2.0 * shine;
        if (*shading).layers.blend.x != 0.0 {
            lit = lit_color((*shading).layers, base.rgb, factor);
        }
    }
    let layered = apply_layers(in, vec4(lit, base.a), base_alpha, pbr_input, (*shading).layers);
    out.color = post_lighting(pbr_input, project(pbr_input, decals, base.rgb, layered, actor_target(in.instance_index), pooled));
    out.color = vec4(out.color.rgb - light_fog, out.color.a);
@if(POOL_MIRROR && !OVERLAY_ACTOR) {
    out.color.a = 1.0 + mirror;
}
    // The overlay camera draws after the frame's tone pass, so its actors apply the curve here.
@if(OVERLAY_ACTOR)
    if modern && overlay {
        out.color = vec4(pbr_neutral(out.color.rgb), out.color.a);
    }
    return out;
}
