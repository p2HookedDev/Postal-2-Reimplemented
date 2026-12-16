import bevy_pbr::render::mesh_view_bindings::lights;
import package::p2_render::shadow_common::{ROOFED_SKY, SUN_FACING_FADE, ShadowLookup, held_lookup};
import package::p2_render::lamp_book::{Book, pool_serves_sun};
import package::p2_render::lamp_tiles::{atlas_sky, pool_sun};

const SKY_FACING_FADE: f32 = 0.1;

// Only a tag the sun carries in `modern.rs` as its cascade overlap, which no fill light has: it tells the sun from them.
const SUN_OVERLAP: f32 = 0.1;

fn is_sun(i: u32) -> bool {
    return abs(lights.directional_lights[i].cascades_overlap_proportion - SUN_OVERLAP) < 0.01;
}

fn sun_index() -> u32 {
    @if(!SKY_VIEW)
    for (var i = 0u; i < lights.n_directional_lights; i += 1u) {
        if is_sun(i) {
            return i;
        }
    }
    return lights.n_directional_lights;
}

fn has_sun() -> bool {
    return sun_found(sun_index());
}

fn sun_found(sun: u32) -> bool {
    return sun < lights.n_directional_lights;
}

// `known_sky`: the open sky where the caller holds it, else below 0.
fn sun_seen(book: Book, sun: u32, position: vec3<f32>, normal: vec3<f32>, lookup: ShadowLookup, known_sky: f32) -> vec3<f32> {
    var sky = select(lookup.sky, known_sky, known_sky >= 0.0);
    if !held_lookup(lookup) && known_sky < 0.0 {
        sky = atlas_sky(book, position, normal);
    }
    var shadow = 1.0;
    if sun_found(sun) && pool_serves_sun(book) && dot(normal, lights.directional_lights[sun].direction_to_light) > 0.0 {
        shadow = pool_sun(book, position, normal);
    }
    return sun_faced(sun, normal, vec3(shadow, shadow, mix(ROOFED_SKY, 1.0, sky)));
}

fn sun_faced(sun: u32, normal: vec3<f32>, held: vec3<f32>) -> vec3<f32> {
    if sun >= lights.n_directional_lights {
        return vec3(0.0, 1.0, held.z);
    }
    let facing = dot(normal, lights.directional_lights[sun].direction_to_light);
    if facing <= 0.0 {
        return vec3(0.0, 1.0, held.z);
    }
    return vec3(held.x * saturate(facing / SUN_FACING_FADE), mix(1.0, held.y, saturate(facing / SKY_FACING_FADE)), held.z);
}

fn sun_map_visibility(book: Book, sun: u32, position: vec3<f32>, normal: vec3<f32>) -> f32 {
    if !sun_found(sun) || !pool_serves_sun(book) {
        return 1.0;
    }
    return pool_sun(book, position, normal);
}
