import package::p2_render::color::{to_display, to_linear};
import package::p2_render::modern_base::{DIELECTRIC_F0, LUMINANCE, LampLight, MODERN_ON, NO_GLOSS, fresnel_five, ggx, modern_bits, to_eye};
import package::p2_render::sun_shadow::{ROOFED_SKY, SKY_FACING_FADE, casts_shadow, is_sun, sun_index};
import bevy_pbr::render::{
    mesh_view_bindings::{view, lights},
    pbr_types,
};
@if(SCREEN_SPACE_AMBIENT_OCCLUSION)
import bevy_pbr::render::mesh_view_bindings::screen_space_ambient_occlusion_texture;

const AO_STRENGTH: f32 = 0.8;
const DIRECT_AO_SHARE: f32 = 0.5;

const SKY_SHADOWED: f32 = 0.7;
const REFLECTION_SHADOWED: f32 = 0.2;

// Constants here mirror `material_class.rs`.
const DEFAULT_ROUGHNESS: f32 = 0.7;
const SUN_DISC: f32 = 0.002325;
const GROUND_ALBEDO: vec3<f32> = vec3(0.17, 0.14, 0.11);
const DIFFUSE_LIMIT: f32 = 2.0;

const ACTOR_GLOSS: f32 = 0.1;
const ACTOR_TERMINATOR_COS: f32 = 0.35;
const ACTOR_SHININESS: f32 = 20.0;

fn is_modern(flag: f32) -> bool {
@if(RETAIL_LIGHT) {
    return false;
}
@else {
    return (modern_bits(flag) & MODERN_ON) != 0u;
}
}

fn allows_gloss(flag: f32) -> bool {
    let bits = modern_bits(flag);
    return (bits & MODERN_ON) != 0u && (bits & NO_GLOSS) == 0u;
}

fn surface_of(packed: f32) -> vec3<f32> {
    let size = abs(packed);
    let special = size >= 2.0;
    let rough = select(size, size - 2.0, special);
    return vec3(select(rough, DEFAULT_ROUGHNESS, rough == 0.0), select(0.0, 1.0, packed < 0.0), select(DIELECTRIC_F0, 1.0, special));
}

const MATERIALS_SHIFT: u32 = 3u;
const MATERIALS_TOP: f32 = 10.0;

fn classed_surface(flag: f32, blend: vec4<f32>) -> vec3<f32> {
    let level = (modern_bits(flag) >> MATERIALS_SHIFT) & 15u;
    if level == 0u || blend.z <= 0.0 {
        return surface_of(0.0);
    }
    let scale = min(f32(level) / MATERIALS_TOP, 1.0);
    let metal = blend.w >= 1.0;
    return vec3(mix(DEFAULT_ROUGHNESS, blend.z, scale), select(0.0, scale, metal), -mix(DIELECTRIC_F0, select(blend.w, DIELECTRIC_F0, metal), scale));
}

fn ao_with_bounce(ao: f32, albedo: vec3<f32>) -> vec3<f32> {
    let a = 2.0404 * albedo - 0.3324;
    let b = -4.7951 * albedo + 0.6417;
    let c = 2.7552 * albedo + 0.6903;
    return max(vec3(ao), ((ao * a + b) * ao + c) * ao);
}

struct CapturedSky {
    fill: vec4<f32>,
    reflected: vec4<f32>,
    mean: vec3<f32>,
}

fn no_captured_sky() -> CapturedSky {
    return CapturedSky(vec4(0.0), vec4(0.0), vec3(0.0));
}

struct Around {
    sun_color: vec3<f32>,
    to_sun: vec3<f32>,
    ambient: vec3<f32>,
    sky: vec3<f32>,
    fills: vec3<f32>,
    glow: vec3<f32>,
    captured: CapturedSky,
}

const CAPTURED_LEAST: f32 = 1e-4;
const CAPTURED_HORIZON_FADE: f32 = 0.1;

// The captured sky brings hue and direction; its mean is matched to the flat sky's brightness.
fn captured_scale(around: Around) -> f32 {
    return dot(around.sky, LUMINANCE) / max(dot(around.captured.mean, LUMINANCE), CAPTURED_LEAST);
}

fn sky_fills(around: Around) -> vec3<f32> {
    let reach = dot(around.fills, LUMINANCE) / max(dot(sqrt(around.sky), LUMINANCE), CAPTURED_LEAST);
    return mix(around.fills, sqrt(around.captured.fill.rgb * captured_scale(around)) * reach, around.captured.fill.a);
}

fn view_around(normal: vec3<f32>, lamps: LampLight, surface: vec3<f32>) -> Around {
    let special = surface.z > 0.5;
    var around = Around(vec3(0.0), vec3(0.0, 1.0, 0.0), lights.ambient_color.rgb, vec3(0.0), vec3(0.0), vec3(0.0), no_captured_sky());
    let sun = sun_index();
    if sun < lights.n_directional_lights {
        around.sun_color = select(lights.directional_lights[sun].color.rgb, vec3(0.0), special);
        around.to_sun = lights.directional_lights[sun].direction_to_light;
    }
    var fill_count = 0.0;
    for (var i = 0u; i < lights.n_directional_lights; i += 1u) {
        if !casts_shadow(i) && !is_sun(i) && (lights.directional_lights[i].cascades_overlap_proportion > 0.5) == special {
            let fill = lights.directional_lights[i].color.rgb;
            around.sky += fill;
            fill_count += 1.0;
            let way = lights.directional_lights[i].direction_to_light;
            var sees = 1.0;
            if lamps.sky.x >= 0.0 && !special {
                sees = saturate((lamps.sky.x + dot(lamps.sky.yzw, way)) / max(0.5 + 0.5 * way.y, 0.1));
            }
            around.fills += sqrt(fill) * (saturate(dot(normal, way)) * sees);
        }
    }
    around.sky /= max(fill_count, 1.0);
    if fill_count == 0.0 && !special && any(around.sun_color > vec3(0.0)) {
        sky_from_ambient(&around, normal);
    }
    return around;
}

fn sky_from_ambient(around: ptr<function, Around>, normal: vec3<f32>) {
    let ambient = (*around).ambient;
    (*around).sky = ambient * ambient;
    (*around).fills = ambient * (0.5 + 0.5 * normal.y);
}

struct Lit {
    matte: vec3<f32>,
    shine: vec3<f32>,
    reflection: vec3<f32>,
    reflection_weight: vec3<f32>,
}

fn surface_light(albedo: vec3<f32>, position: vec3<f32>, normal: vec3<f32>, seen: vec3<f32>, ao: f32, screen_sky: f32, gloss: bool, lamps: LampLight, surface: vec3<f32>, around: Around) -> Lit {
    let special = surface.z > 0.5;
    let sun_color = around.sun_color;
    let to_sun = around.to_sun;
    let rough = surface.x;
    let metal = surface.y;
    let classed = surface.z < 0.0;
    let dielectric = select(abs(surface.z), DIELECTRIC_F0, special);
    let a = rough * rough;
    let f0 = mix(vec3(dielectric), albedo, metal);
    let eye = to_eye(position);
    let reflected = reflect(-eye, normal);
    let probed = lamps.sky.x >= 0.0;
    let open = min(select(seen.z, saturate((seen.z - ROOFED_SKY) / (1.0 - ROOFED_SKY)), probed), screen_sky);
    let sky_seen = select(mix(SKY_SHADOWED, 1.0, seen.y) * open, 1.0, special);
    let zone = select(around.ambient, vec3(0.0), probed) + around.glow;
    let sky = mix(around.sky, around.captured.reflected.rgb * captured_scale(around), around.captured.reflected.a * saturate(reflected.y / CAPTURED_HORIZON_FADE));
    let fills = sky_fills(around);
    let ground = GROUND_ALBEDO * sun_color;
    let facing = saturate(dot(normal, to_sun));
    var env = (zone * zone + mix(ground, sky, saturate(reflected.y * 0.5 + 0.5)) * min(seen.z, screen_sky)) * mix(REFLECTION_SHADOWED, 1.0, seen.y * saturate(facing / SKY_FACING_FADE));
    if probed {
        env = zone * zone + sky * min(saturate(lamps.sky.x + dot(lamps.sky.yzw, reflected)), screen_sky) + lamps.bounce;
    }
    let shown_color = sqrt(albedo);
    let hue = shown_color / max(max(shown_color.r, max(shown_color.g, shown_color.b)), 1e-3);
    let tint = mix(hue, vec3(1.0), max(smoothstep(0.4, 0.8, 1.0 - rough), metal));
    env *= tint;
    let cavity = mix(saturate(dot(sqrt(albedo), LUMINANCE) * 4.0), 1.0, metal);
    let occlusion = ao;
    let ambient = (zone + fills * sky_seen) * sqrt(ao_with_bounce(occlusion, albedo));

    let direct = seen.x;
    let nv = saturate(dot(normal, eye));
    let matte_f0 = select(f0, vec3(DIELECTRIC_F0), classed);
    let matte_rough = select(rough, DEFAULT_ROUGHNESS, classed);
    let share = vec3(1.0) - (matte_f0 + (max(vec3(1.0 - matte_rough), matte_f0) - matte_f0) * fresnel_five(nv));
    // AO stands for sky and ambient occlusion; the sun already has its own shadow, so it takes none.
    let direct_light = ambient + sqrt(sun_color) * (facing * direct) + lamps.diffuse * sqrt(direct_occlusion(occlusion));
    let shown = min(sqrt(direct_light * direct_light + lamps.bounce * occlusion), vec3(DIFFUSE_LIMIT));
    var lit = Lit(shown * shown * albedo * share * select(1.0 - metal, 1.0, classed), vec3(0.0), vec3(0.0), vec3(0.0));
    if gloss {
        let spec = sun_color * direct * ggx(normal, to_sun, eye, facing, saturate(a + SUN_DISC), f0);
        let e0 = rough * vec4(-1.0, -0.0275, -0.572, 0.022) + vec4(1.0, 0.0425, 1.04, -0.04);
        let ab = vec2(-1.04, 1.04) * (min(e0.x * e0.x, exp2(-9.28 * nv)) * e0.x + e0.y) + e0.zw;
        let rough_reflection = mix(1.0 - 0.6 * smoothstep(0.5, 1.0, rough), 1.0, metal);
        let specular_occlusion = saturate(pow(nv + occlusion, exp2(-16.0 * rough * rough - 1.0)) - 1.0 + occlusion);
        let weight = rough_reflection * (f0 * ab.x + ab.y) * specular_occlusion;
        env *= weight;
        lit.shine = (spec + env + (lamps.specular * f0 + lamps.specular_edge * (vec3(1.0) - f0)) * specular_occlusion) * cavity;
        lit.reflection = env * cavity;
        lit.reflection_weight = tint * weight * cavity;
    }
    return lit;
}

fn modern_surface(color: vec3<f32>, position: vec3<f32>, normal: vec3<f32>, seen: vec3<f32>, ao: f32, gloss: bool, lamps: LampLight, surface: vec3<f32>) -> vec3<f32> {
    return lit_surface(color, position, normal, seen, ao, 1.0, gloss, lamps, surface, view_around(normal, lamps, surface));
}

fn lit_surface(color: vec3<f32>, position: vec3<f32>, normal: vec3<f32>, seen: vec3<f32>, ao: f32, screen_sky: f32, gloss: bool, lamps: LampLight, surface: vec3<f32>, around: Around) -> vec3<f32> {
    let display = to_display(color);
    let lit = surface_light(display * display, position, normal, seen, ao, screen_sky, gloss, lamps, surface, around);
    return to_linear(sqrt(max(lit.matte + lit.shine, vec3(0.0))));
}

fn modern_glass(color: vec4<f32>, position: vec3<f32>, normal: vec3<f32>, seen: vec3<f32>, ao: f32, screen_sky: f32, gloss: bool, lamps: LampLight, surface: vec3<f32>, mirror: vec4<f32>, mirrors: bool) -> vec4<f32> {
    let display = to_display(color.rgb);
    let albedo = display * display;
    let around = view_around(normal, lamps, surface);
    let shining = select(surface, vec3(surface.xy, -MIRROR_REFLECTANCE), mirrors);
    let lit = surface_light(select(albedo, vec3(1.0), mirrors), position, normal, seen, ao, screen_sky, gloss, lamps, shining, around);
    var behind = lit.matte;
    if mirrors {
        behind = surface_light(albedo, position, normal, vec3(0.0, seen.y, 0.0), ao, screen_sky, false, lamps, surface, around).matte;
    }
    let matte = to_linear(sqrt(max(behind, vec3(0.0))));
    let shine = lit.shine + (mirror.rgb * lit.reflection_weight - lit.reflection) * mirror.a;
    let highlight = max(to_linear(sqrt(max(behind + shine, vec3(0.0)))) - matte, vec3(0.0));
    let kept = select(dot(highlight, LUMINANCE), (1.0 - color.a) * dot(lit.reflection_weight, LUMINANCE), mirrors);
    let alpha = saturate(color.a + kept);
    return vec4((matte * color.a + highlight) / max(alpha, 1e-4), alpha);
}

// The sun rays read the frame's alpha: sky stores 0, world 1.
fn sky_view() -> bool {
@if(SKY_VIEW)
    return true;
@else
    return false;
}

fn sky_mask(material_flags: u32, alpha: f32) -> f32 {
    let mode = material_flags & pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    let solid = mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_OPAQUE || mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_MASK;
    return select(alpha, 0.0, solid && sky_view());
}

fn is_see_through(material_flags: u32) -> bool {
@if(P2_SEE_THROUGH) {
    let mode = material_flags & pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
    return mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_BLEND || mode == pbr_types::STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED;
}
@else {
    return false;
}
}

const GLASS_CLASS: f32 = 2.0;
const MIRROR_REFLECTANCE: f32 = 0.25;

fn mirrors_screen(see_through: bool, material_class: f32) -> bool {
@if(GLASS_MIRROR && DEPTH_PREPASS) {
    return see_through && material_class == GLASS_CLASS;
}
@else {
    return false;
}
}

fn with_light(lit: vec3<f32>, color: vec3<f32>, light: vec3<f32>) -> vec3<f32> {
    if all(light <= vec3(0.0)) {
        return lit;
    }
    return to_linear(to_display(lit) + to_display(color) * light);
}

fn direct_occlusion(ao: f32) -> f32 {
    return mix(1.0, ao, DIRECT_AO_SHARE);
}

fn ambient_occlusion(frag_coord: vec2<f32>) -> f32 {
@if(SCREEN_SPACE_AMBIENT_OCCLUSION) {
    let ssao = textureLoad(screen_space_ambient_occlusion_texture, vec2<i32>(frag_coord - view.viewport.xy), 0i).r;
    return mix(1.0, ssao, AO_STRENGTH);
}
@else {
    return 1.0;
}
}

fn actor_highlight(diffuse: vec3<f32>, normal: vec3<f32>, to_light: vec3<f32>, eye: vec3<f32>) -> vec3<f32> {
    let halfway = normalize(to_light + eye);
    return ACTOR_GLOSS * diffuse * pow(max(dot(normal, halfway), 0.0), ACTOR_SHININESS);
}

fn actor_sun(sun: f32, facing: f32) -> f32 {
    return mix(1.0, sun, smoothstep(0.0, ACTOR_TERMINATOR_COS, facing));
}
