import package::p2_render::modern_base::{LUMINANCE, LampLight, fresnel_five, ggx, modern_bits};
import package::p2_render::shadow_common::SUN_FACING_FADE;
import package::p2_render::lamp_falloff::{lamp_radial, spot_cone};
import package::p2_render::lamp_book::{Book, atlas_lamps, lamp_brightness, lamp_color, lamp_fade, lamp_place, lamp_reaches, lamp_shadow, lamp_source_size, lamp_spot, lamp_spot_scale, list_word, states_eye};
import package::p2_render::lamp_tiles::cube_atlas_shadow;

fn no_lamps() -> LampLight {
    return LampLight(vec3(0.0), vec3(0.0), vec3(0.0), vec3(0.0));
}

// Constants here mirror `lamps.rs`, `lamp_size.rs` and `material_class.rs`.
const LAMP_CORE_SQUARED: f32 = 0.09;
const LAMP_ENERGY: f32 = 1.4485;
const LAMP_FADE_FROM: f32 = 21.0;
const LAMP_FADE_TO: f32 = 30.0;
const LAMP_SMALLEST: f32 = 0.01;
const LAMP_SOURCE_SHARE: f32 = 0.08;
const LAMP_SIZE_SHIFT: u32 = 7u;
const LAMP_SIZE_TOP: f32 = 10.0;
const LAMP_GLOSS_FROM: f32 = 0.03;
// A lamp under this share of the pixel's brightest changes it by less than a tone step: no shadow lookup.
const UNSEEN_SHARE: f32 = 0.01;

struct LampAt {
    record: u32,
    position: vec3<f32>,
    radius: f32,
    x2: f32,
    distance_to: f32,
    to_lamp: vec3<f32>,
    facing: f32,
    cone: f32,
    color: vec3<f32>,
    shown: vec3<f32>,
    share: f32,
}

fn lamp_at(book: Book, lamp: u32, position: vec3<f32>, normal: vec3<f32>, eye_at: vec3<f32>, stored_fade: bool) -> LampAt {
    var at = LampAt(0u, vec3(0.0), 0.0, 1.0, 0.0, vec3(0.0), 0.0, 0.0, vec3(0.0), vec3(0.0), 0.0);
    at.record = lamp;
    let place = lamp_place(book, lamp);
    at.position = place.xyz;
    let to_light = at.position - position;
    let d2 = dot(to_light, to_light);
    at.radius = place.w;
    let inverse_range = 1.0 / (at.radius * at.radius);
    at.x2 = d2 * inverse_range;
    if at.x2 >= 1.0 {
        return at;
    }
    at.distance_to = sqrt(max(d2, 1e-4));
    at.to_lamp = to_light / at.distance_to;
    at.facing = dot(normal, at.to_lamp);
    if at.facing <= 0.0 {
        return at;
    }
    var fade = 0.0;
    if stored_fade {
        fade = lamp_fade(book, lamp);
    } else {
        fade = 1.0 - smoothstep(LAMP_FADE_FROM, LAMP_FADE_TO, length(at.position - eye_at) * sqrt(inverse_range));
    }
    if fade <= 0.0 {
        return at;
    }
    at.color = lamp_color(book, lamp) * lamp_brightness(book, lamp);
    var cone = 1.0;
    let spot_scale = lamp_spot_scale(book, lamp);
    if spot_scale > 0.0 {
        let spot = lamp_spot(book, lamp);
        cone = spot_cone(dot(-spot.xyz, at.to_lamp) * spot_scale + spot.w);
    }
    at.cone = cone * fade;
    at.shown = lamp_shown(at.color, at.x2, at.cone);
    at.share = dot(at.shown, LUMINANCE) * at.facing;
    return at;
}

// Free of vertex and view inputs, so fragment and compute shaders share it. `zones`: the BSP patch's two portal
// zones, 0 off the patches.
fn lamp_sum(book: Book, walk: vec2<u32>, lamps: u32, zones: vec2<u32>, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, rough: f32, flag: f32, eye_at: vec3<f32>, eye: vec3<f32>) -> LampLight {
@if(SUBGROUP_LAMPS) {
    // Walking the broadcast list lets the compiler load each lamp once a wave; the sum is unchanged.
    let lead = subgroupBroadcastFirst(walk);
    if subgroupAll(all(walk == lead)) {
        return lamp_walk(book, lead, lamps, zones, position, normal, ground, gloss, rough, flag, eye_at, eye);
    }
}
    return lamp_walk(book, walk, lamps, zones, position, normal, ground, gloss, rough, flag, eye_at, eye);
}

fn lamp_walk(book: Book, walk: vec2<u32>, lamps: u32, zones: vec2<u32>, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, rough: f32, flag: f32, eye_at: vec3<f32>, eye: vec3<f32>) -> LampLight {
    var sum = no_lamps();
    let sized = min(f32((modern_bits(flag) >> LAMP_SIZE_SHIFT) & 15u) / LAMP_SIZE_TOP, 1.0);
    let atlas = atlas_lamps(book);
    let zoned = all(zones != vec2(0u));
    let eye_state = states_eye(book);
    let stored_fade = eye_state.w == 1.0 && all(eye_state.xyz == eye_at);
    var last_owner = 0xffffffffu;
    var last_shadow = 1.0;
    var brightest = 0.0;
    for (var i = 0u; i < min(walk.y, lamps); i++) {
        let record = list_word(book, walk.x + i);
        if record >= lamps {
            continue;
        }
        if zoned && !lamp_reaches(book, lamps, record, zones) {
            continue;
        }
        let lamp = lamp_at(book, record, position, normal, eye_at, stored_fade);
        if lamp.share < LAMP_SMALLEST {
            continue;
        }
        brightest = max(brightest, lamp.share);
        var shadow = saturate(lamp.facing / SUN_FACING_FADE);
        if shadow <= 0.0 {
            continue;
        }
        if atlas && lamp.share >= UNSEEN_SHARE * brightest {
            let owner = lamp_shadow(book, lamp.record).owner;
            // The lamps of one fixture share one shadow: the lamp before in the list may have read it already.
            if owner != last_owner {
                last_shadow = cube_atlas_shadow(book, owner, position, ground);
                last_owner = owner;
            }
            shadow *= last_shadow;
        }
        sum.diffuse += lamp.shown * (lamp.facing * shadow);
        if shadow <= 0.0 || !(gloss && lamp.share >= LAMP_GLOSS_FROM) {
            continue;
        }
        // A lamp without a corona has a source size of exactly this share, so the mix leaves it unchanged.
        let source = mix(lamp.radius * LAMP_SOURCE_SHARE, lamp_source_size(book, lamp.record), sized);
        let a = saturate(rough * rough + source / (2.0 * lamp.distance_to));
        add_gloss(&sum, lamp.color, lamp.x2, lamp.cone, shadow, lamp.facing, lamp.to_lamp, normal, eye, a);
    }
    sum.unshadowed = select(vec3(0.0), sum.diffuse, !atlas);
    return sum;
}

fn lamp_shown(color: vec3<f32>, x2: f32, cone: f32) -> vec3<f32> {
    return sqrt(color) * (lamp_radial(sqrt(x2), x2) * cone);
}

fn add_lamp(sum: ptr<function, LampLight>, shown: vec3<f32>, color: vec3<f32>, x2: f32, cone: f32, shadow: f32, facing: f32, to_lamp: vec3<f32>, normal: vec3<f32>, eye: vec3<f32>, gloss: bool, a: f32) {
    (*sum).diffuse += shown * (shadow * facing);
    if gloss {
        add_gloss(sum, color, x2, cone, shadow, facing, to_lamp, normal, eye, a);
    }
}

fn add_gloss(sum: ptr<function, LampLight>, color: vec3<f32>, x2: f32, cone: f32, shadow: f32, facing: f32, to_lamp: vec3<f32>, normal: vec3<f32>, eye: vec3<f32>, a: f32) {
    let window = saturate(1.0 - x2 * x2);
    // The highlight squares the display-light cone here, so a spot's gloss ends where its pool does.
    let attenuation = LAMP_ENERGY * LAMP_CORE_SQUARED / max(x2, LAMP_CORE_SQUARED) * window * window * cone * cone;
    let highlight = color * (attenuation * shadow) * ggx(normal, to_lamp, eye, facing, a, vec3(1.0));
    let halfway = to_lamp + eye;
    (*sum).specular += highlight;
    (*sum).specular_edge += highlight * fresnel_five(saturate(dot(eye, halfway * inverseSqrt(max(dot(halfway, halfway), 1e-12)))));
}
