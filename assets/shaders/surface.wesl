import bevy_pbr::render::{
    forward_io::VertexOutput,
    pbr_types::PbrInput,
};
import package::p2_render::color::{to_display, to_linear};
import package::p2_render::layer_bindings::lit_color;
import package::p2_render::layer_types::ShaderLayers;
import package::p2_render::modern::{AO_STRENGTH, CapturedSky, GLASS_CLASS, Lit, allows_gloss, classed_surface, mirrors_screen, modern_glass, sky_fills, surface_light, view_around, with_light};
import package::p2_render::modern_base::{LUMINANCE, LampLight, modern_bits, to_eye};
@if(GLASS_MIRROR && DEPTH_PREPASS)
import bevy_pbr::{
    render::{
        mesh_view_bindings::{depth_prepass_texture, view, view_transmission_sampler, view_transmission_texture},
        utils::interleaved_gradient_noise,
        view_transformations::{ndc_to_uv, position_world_to_ndc},
    },
    ssr::raymarch,
};
import package::p2_render::sun_shadow::{sun_faced, sun_seen};
import package::p2_render::shadow_common::{ROOFED_SKY, ShadowLookup, world_lookup};
import package::p2_render::relief::base_relief;
import package::p2_render::lamp_fragment::lamp_light;
@if(DEBUG_VIEWS)
import package::p2_render::lamp_loop::strongest_lamp;
import package::p2_render::screen_reads::{SCREEN_DEPTH_UNREAD, screen_ao, screen_header, screen_sky_fill, screen_sky_mean, screen_sky_reflect};
@if(SCREEN_SUN)
import package::p2_render::screen_reads::{on_screen_surface, screen_sun};
import package::p2_render::lamp_book::book_of;
@if(CACHED_LAMPS)
import package::p2_render::lamp_cache::{cached_sky, find_patch};
@if(CACHED_LAMPS)
import package::p2_render::sun_shadow::sun_found;
@if(CACHED_LAMPS)
import package::p2_render::lamp_book::pool_serves_sun;
import package::p2_render::projector::{Pool, no_pool, pool_blood, wet_color, wet_normal};
@if(BINDLESS)
import bevy_pbr::render::{pbr_bindings::material_indices, mesh_bindings::mesh};
import package::p2_render::room_glint::glint_room;

fn mixed_screen_ao(screen: u32, frag_coord: vec2<f32>, header: u32, depth: f32) -> vec3<f32> {
    let read = screen_ao(screen, frag_coord, header, depth);
    return vec3(mix(1.0, read.x, AO_STRENGTH), read.yz);
}

fn material_screen_ao(in: VertexOutput, frag_coord: vec2<f32>) -> vec3<f32> {
    let screen = material_screen(in);
    return mixed_screen_ao(screen, frag_coord, screen_header(screen), SCREEN_DEPTH_UNREAD);
}

fn material_screen(in: VertexOutput) -> u32 {
@if(BINDLESS) {
    return material_indices[mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu].normal_map_texture;
}
@else {
    return 0u;
}
}

@if(DEBUG_VIEWS)
var<private> inline_sun_seen: f32;

const SKY_MATTE_MIP: u32 = 2u;
const SKY_MATTE_ROUGHNESS: f32 = 0.5;

fn captured_sky(screen: u32, header: u32, position: vec3<f32>, normal: vec3<f32>, gloss: bool, rough: f32) -> CapturedSky {
    let mean = screen_sky_mean(screen, header);
    var sky = CapturedSky(screen_sky_fill(screen, normal, header, mean), vec4(0.0), mean.rgb);
    if gloss {
        sky.reflected = screen_sky_reflect(screen, reflect(-to_eye(position), normal), select(0u, SKY_MATTE_MIP, rough >= SKY_MATTE_ROUGHNESS), header);
    }
    return sky;
}

struct ModernLight {
    position: vec3<f32>,
    seen: vec3<f32>,
    occlusion: f32,
    contact: f32,
    sky: f32,
    gloss: bool,
    lamps: LampLight,
    surface: vec3<f32>,
    pool: Pool,
    glow: vec3<f32>,
    view: u32,
    screen: u32,
    header: u32,
    sun: u32,
    lit_normal: vec3<f32>,
    shine_gain: vec3<f32>,
}

// debug_view.rs holds the same numbers.
const DEBUG_VIEW_SHIFT: u32 = 12u;
const POOL_SUN_VIEW: u32 = 11u;
const LAMP_SCREEN_VIEW: u32 = 12u;
const LAMP_PAGES_VIEW: u32 = 13u;
const CONTACT_VIEW: u32 = 14u;
const DIRECT_VIEW: u32 = 15u;
const DEBUG_GREY: f32 = 0.5;

// With no shadow maps, a texel that sees almost no sky is under a roof: the sun fades out over this much open sky.
const SKY_SUN_LEAST: f32 = 0.02;
const SKY_SUN_FULL: f32 = 0.15;

const POOL_REFLECTANCE: f32 = 0.02;
const POOL_LEAST_ROUGHNESS: f32 = 0.06;
const POOL_SHINE_LIMIT: f32 = 16.0;
const POOL_ROOM: f32 = 1.5;

fn pooled_surface(surface: vec3<f32>, pool: Pool) -> vec3<f32> {
    let wet = pool.wet;
    if wet <= 0.0 || surface.z > 0.5 {
        return surface;
    }
    return vec3(mix(surface.x, max(pool.roughness, POOL_LEAST_ROUGHNESS), wet), surface.y * (1.0 - wet), -mix(abs(surface.z), POOL_REFLECTANCE, wet));
}

fn modern_light(in: VertexOutput, pbr_input: PbrInput, sun: u32, normal: vec3<f32>, bumped: vec3<f32>, cast_normal: vec3<f32>, flag: f32, blend: vec4<f32>, darken: bool, pool: Pool, lookup: ShadowLookup) -> ModernLight {
    return modern_lamps(modern_seen(in, pbr_input, sun, normal, flag, lookup), in, normal, bumped, cast_normal, flag, blend, darken, pool, lookup);
}

fn modern_seen(in: VertexOutput, pbr_input: PbrInput, sun: u32, normal: vec3<f32>, flag: f32, lookup: ShadowLookup) -> ModernLight {
    let screen_index = material_screen(in);
    let header = screen_header(screen_index);
    // A screen-sun draw is in the depth prepass or lies on what is there (a terrain layer, a decal on a wall), so the
    // depth stored at its pixel is its own.
@if(SCREEN_SUN)
    let on_screen = on_screen_surface(pbr_input.frag_coord);
@else
    let on_screen = false;
    let depth = select(SCREEN_DEPTH_UNREAD, pbr_input.frag_coord.z, on_screen);
    let screen = mixed_screen_ao(screen_index, pbr_input.frag_coord.xy, header, depth);
@if(CACHED_LAMPS)
    let sky = cached_sky(in, find_patch(in));
@else
    let sky = -1.0;
    var seen = vec3(0.0);
    if on_screen {
@if(SCREEN_SUN)
        seen = sun_faced(sun, normal, screen_sun(screen_index, pbr_input.frag_coord.xy, header));
    } else {
        seen = sun_seen(book_of(in), sun, pbr_input.world_position.xyz, normal, lookup, sky);
    }
@if(CACHED_LAMPS) {
    if sky >= 0.0 {
        seen.z = mix(ROOFED_SKY, 1.0, sky);
        if sun_found(sun) && !pool_serves_sun(book_of(in)) {
            seen.x *= smoothstep(SKY_SUN_LEAST, SKY_SUN_FULL, sky);
        }
    }
}
    seen.x *= screen.y;
    var light: ModernLight;
    light.position = pbr_input.world_position.xyz;
    light.seen = seen;
    light.occlusion = screen.x;
    light.contact = screen.y;
    light.sky = screen.z;
    light.view = (modern_bits(flag) >> DEBUG_VIEW_SHIFT) & 15u;
@if(DEBUG_VIEWS) {
    if light.view == POOL_SUN_VIEW {
        inline_sun_seen = sun_seen(book_of(in), sun, pbr_input.world_position.xyz, normal, lookup, -1.0).x * screen.y;
    }
}
    light.screen = screen_index;
    light.header = header;
    light.sun = sun;
    return light;
}

fn modern_lamps(seen: ModernLight, in: VertexOutput, normal: vec3<f32>, bumped: vec3<f32>, cast_normal: vec3<f32>, flag: f32, blend: vec4<f32>, darken: bool, pool: Pool, lookup: ShadowLookup) -> ModernLight {
    var light = seen;
    var standing = pool;
    if darken {
        standing = no_pool(normal);
    }
    light.gloss = (allows_gloss(flag) || standing.wet > 0.0) && !darken;
    light.surface = pooled_surface(classed_surface(flag, blend), standing);
    light.lit_normal = wet_normal(bumped, standing);
    light.shine_gain = shine_gain(standing, light.position, light.lit_normal);
    light.lamps = in_contact(lamp_light(in, light.position, light.lit_normal, cast_normal, light.gloss, light.surface, flag, lookup), light.contact);
    light.pool = standing;
    light.glow = vec3(0.0);
    return light;
}

// The one contact shadow darkens every direct light alike, the sun's in `seen.x`, the lamps' here.
fn in_contact(lamps: LampLight, contact: f32) -> LampLight {
    var shaded = lamps;
    shaded.diffuse *= contact;
    shaded.specular *= contact;
    shaded.specular_edge *= contact;
    return shaded;
}

fn add_dynamic(layers: ShaderLayers, lit: vec3<f32>, color: vec3<f32>, darken: bool, dynamic: vec3<f32>) -> vec3<f32> {
    if darken {
        return lit_color(layers, color, with_light(lit, vec3(1.0), dynamic));
    }
    return with_light(lit, color, dynamic);
}

fn shade_surface(incoming: ModernLight, layers: ShaderLayers, color: vec4<f32>, normal: vec3<f32>, darken: bool, see_through: bool, dynamic: vec3<f32>) -> vec4<f32> {
    return shade_wet(incoming, layers, color, wet_color(color.rgb, incoming.pool), normal, darken, see_through, dynamic);
}

fn shade_wet(incoming: ModernLight, layers: ShaderLayers, color: vec4<f32>, wet: vec3<f32>, normal: vec3<f32>, darken: bool, see_through: bool, dynamic: vec3<f32>) -> vec4<f32> {
@if(DEBUG_VIEWS) {
    if incoming.view == GLASS_VIEW {
        return glass_view(incoming, layers, color, normal, see_through && !darken);
    }
    if incoming.view != 0u {
        return debug_shade(incoming, color, normal, dynamic);
    }
}
    if see_through && !darken {
        let mirror = glass_mirror(incoming, layers, normal);
        let mirrors = mirrors_screen(see_through, layers.blend.y);
        // Only glass shines here: a highlight on any other see-through sheet would show its clear texels as a pane.
        let shines = incoming.gloss && layers.blend.y == GLASS_CLASS;
        let glass = modern_glass(color, incoming.position, normal, incoming.seen, incoming.occlusion, incoming.sky, shines, incoming.lamps, incoming.surface, mirror, mirrors);
        return vec4(with_light(glass.rgb, color.rgb, dynamic), glass.a);
    }
    let lit = pooled_surface_lit(select(wet, vec3(1.0), darken), incoming.position, incoming.lit_normal, incoming, incoming.shine_gain);
    return vec4(add_dynamic(layers, lit, wet, darken, dynamic), color.a);
}

fn modern_surface(in: VertexOutput, pbr_input: PbrInput, sun: u32, normal: vec3<f32>, layers: ShaderLayers, color: vec4<f32>, wet: vec3<f32>, darken: bool, see_through: bool, pool: Pool, glow: vec3<f32>, dynamic: vec3<f32>, base_uv: vec2<f32>) -> vec4<f32> {
    let seen = modern_seen(in, pbr_input, sun, normal, layers.detail.z, world_lookup());
    let bumped = base_relief(in, pbr_input, normal, layers.detail.z, base_uv);
    var incoming = modern_lamps(seen, in, normal, bumped, normal, layers.detail.z, layers.blend, darken, pool, world_lookup());
    incoming.glow = glow;
    return shade_wet(incoming, layers, color, wet, bumped, darken, see_through, dynamic);
}

const GLASS_STEPS: u32 = 24u;
const GLASS_REFINE_STEPS: u32 = 4u;
const GLASS_THICKNESS: f32 = 16.0;
const GLASS_EDGE_FADE: f32 = 0.08;

fn glass_mirror(incoming: ModernLight, layers: ShaderLayers, normal: vec3<f32>) -> vec4<f32> {
@if(GLASS_MIRROR && DEPTH_PREPASS) {
    if !incoming.gloss || layers.blend.y != GLASS_CLASS {
        return vec4(0.0);
    }
    let start = position_world_to_ndc(incoming.position);
    var march = raymarch::depth_ray_march_new_from_depth(vec2<f32>(textureDimensions(depth_prepass_texture)));
    raymarch::depth_ray_march_from_cs(&march, start);
    let ray = reflect(-to_eye(incoming.position), normal);
    raymarch::depth_ray_march_to_ws_dir(&march, ray);
    march.linear_steps = GLASS_STEPS;
    march.bisection_steps = GLASS_REFINE_STEPS;
    march.use_secant = true;
    march.depth_thickness_linear_z = GLASS_THICKNESS;
    march.jitter = interleaved_gradient_noise(ndc_to_uv(start.xy) * view.viewport.zw, 0u);
    let found = raymarch::depth_ray_march_march(&march);
    if !found.hit {
        let end = ndc_to_uv(march.ray_end_cs.xy);
        let size = vec2<i32>(textureDimensions(depth_prepass_texture));
        let away = dot(ray, view.world_from_view[2].xyz) < 0.0;
        if ray.y <= 0.0 || !away || textureLoad(depth_prepass_texture, clamp(vec2<i32>(end * vec2<f32>(size)), vec2(0), size - 1), 0) > 0.0 {
            return vec4(0.0);
        }
        let sky = to_display(textureSampleLevel(view_transmission_texture, view_transmission_sampler, end, 0.0).rgb);
        return vec4(sky * sky, 1.0);
    }
    let uv = found.hit_uv;
    let edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let seen = to_display(textureSampleLevel(view_transmission_texture, view_transmission_sampler, uv, 0.0).rgb);
    return vec4(seen * seen, smoothstep(0.0, GLASS_EDGE_FADE, edge));
}
    return vec4(0.0);
}

const GLASS_VIEW: u32 = 10u;

fn glass_view(incoming: ModernLight, layers: ShaderLayers, color: vec4<f32>, normal: vec3<f32>, glass: bool) -> vec4<f32> {
    if !glass {
        return vec4(color.rgb * 0.2, color.a);
    }
    let marched = incoming.gloss && mirrors_screen(glass, layers.blend.y);
    let mirror = glass_mirror(incoming, layers, normal);
    let missed = select(vec3(0.0, 0.0, 0.3), vec3(0.15, 0.0, 0.0), marched);
    return vec4(mix(missed, mirror.rgb, mirror.a), 1.0);
}

fn debug_shade(incoming: ModernLight, color: vec4<f32>, normal: vec3<f32>, dynamic: vec3<f32>) -> vec4<f32> {
    let grey = vec3(DEBUG_GREY);
    if incoming.view == 1u {
        let wetted = wet_normal(normal, incoming.pool);
        let lit = pooled_surface_lit(to_linear(grey), incoming.position, wetted, incoming, shine_gain(incoming.pool, incoming.position, wetted));
        return vec4(with_light(lit, to_linear(grey), dynamic), color.a);
    }
    if incoming.view == 9u {
        return color;
    }
    let lamps = incoming.lamps;
    var around = view_around(normal, incoming.surface, incoming.sun);
    around.captured = captured_sky(incoming.screen, incoming.header, incoming.position, normal, incoming.gloss, incoming.surface.x);
    let fills = sky_fills(around);
    var shown = vec3(0.0);
    switch incoming.view {
        case 2u: { shown = grey * sqrt(around.sun_color) * (saturate(dot(normal, around.to_sun)) * incoming.seen.x); }
        case 3u: { shown = vec3(min(incoming.seen.z, incoming.sky)); }
        case 4u: { shown = grey * lamps.diffuse; }
        case 5u: { shown = vec3(0.25 * DEBUG_GREY * dot(lamps.diffuse, LUMINANCE)) + vec3(DEBUG_GREY * dot(lamps.unshadowed, LUMINANCE), 0.0, 0.0); }
        case 6u: { shown = grey * fills; }
        case 7u: { shown = vec3(incoming.occlusion); }
        case 8u: { shown = normal * 0.5 + 0.5; }
        // The strongest lamp's shadow as drawn in red and blue (the lamp screen's, or on a BSP light map the editor's
        // bits), the pool's inline lookup in green: grey where they agree, blue where neither drew one.
        case LAMP_SCREEN_VIEW: {
@if(DEBUG_VIEWS)
            shown = select(vec3(strongest_lamp.screen_shadow, strongest_lamp.shadow, strongest_lamp.screen_shadow), vec3(0.1, 0.2, 0.9), strongest_lamp.screen_shadow < 0.0);
        }
        case LAMP_PAGES_VIEW: {
@if(DEBUG_VIEWS)
            shown = strongest_lamp.page;
        }
        // The sun's shadow as drawn, from the screen sun where it is written, in red and blue; the inline lookup's in
        // green: grey where they agree.
        case POOL_SUN_VIEW: {
@if(DEBUG_VIEWS)
            shown = vec3(incoming.seen.x, inline_sun_seen, incoming.seen.x);
        }
        case CONTACT_VIEW: { shown = vec3(incoming.contact); }
        case DIRECT_VIEW: { shown = grey * (sqrt(around.sun_color) * (saturate(dot(normal, around.to_sun)) * incoming.seen.x) + lamps.diffuse); }
        default: {}
    }
    return vec4(to_linear(shown), color.a);
}

fn pooled_surface_lit(color: vec3<f32>, position: vec3<f32>, normal: vec3<f32>, incoming: ModernLight, gain: vec3<f32>) -> vec3<f32> {
    let display = to_display(color);
    var around = view_around(normal, incoming.surface, incoming.sun);
    around.glow = incoming.glow;
    around.captured = captured_sky(incoming.screen, incoming.header, position, normal, incoming.gloss, incoming.surface.x);
    let lit = surface_light(display * display, position, normal, incoming.seen, incoming.occlusion, incoming.sky, incoming.gloss, incoming.lamps, incoming.surface, around);
    var shine = lit.shine;
    if incoming.pool.wet > 0.0 {
        shine = pool_shine(lit, gain, incoming.pool.sheen);
    }
    return to_linear(sqrt(max(lit.matte + shine, vec3(0.0)))) + incoming.pool.glow;
}

fn shine_gain(pool: Pool, position: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    if pool.wet <= 0.0 {
        return vec3(0.0);
    }
    let even = vec3(1.0) + (pool.tint - vec3(1.0)) * pool.wet;
    let room = glint_room(reflect(-to_eye(position), normal), pow(max(pool.roughness, POOL_LEAST_ROUGHNESS), 4.0)) * (POOL_ROOM * pool.wet * (1.0 - pool_blood(pool)));
    return even * (1.0 + room) - vec3(1.0);
}

fn pool_shine(lit: Lit, gain: vec3<f32>, sheen: vec3<f32>) -> vec3<f32> {
    return min((lit.shine + lit.reflection * gain) * sheen, vec3(POOL_SHINE_LIMIT));
}

fn pooled_unlit(color: vec3<f32>, incoming: ModernLight) -> vec3<f32> {
    let normal = incoming.lit_normal;
    let display = to_display(color);
    var around = view_around(normal, incoming.surface, incoming.sun);
    around.glow = incoming.glow;
    around.captured = captured_sky(incoming.screen, incoming.header, incoming.position, normal, incoming.gloss, incoming.surface.x);
    let lit = surface_light(display * display, incoming.position, normal, incoming.seen, incoming.occlusion, incoming.sky, incoming.gloss, incoming.lamps, incoming.surface, around);
    return to_linear(sqrt(display * display + pool_shine(lit, incoming.shine_gain, incoming.pool.sheen) * incoming.pool.wet)) + incoming.pool.glow;
}

fn retail_lit(texture: vec3<f32>, light: vec3<f32>) -> vec3<f32> {
    return to_linear(min(to_display(texture) * 2.0 * light, vec3(1.0)));
}
