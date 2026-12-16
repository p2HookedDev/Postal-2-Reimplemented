import package::p2_render::sun_shadow::{SHADOW_BIAS, SHADOW_NORMAL_OFFSET, ShadowLookup};
import package::p2_render::lamp_book::{Book, cell_slot, mover_aim, mover_tile};
import package::p2_render::lamp_tiles::{ATLAS_GUARD, DEPTH_STEP, cube_face, face_view, square_shadow};

const REACH_WIDENING: f32 = 1.4143;

fn direction_cell(from_lamp: vec3<f32>, side: u32) -> u32 {
    let face = cube_face(from_lamp);
    let seen = face_view(from_lamp, face);
    let at = min(vec2<u32>((seen.xy / seen.z * 0.5 + 0.5) * f32(side)), vec2(side - 1u));
    return (face * side + at.y) * side + at.x;
}

fn mover_tile_shadow(book: Book, at: u32, lit: f32, from_lamp: vec3<f32>, normal: vec3<f32>, lamp_radius: f32, distance_to: f32, tilt: f32, side: f32, lookup: ShadowLookup) -> f32 {
    let aim = mover_aim(book, at);
    let axis = aim.xyz;
    let along = dot(from_lamp, axis);
    let reach = along * aim.w * REACH_WIDENING;
    if along <= 0.0 || dot(from_lamp, from_lamp) - along * along > reach * reach {
        return lit;
    }
    let tile = mover_tile(book, at);
    if tile.fade <= 0.0 {
        return lit;
    }
    let right = tile.right;
    let up = tile.up;
    let size = tile.size;
    let texel_world = 2.0 * tile.tan_half * distance_to / size;
    let moved = from_lamp + normal * (texel_world * SHADOW_NORMAL_OFFSET * lookup.offset);
    let seen = vec3(dot(moved, right), dot(moved, up), dot(moved, axis));
    let span = (0.5 * size - ATLAS_GUARD) / tile.tan_half;
    if seen.z <= 0.0 || any(abs(seen.xy) * span > vec2(seen.z * (0.5 * size - 1.0))) {
        return lit;
    }
    let tilted = vec3(dot(normal, right), dot(normal, up), dot(normal, axis));
    let margin = texel_world * SHADOW_BIAS * (1.0 + 0.5 * tilt) * lookup.offset + distance_to * DEPTH_STEP;
    let shade = square_shadow(book, tile.corner, size, span, seen, tilted, lamp_radius, texel_world, margin, side, lookup);
    return min(lit, mix(1.0, shade, saturate(tile.fade)));
}

// `held`: first tile, tile count, slot of its cell starts, cells along a face edge (0: test all).
fn mover_shadow(book: Book, held: vec4<u32>, position: vec3<f32>, normal: vec3<f32>, lamp_position: vec3<f32>, lamp_radius: f32, distance_to: f32, tilt: f32, side: f32, lookup: ShadowLookup) -> f32 {
    let from_lamp = position - lamp_position;
    let listed = held.w > 0u;
    var first = held.x;
    var end = first + held.y;
    if listed {
        let cell = held.z + direction_cell(from_lamp, held.w);
        first = cell_slot(book, cell);
        end = cell_slot(book, cell + 1u);
    }
    var lit = 1.0;
    for (var slot = first; slot < end && lit > 0.0; slot++) {
        var tile = slot;
        if listed {
            tile = cell_slot(book, slot);
        }
        lit = mover_tile_shadow(book, tile, lit, from_lamp, normal, lamp_radius, distance_to, tilt, side, lookup);
    }
    return lit;
}
