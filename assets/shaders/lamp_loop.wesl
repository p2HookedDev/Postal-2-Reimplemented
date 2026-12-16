import package::p2_render::modern_base::{LUMINANCE, LampLight, fresnel_five, ggx, modern_bits};
import package::p2_render::shadow_common::{SUN_FACING_FADE, ShadowLookup};
import package::p2_render::lamp_falloff::{lamp_radial, spot_cone};
import package::p2_render::lamp_book::{Book, lamp_brightness, lamp_color, lamp_fade, lamp_place, lamp_reaches, lamp_shadow, lamp_source_size, lamp_spot, lamp_spot_scale, list_word, pool_params, states_eye};
import package::p2_render::lamp_tiles::{PixelShadow, owner_point, paged_shadow};
@if(SCREEN_LAMPS)
import package::p2_render::lamp_book::{ENTRY_CODE_SHIFT, code_visibility, entry_lamp, screen_word};
@if(DEBUG_VIEWS)
import package::p2_render::lamp_book::lamp_pages;
@if(CACHED_LAMPS)
import package::p2_render::lamp_book::ENTRY_WORDS;
@if(CACHED_LAMPS)
import package::p2_render::lamp_cache::{RETAIL_WALK, retail_lamp, retail_visibility};
@if(DEBUG_VIEWS)
import package::p2_render::lamp_tiles::{PagedLamp, page_view};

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
// A lamp under a tenth of the pixel's brightest lamp's light keeps a sharp edge: its penumbra does not show beside it.
const SEARCH_LEAST_SHARE: f32 = 0.1;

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

fn lamp_at(book: Book, lamp: u32, position: vec3<f32>, normal: vec3<f32>, eye_at: vec3<f32>, stored_fade: bool, slack: f32) -> LampAt {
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

// The strongest lamp at a point, for the debug views: its pool page as the lamp pages view shows it, and its shadow
// from the inline lookup and from the lamp screen (-1 where the screen holds none).
@if(DEBUG_VIEWS)
struct StrongestLamp {
    page: vec3<f32>,
    strength: f32,
    record: u32,
    shadow: f32,
    screen_shadow: f32,
}

@if(DEBUG_VIEWS)
var<private> strongest_lamp: StrongestLamp;

// The loop over one point's lamps, free of vertex and view inputs so a fragment and a compute shader can both call it.
// `walk`: a list in the lamp lists, its first word and length with z 0; or the pixel's lamp screen run, its first word
// and entry count, the bit of the pixel's list in the entries, and the pixel's place in its tile; or a light map's
// retail shadow entries, their first word and count with w RETAIL_WALK. `zones`: the portal
// zones on the pixel's BSP patch's two sides, 0 off the patches.
fn lamp_sum(book: Book, walk: vec4<u32>, lamps: u32, zones: vec2<u32>, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, rough: f32, flag: f32, lookup: ShadowLookup, eye_at: vec3<f32>, eye: vec3<f32>) -> LampLight {
@if(SUBGROUP_LAMPS) {
    // When every lane walks the same list or run, walking the broadcast copy lets the compiler load each lamp once a
    // wave. Same lamps in the same order: the sum is the same; the loop is bounded, so a helper lane cannot hang it.
    let lead = subgroupBroadcastFirst(walk.xyz);
    if subgroupAll(all(walk.xyz == lead)) {
        return lamp_walk(book, vec4(lead, walk.w), lamps, zones, position, normal, ground, gloss, rough, flag, lookup, eye_at, eye);
    }
}
    return lamp_walk(book, walk, lamps, zones, position, normal, ground, gloss, rough, flag, lookup, eye_at, eye);
}

fn lamp_walk(book: Book, walk: vec4<u32>, lamps: u32, zones: vec2<u32>, position: vec3<f32>, normal: vec3<f32>, ground: vec3<f32>, gloss: bool, rough: f32, flag: f32, lookup: ShadowLookup, eye_at: vec3<f32>, eye: vec3<f32>) -> LampLight {
    var sum = no_lamps();
    let sized = min(f32((modern_bits(flag) >> LAMP_SIZE_SHIFT) & 15u) / LAMP_SIZE_TOP, 1.0);
    let pool = pool_params(book);
    let paged = pool.on > 0.5;
@if(SCREEN_LAMPS)
    let screen = walk.z != 0u;
@else
    let screen = false;
@if(CACHED_LAMPS)
    let retail = walk.w == RETAIL_WALK;
@else
    let retail = false;
    let zoned = all(zones != vec2(0u));
@if(DEBUG_VIEWS)
    strongest_lamp = StrongestLamp(vec3(0.0), 0.0, 0u, 0.0, 0.0);
    let eye_state = states_eye(book);
    let stored_fade = eye_state.w == 1.0 && all(eye_state.xyz == eye_at);
    var last_owner = 0xffffffffu;
    var last_paged = 1.0;
    var brightest = 0.0;
    let footprint = distance(position, eye_state.xyz) * pool.footprint;
    for (var i = 0u; i < min(walk.y, lamps); i++) {
        var record = lamps;
@if(SCREEN_LAMPS)
        var code: u32;
        if screen {
@if(SCREEN_LAMPS) {
            let entry = screen_word(book, walk.x + i);
            record = entry_lamp(entry, walk.z, lamps);
            code = entry >> ENTRY_CODE_SHIFT;
}
        } else if retail {
@if(CACHED_LAMPS)
            record = retail_lamp(book, walk.x + ENTRY_WORDS * i);
        } else {
            record = list_word(book, walk.x + i);
        }
        if record >= lamps {
            continue;
        }
        if zoned && !lamp_reaches(book, lamps, record, zones) {
            continue;
        }
        let lamp = lamp_at(book, record, position, normal, eye_at, stored_fade, 0.0);
        if lamp.share < LAMP_SMALLEST {
            continue;
        }
        brightest = max(brightest, lamp.share);
        var shadow = saturate(lamp.facing / SUN_FACING_FADE);
        if shadow <= 0.0 {
            continue;
        }
        // A lamp screen entry's code holds its owner's shadow at this pixel, search gate and all.
        if screen {
@if(SCREEN_LAMPS)
            shadow *= code_visibility(book, walk.x + walk.y, code, walk.w);
        } else if retail {
@if(CACHED_LAMPS)
            shadow *= retail_visibility(book, walk.x + ENTRY_WORDS * i);
        } else if paged {
            let owner = lamp_shadow(book, lamp.record).owner;
            // The lamps of one fixture share one shadow: the lamp before in the list may have read it already.
            if owner != last_owner {
                last_paged = paged_shadow(book, owner_point(book, owner, position, ground, PixelShadow(footprint, lamp.share >= SEARCH_LEAST_SHARE * brightest, pool)), lookup);
                last_owner = owner;
            }
            shadow *= last_paged;
        }
        let lamp_gives = lamp.shown * (lamp.facing * shadow);
@if(DEBUG_VIEWS) {
        let strength = dot(lamp.shown, vec3(lamp.facing));
        if strength > strongest_lamp.strength {
            let owner = lamp_shadow(book, lamp.record).owner;
            let pages = lamp_pages(book, owner);
            let pixel = PixelShadow(footprint, lamp.share >= SEARCH_LEAST_SHARE * brightest, pool);
            let page = page_view(book, PagedLamp(pages.x, pages.y, lamp_place(book, owner).xyz, 0.0, 0.0, 0.0, false, 0.0), position, book.side, pixel);
            var looked_up = last_paged;
            if screen || retail {
                looked_up = paged_shadow(book, owner_point(book, owner, position, ground, pixel), lookup);
            }
            var drawn = -1.0;
@if(CACHED_LAMPS)
            if retail {
                drawn = retail_visibility(book, walk.x + ENTRY_WORDS * i);
            }
            strongest_lamp = StrongestLamp(page, strength, lamp.record, looked_up, drawn);
        }
}
        sum.diffuse += lamp_gives;
        if shadow <= 0.0 || !(gloss && lamp.share >= LAMP_GLOSS_FROM) {
            continue;
        }
        // A lamp without a corona has a source size of exactly this share, so the mix leaves it unchanged.
        let source = mix(lamp.radius * LAMP_SOURCE_SHARE, lamp_source_size(book, lamp.record), sized);
        let a = saturate(rough * rough + source / (2.0 * lamp.distance_to));
        add_gloss(&sum, lamp.color, lamp.x2, lamp.cone, shadow, lamp.facing, lamp.to_lamp, normal, eye, a);
    }
    sum.unshadowed = select(vec3(0.0), sum.diffuse, !paged);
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
