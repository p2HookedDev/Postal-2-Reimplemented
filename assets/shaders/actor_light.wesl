import bevy_pbr::render::{
    pbr_functions::alpha_discard,
    pbr_fragment::pbr_input_from_standard_material,
    forward_io::{VertexOutput, FragmentOutput},
};
import bevy_pbr::render::mesh_view_bindings::view;
import package::p2_render::dynamic_light::dynamic_light;
@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;
import package::p2_render::decal_walk::{actor_target, cluster_ranges, decal_list};
import package::p2_render::liquid_pool::{pool_mirror, splat_pool};
import package::p2_render::projector::project;
import package::p2_render::color::to_linear;
import package::p2_render::modern::{
    Around, actor_highlight, allows_gloss, allows_relief, is_modern, lit_surface, sky_from_ambient, surface_of,
};
import package::p2_render::modern_base::to_eye;
import package::p2_render::modern_flag::modern_flag;
import package::p2_render::sun_shadow::{faced_by, sun_index};
import package::p2_render::shadow_common::{ROOFED_SKY, SUN_FACING_FADE, ShadowLookup, world_lookup};
import package::p2_render::lamp_loop::{add_lamp, lamp_shown, no_lamps};
import package::p2_render::lamp_book::{Book, book_of, lamp_brightness};
@if(OVERLAY_ACTOR)
import package::p2_render::lamp_book::sun_tiles_drawn;
@if(OVERLAY_ACTOR)
import package::p2_render::lamp_tiles::atlas_sun;
import package::p2_render::lamp_falloff::spot_cone;
import package::p2_render::screen_reads::screen_header;
import package::p2_render::surface::{add_dynamic, captured_sky, material_screen, material_screen_ao, modern_light, shade_surface};
import package::p2_render::layer_bindings::{apply_layers, base_vertex_alpha, combined_base, fogged_light, light_pass_fog, lit_color, post_lighting, projected_base_uv, test_blend_alpha};
import package::p2_render::layer_types::{ActorLights, HardwareLight, LIGHT_1X, LIGHT_UNLIT};
import bevy_pbr::render::mesh_functions::get_tag;
import package::p2_render::tone_curve::pbr_neutral;
@if(BINDLESS)
import package::p2_render::layer_bindings::{indices, layers_array};
@else
import package::p2_render::layer_bindings::layers_data;

@if(BINDLESS)
enable wgpu_binding_array;

@if(BINDLESS)
@group(3) @binding(155) var<storage, read> actor_lights_array: binding_array<ActorLights>;
@if(!BINDLESS)
@group(3) @binding(130) var<storage, read> actor_lights_data: ActorLights;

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

// `actor_light/records.rs` writes it: the actor's record slot plus one, above the projectors' bits.
const RECORD_TAG_SHIFT: u32 = 16u;

struct RecordAt {
    buffer: u32,
    slot: u32,
}

fn record_at(in: VertexOutput) -> RecordAt {
    let slot = (get_tag(in.instance_index) >> RECORD_TAG_SHIFT) - 1u;
@if(BINDLESS)
    return RecordAt(indices(in).actor_lights, slot);
@else
    return RecordAt(0u, slot);
}

struct RecordHead {
    ambient: vec3<f32>,
    count: u32,
    overlay: u32,
    reach: f32,
    free: f32,
    glow: f32,
}

fn record_head(at: RecordAt) -> RecordHead {
@if(BINDLESS) {
    let b = at.buffer;
    let s = at.slot;
    let ambient = actor_lights_array[b].records[s].lighting.ambient;
    return RecordHead(ambient, actor_lights_array[b].records[s].lighting.count, actor_lights_array[b].records[s].overlay, actor_lights_array[b].records[s].reach, actor_lights_array[b].records[s].free, actor_lights_array[b].records[s].glow);
}
@else {
    let s = at.slot;
    return RecordHead(actor_lights_data.records[s].lighting.ambient, actor_lights_data.records[s].lighting.count, actor_lights_data.records[s].overlay, actor_lights_data.records[s].reach, actor_lights_data.records[s].free, actor_lights_data.records[s].glow);
}
}

// One light at a time from the binding: a record passed by value is copied into every pixel's local memory.
fn record_light(at: RecordAt, i: u32) -> HardwareLight {
@if(BINDLESS)
    return actor_lights_array[at.buffer].records[at.slot].lighting.lights[i];
@else
    return actor_lights_data.records[at.slot].lighting.lights[i];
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
fn eye_sky(at: RecordAt, count: u32) -> f32 {
    for (var i = 0u; i < count; i++) {
        let light = record_light(at, i);
        if light.kind == SUN_KIND {
            return light.attenuation.x;
        }
    }
    return 1.0;
}

@if(OVERLAY_ACTOR)
fn overlay_surface(color: vec3<f32>, position: vec3<f32>, sun_at: vec3<f32>, normal: vec3<f32>, screen: vec3<f32>, screen_index: u32, gloss: bool, at: RecordAt, ambient: vec3<f32>, count: u32, book: Book) -> vec3<f32> {
    let surface = surface_of(0.0);
    let eye = to_eye(position);
    var around = Around(vec3(0.0), vec3(0.0, 1.0, 0.0), ambient, vec3(0.0), vec3(0.0), vec3(0.0), captured_sky(screen_index, screen_header(screen_index), position, normal, gloss, surface.x));
    var seen = vec3(0.0, 1.0, 1.0);
    var lamps = no_lamps();
    var fill_count = 0.0;
    for (var i = 0u; i < count; i++) {
        let light = lamp_scaled(record_light(at, i), book);
        let way = -light.direction;
        if light.kind == SUN_KIND {
            let facing = dot(normal, way);
            around.sun_color = light.color.rgb;
            around.to_sun = way;
            var share = light.color.a;
            if facing > 0.0 && sun_tiles_drawn(book) {
                share = atlas_sun(book, sun_at, normal);
            }
            seen = faced_by(facing, vec3(share * screen.y, share, mix(ROOFED_SKY, 1.0, light.attenuation.x)));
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
    let layers = &layers_array[slot];
@else
    let layers = &layers_data;
    var plain = in;
@if(VERTEX_COLORS && !COMBINER_STAGES)
    plain.color.a = base_vertex_alpha(plain.color.a, (*layers).flags);
@if(VERTEX_UVS_A)
    plain.uv = projected_base_uv(mat2x4((*layers).base_u, (*layers).base_v), in.uv);
    var pbr_input = pbr_input_from_standard_material(plain, is_front);
    pbr_input.material.base_color = combined_base(in, pbr_input, (*layers));
    let base_alpha = pbr_input.material.base_color.a;
    test_blend_alpha((*layers).blend_cutoff, base_alpha);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );
    let at = record_at(in);
    let head = record_head(at);
    let book = book_of(in);
    let normal = normalize(in.world_normal);
    let count = min(head.count, 8u);
    let base = pbr_input.material.base_color;
    let flag = modern_flag(in);
    let modern = is_modern(flag);
    let ranges = cluster_ranges(pbr_input);
    let decals = decal_list(in, pbr_input, ranges, true);
    var out: FragmentOutput;
    var lit = vec3(0.0);
@if(OVERLAY_ACTOR)
    let overlay = head.overlay != 0u;
@else
    let overlay = false;
@if(OVERLAY_ACTOR)
    let world_lit = head.overlay == OVERLAY_WORLD_LIT;
@else
    let world_lit = false;
    let sun_id = sun_index();
    var pooled = false;
    var mirror = 0.0;
    var light_fog = vec3(0.0);
    if ((*layers).flags & LIGHT_UNLIT) != 0u {
        lit = base.rgb;
    } else if modern {
        let darken = (*layers).blend.x != 0.0;
        let dynamic = dynamic_light(in.world_position, normal, ranges);
@if(OVERLAY_ACTOR)
        var eye_share = 1.0;
        if !overlay || world_lit {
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
                lit_input.world_position = vec4(within_free(in.world_position.xyz, head.free), 1.0);
                eye_share = saturate((head.reach - head.free) / POKE_SPAN);
                lookup = ShadowLookup(0.0, eye_sky(at, count));
            }
            var incoming = modern_light(in, lit_input, sun_id, normal, normal, normal, flag, (*layers).blend, darken, wounds, lookup);
            incoming.glow = vec3(head.glow);
            lit = shade_surface(incoming, (*layers), base, normal, darken, false, dynamic).rgb;
        }
@if(OVERLAY_ACTOR)
        if eye_share > 0.0 {
            let gloss = allows_gloss(flag) && !darken;
            let surface = overlay_surface(select(base.rgb, vec3(1.0), darken), in.world_position.xyz, within_free(in.world_position.xyz, head.free), normal, material_screen_ao(in, pbr_input.frag_coord), material_screen(in), gloss, at, head.ambient, count, book);
            lit = mix(lit, add_dynamic((*layers), surface, base.rgb, darken, dynamic), eye_share);
        }
    } else {
        var light = head.ambient;
        var shine = vec3(0.0);
        let glossy = allows_gloss(flag);
        var eye = vec3(0.0);
        if glossy {
            eye = to_eye(in.world_position.xyz);
        }
        for (var i = 0u; i < count; i++) {
            let hardware = record_light(at, i);
            let one = light_at(lamp_scaled(hardware, book), in.world_position.xyz, normal);
            let kind = hardware.kind;
            light += one;
            if glossy && any(one > vec3(0.0)) {
                var to_light = -hardware.direction;
                if kind != SUN_KIND {
                    to_light = normalize(hardware.position.xyz - in.world_position.xyz);
                }
                shine += actor_highlight(one, normal, to_light, eye);
            }
        }
        light += dynamic_light(in.world_position, normal, ranges);
        var factor = to_linear(2.0 * clamp(light, vec3(0.0), vec3(1.0)));
        if ((*layers).flags & LIGHT_1X) != 0u {
            factor = fogged_light(pbr_input, to_linear(clamp(light, vec3(0.0), vec3(1.0))));
            light_fog = light_pass_fog(pbr_input, factor);
        }
        lit = base.rgb * factor + 2.0 * shine;
        if (*layers).blend.x != 0.0 {
            lit = lit_color((*layers), base.rgb, factor);
        }
    }
    let layered = apply_layers(in, vec4(lit, base.a), base_alpha, pbr_input, (*layers));
    out.color = post_lighting(pbr_input, project(pbr_input, decals, base.rgb, layered, actor_target(in.instance_index), pooled, allows_relief(flag)));
    out.color = vec4(out.color.rgb - light_fog, out.color.a);
@if(POOL_MIRROR && !OVERLAY_ACTOR) {
    out.color.a = 1.0 + mirror;
}
@if(OVERLAY_ACTOR)
    if modern && overlay {
        out.color = vec4(pbr_neutral(out.color.rgb), out.color.a);
    }
    return out;
}
