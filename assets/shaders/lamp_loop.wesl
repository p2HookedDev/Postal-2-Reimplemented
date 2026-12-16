import package::p2_render::modern_base::{LUMINANCE, LampLight, fresnel_five, ggx, modern_bits};
import package::p2_render::sun_shadow::{SUN_FACING_FADE, ShadowLookup};
import package::p2_render::lamp_falloff::{lamp_radial, spot_cone};
import package::p2_render::lamp_book::{BOOK_SIZED, Book, lamp_brightness, lamp_color, lamp_detail_high, lamp_detail_low, lamp_fade, lamp_pages, lamp_place, lamp_source_size, lamp_spot, lamp_spot_scale, lamp_tile, list_word, states_eye, states_plain, states_pool};
import package::p2_render::lamp_tiles::{PagedLamp, cube_face, detail_face, page_shadow, plain_tile, shadow_tilt, tile_shadow};
@if(DEBUG_VIEWS)
import package::p2_render::lamp_tiles::{ATLAS_GUARD, face_view, page_view};
import package::p2_render::lamp_cache::CachedLamps;
@if(CACHED_LAMPS)
import package::p2_render::lamp_cache::{CACHED_GROUP, CACHED_LIT, VISIBLE_LEAST, cached_visibility};

fn no_lamps() -> LampLight {
    return LampLight(vec3(0.0), vec3(0.0), vec3(0.0), vec3(0.0), vec3(0.0));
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
    tile: u32,
    shown: vec3<f32>,
    share: f32,
}

fn lamp_at(book: Book, lamp: u32, position: vec3<f32>, normal: vec3<f32>, eye_at: vec3<f32>, stored_fade: bool, slack: f32) -> LampAt {
    var at = LampAt(0u, vec3(0.0), 0.0, 1.0, 0.0, vec3(0.0), 0.0, 0.0, vec3(0.0), 0u, vec3(0.0), 0.0);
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
    if at.facing <= -slack {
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
    at.tile = lamp_tile(book, lamp);
    var cone = 1.0;
    let spot_scale = lamp_spot_scale(book, lamp);
    if spot_scale > 0.0 {
        let spot = lamp_spot(book, lamp);
        cone = spot_cone(dot(-spot.xyz, at.to_lamp) * spot_scale + spot.w);
    }
    at.cone = cone * fade;
    at.shown = lamp_shown(at.color, at.x2, at.cone);
    at.share = dot(at.shown, LUMINANCE) * (at.facing + slack);
    return at;
}

fn lamp_walls(book: Book, lamp: LampAt, position: vec3<f32>, ground: vec3<f32>, tilt: f32, side: f32, unit: f32, lookup: ShadowLookup) -> f32 {
    let pages = lamp_pages(book, lamp.record);
    if pages.y > 0u && states_pool(book).w > 0.5 {
        let paged = page_shadow(book, PagedLamp(pages.x, pages.y, lamp.position, lamp.radius, lamp.distance_to), position, ground, tilt, side, lookup);
        if paged >= 0.0 {
            return paged;
        }
    }
    let face = cube_face(position - lamp.position);
    let detail = detail_face(lamp_detail_low(book, lamp.record), lamp_detail_high(book, lamp.record), face);
    let detailed = detail.z > 0.0;
    let tile = select(plain_tile(lamp.tile, unit), detail, detailed);
    var walled = 1.0;
    if tile.z > 0.0 {
        walled = tile_shadow(book, tile.xy, tile.z, face, !detailed, position, ground, lamp.position, lamp.radius, lamp.distance_to, tilt, side, lookup);
    }
    return walled;
}

// The strongest lamp's atlas texel at a point, for the lamp texels view: red plain face, green detail face, blue none;
// alternate texels darker, so the texel size shows.
@if(DEBUG_VIEWS)
var<private> lamp_texel: vec4<f32>;

// The strongest lamp's pool page at a point, for the lamp pages view.
@if(DEBUG_VIEWS)
var<private> lamp_page: vec4<f32>;

@if(DEBUG_VIEWS)
fn texel_shown(book: Book, lamp: LampAt, position: vec3<f32>, unit: f32) -> vec3<f32> {
    let from_lamp = position - lamp.position;
    let face = cube_face(from_lamp);
    let detail = detail_face(lamp_detail_low(book, lamp.record), lamp_detail_high(book, lamp.record), face);
    let detailed = detail.z > 0.0;
    let tile = select(plain_tile(lamp.tile, unit), detail, detailed);
    if tile.z <= 0.0 {
        return vec3(0.1, 0.2, 0.9);
    }
    var low = tile.xy;
    if !detailed {
        low += vec2(f32(face % 3u), f32(face / 3u)) * tile.z;
    }
    let seen = face_view(from_lamp, face);
    let at = low + 0.5 * tile.z + vec2(seen.x, -seen.y) / max(seen.z, 1e-4) * (0.5 * tile.z - ATLAS_GUARD);
    let even = ((i32(floor(at.x)) + i32(floor(at.y))) & 1) == 0;
    return select(vec3(0.8, 0.15, 0.1), vec3(0.15, 0.8, 0.1), detailed) * select(0.45, 1.0, even);
}

// The loop over one point's lamps, free of vertex and view inputs so a fragment and a compute shader can both call it.
fn lamp_sum(book: Book, list: vec2<u32>, lamps: u32, cached: CachedLamps, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, rough: f32, flag: f32, lookup: ShadowLookup, eye_at: vec3<f32>, eye: vec3<f32>) -> LampLight {
@if(SUBGROUP_LAMPS) {
    // When every lane walks the same list, walking the broadcast copy lets the compiler load each lamp once a wave.
    // Same lamps in the same order: the sum is the same; the loop is bounded, so a helper lane cannot hang it.
    let lead = subgroupBroadcastFirst(list);
    if subgroupAll(all(list == lead)) {
        return lamp_walk(book, lead, lamps, cached, position, normal, ground, gloss, rough, flag, lookup, eye_at, eye);
    }
}
    return lamp_walk(book, list, lamps, cached, position, normal, ground, gloss, rough, flag, lookup, eye_at, eye);
}

fn lamp_walk(book: Book, list: vec2<u32>, lamps: u32, cached: CachedLamps, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, rough: f32, flag: f32, lookup: ShadowLookup, eye_at: vec3<f32>, eye: vec3<f32>) -> LampLight {
    var sum = no_lamps();
    let sized = min(f32((modern_bits(flag) >> LAMP_SIZE_SHIFT) & 15u) / LAMP_SIZE_TOP, 1.0);
    let side = book.side;
    let unit = states_plain(book).x;
@if(CACHED_LAMPS)
    let from_cache = cached.found;
@else
    let from_cache = false;
@if(CACHED_LAMPS)
    var four = vec4(1.0);
@if(DEBUG_VIEWS) {
    lamp_texel = vec4(0.0);
    lamp_page = vec4(0.0);
}
    let eye_state = states_eye(book);
    let stored_fade = eye_state.w == 1.0 && all(eye_state.xyz == eye_at);
    let paged = states_pool(book).w > 0.5;
    for (var i = 0u; i < min(list.y, lamps); i++) {
        var visible = 1.0;
@if(CACHED_LAMPS) {
        if from_cache {
            if i % CACHED_GROUP == 0u {
                four = cached_visibility(cached, i / CACHED_GROUP);
            }
            visible = four[i % CACHED_GROUP];
            if visible < VISIBLE_LEAST {
                continue;
            }
        }
}
        // The patch cache saw only the plain faces: with the page pool on, its fully lit verdict is not trusted.
        var walls = !from_cache || paged;
@if(CACHED_LAMPS) {
        walls = walls || visible < CACHED_LIT;
}
        let record = list_word(book, list.x + i);
        if record >= lamps {
            continue;
        }
        let lamp = lamp_at(book, record, position, normal, eye_at, stored_fade, 0.0);
        if lamp.share < LAMP_SMALLEST {
            continue;
        }
        var shadow = saturate(lamp.facing / SUN_FACING_FADE);
        if shadow <= 0.0 {
            continue;
        }
        if unit >= 1.0 {
            let tilt = shadow_tilt(ground, lamp.to_lamp);
            var walled = visible;
            if walls {
                walled = lamp_walls(book, lamp, position, ground, tilt, side, unit, lookup);
            }
            shadow *= walled;
        }
        let lamp_gives = lamp.shown * (lamp.facing * shadow);
@if(DEBUG_VIEWS) {
        let strength = dot(lamp.shown, vec3(lamp.facing));
        if unit >= 1.0 && strength > lamp_texel.w {
            lamp_texel = vec4(texel_shown(book, lamp, position, unit), strength);
            let pages = lamp_pages(book, lamp.record);
            lamp_page = vec4(page_view(book, PagedLamp(pages.x, pages.y, lamp.position, lamp.radius, lamp.distance_to), position, side), strength);
        }
}
        sum.diffuse += lamp_gives;
        sum.unshadowed += select(vec3(0.0), lamp_gives, unit < 1.0);
        sum.cached += select(vec3(0.0), lamp_gives, from_cache && unit >= 1.0);
        if shadow <= 0.0 || !(gloss && lamp.share >= LAMP_GLOSS_FROM) {
            continue;
        }
        var source = lamp.radius * LAMP_SOURCE_SHARE;
        if sized > 0.0 && (lamp.tile & BOOK_SIZED) != 0u {
            source = mix(source, lamp_source_size(book, lamp.record), sized);
        }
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
    // The highlight squares the display-light cone here, so a spot's gloss ends where its pool does.
    let attenuation = LAMP_ENERGY * LAMP_CORE_SQUARED / max(x2, LAMP_CORE_SQUARED) * window * window * cone * cone;
    let highlight = color * (attenuation * shadow) * ggx(normal, to_lamp, eye, facing, a, vec3(1.0));
    let halfway = to_lamp + eye;
    (*sum).specular += highlight;
    (*sum).specular_edge += highlight * fresnel_five(saturate(dot(eye, halfway * inverseSqrt(max(dot(halfway, halfway), 1e-12)))));
}
