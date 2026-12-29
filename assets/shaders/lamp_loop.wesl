import package::p2_render::modern_base::{LUMINANCE, LampLight, fresnel_five, ggx};
import package::p2_render::shadow_common::SUN_FACING_FADE;
import package::p2_render::lamp_falloff::{lamp_radial, spot_cone};
import package::p2_render::lamp_book::{Book, lamp_color, lamp_fade_brightness, lamp_place, lamp_reaches, lamp_shadow, lamp_source_size, lamp_spot, lamp_spot_scale, list_word, states_eye};
import package::p2_render::lamp_tiles::cube_atlas_shadow;

fn no_lamps() -> LampLight {
    return LampLight(vec3(0.0), vec3(0.0), vec3(0.0));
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
    let state = lamp_fade_brightness(book, lamp);
    if state.y == 0.0 {
        return at;
    }
    var fade = state.x;
    if !stored_fade {
        fade = 1.0 - smoothstep(LAMP_FADE_FROM, LAMP_FADE_TO, length(at.position - eye_at) * sqrt(inverse_range));
    }
    if fade <= 0.0 {
        return at;
    }
    var cone = 1.0;
    let spot_scale = lamp_spot_scale(book, lamp);
    if spot_scale > 0.0 {
        let spot = lamp_spot(book, lamp);
        cone = spot_cone(dot(-spot.xyz, at.to_lamp) * spot_scale + spot.w);
    }
    if cone == 0.0 {
        return at;
    }
    at.color = lamp_color(book, lamp) * state.y;
    at.cone = cone * fade;
    at.shown = lamp_shown(at.color, at.x2, at.cone);
    at.share = dot(at.shown, LUMINANCE) * at.facing;
    return at;
}

fn lamp_sum(book: Book, walk: vec2<u32>, lamps: u32, zones: vec2<u32>, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, rough: f32, flag: u32, eye_at: vec3<f32>, eye: vec3<f32>) -> LampLight {
@if(SUBGROUP_LAMPS) {
    let lead = subgroupBroadcastFirst(walk);
    if subgroupAll(all(walk == lead)) {
        return lamp_walk(book, lead, lamps, zones, position, normal, ground, gloss, rough, flag, eye_at, eye);
    }
}
    return lamp_walk(book, walk, lamps, zones, position, normal, ground, gloss, rough, flag, eye_at, eye);
}

fn lamp_walk(book: Book, walk: vec2<u32>, lamps: u32, zones: vec2<u32>, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, rough: f32, flag: u32, eye_at: vec3<f32>, eye: vec3<f32>) -> LampLight {
    if walk.y == 0u || lamps == 0u {
        return no_lamps();
    }
    var sum = no_lamps();
    let sized = min(f32((flag >> LAMP_SIZE_SHIFT) & 15u) / LAMP_SIZE_TOP, 1.0);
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
        if lamp.share >= UNSEEN_SHARE * brightest {
            let owner = lamp_shadow(book, lamp.record).owner;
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
        let source = mix(lamp.radius * LAMP_SOURCE_SHARE, lamp_source_size(book, lamp.record), sized);
        let a = saturate(rough * rough + source / (2.0 * lamp.distance_to));
        add_gloss(&sum, lamp.color, lamp.x2, lamp.cone, shadow, lamp.facing, lamp.to_lamp, normal, eye, a);
    }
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
    let attenuation = LAMP_ENERGY * LAMP_CORE_SQUARED / max(x2, LAMP_CORE_SQUARED) * window * window * cone * cone;
    let highlight = color * (attenuation * shadow) * ggx(normal, to_lamp, eye, facing, a, vec3(1.0));
    let halfway = to_lamp + eye;
    (*sum).specular += highlight;
    (*sum).specular_edge += highlight * fresnel_five(saturate(dot(eye, halfway * inverseSqrt(max(dot(halfway, halfway), 1e-12)))));
}
