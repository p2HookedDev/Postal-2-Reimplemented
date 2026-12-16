import bevy_pbr::render::mesh_view_bindings::view;
import package::p2_render::screen_reads::{SCREEN_SUN_FROM, SCREEN_SUN_PIXELS};
import package::p2_render::sun_levels::{LevelSource, share_records};
import package::p2_render::sun_shadow::{ROOFED_SKY, casts_shadow, sun_found, sun_hold, sun_index, world_lookup};

@group(1) @binding(0) var depth: texture_depth_2d;
@group(1) @binding(1) var normals: texture_2d<f32>;
@group(1) @binding(6) var mask: texture_storage_2d<rgba32float, write>;
@group(1) @binding(7) var<storage, read_write> movers_seen: atomic<u32>;

struct SunNode {
    plane: vec4<f32>,
    next: vec4<u32>,
}

@group(1) @binding(10) var<storage> sun_nodes: array<SunNode>;

// Matches `lamps/shadow_mask.rs`.
const GROUP_SIDE: u32 = 8u;
// Matches `lamps/sun_leaves.rs`.
const LEAF: u32 = 0x80000000u;
const SUNLIT: u32 = 1u;
const LEAF_LIFT: f32 = 2.0;

var<workgroup> suns: array<array<u32, GROUP_SIDE>, GROUP_SIDE>;
var<workgroup> group_movers: atomic<u32>;

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn shade(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>, @builtin(local_invocation_index) invocation: u32) {
    share_records(LevelSource(0u, 0u), invocation, GROUP_SIDE * GROUP_SIDE);
    if invocation == 0u {
        atomicStore(&group_movers, 0u);
    }
    workgroupBarrier();
    let size = textureDimensions(depth);
    if all(id.xy == vec2(0u)) {
        textureStore(mask, vec2(0u, 0u), vec4(1.0, 0.0, 0.0, 0.0));
        textureStore(mask, vec2(1u, 0u), view.clip_from_world[0]);
        textureStore(mask, vec2(2u, 0u), view.clip_from_world[3]);
    }
    let inside = all(id.xy < size);
    var sun = 0u;
    if inside {
        sun = sun_bytes(id.xy);
    }
    suns[local.y][local.x] = sun;
    workgroupBarrier();
    if invocation == 0u && atomicLoad(&group_movers) != 0u {
        atomicOr(&movers_seen, 1u);
    }
    if inside && local.y % SCREEN_SUN_PIXELS == 0u {
        let rows = vec4(suns[local.y][local.x], suns[local.y + 1u][local.x], suns[local.y + 2u][local.x], suns[local.y + 3u][local.x]);
        textureStore(mask, vec2(id.x, SCREEN_SUN_FROM + id.y / SCREEN_SUN_PIXELS), vec4<f32>(rows));
    }
}

fn sun_bytes(pixel: vec2<u32>) -> u32 {
    let z = textureLoad(depth, pixel, 0);
    let packed = textureLoad(normals, pixel, 0);
    if z <= 0.0 {
        return 0u;
    }
    let sun = sun_index();
    let position = pixel_position(pixel, z);
    let normal = normalize(packed.xyz * 2.0 - 1.0);
    let hold = sun_hold(LevelSource(0u, 0u), sun, vec4(position, 1.0), normal, vec2<f32>(pixel) + 0.5, world_lookup());
    if hold.movers_read {
        atomicStore(&group_movers, 1u);
    }
    var held = hold.held;
    // Without shadow maps a leaf whose stored light list holds no sun stays as dark as a roofed room under them.
    if sun_found(sun) && !casts_shadow(sun) && !leaf_sunlit(position + normal * LEAF_LIFT) {
        held = vec3(0.0, 0.0, ROOFED_SKY);
    }
    let bytes = vec3<u32>(round(saturate(held) * 255.0));
    return bytes.x | (bytes.y << 8u) | (bytes.z << 16u);
}

fn leaf_sunlit(point: vec3<f32>) -> bool {
    var index = 0u;
    for (var step = 0u; step < arrayLength(&sun_nodes); step++) {
        let node = sun_nodes[index];
        let next = node.next[select(1u, 0u, dot(node.plane.xyz, point) >= node.plane.w)];
        if (next & LEAF) != 0u {
            return (next & SUNLIT) != 0u;
        }
        if next >= arrayLength(&sun_nodes) {
            return true;
        }
        index = next;
    }
    return true;
}

fn pixel_position(pixel: vec2<u32>, z: f32) -> vec3<f32> {
    let uv = (vec2<f32>(pixel) + 0.5 - view.viewport.xy) / view.viewport.zw;
    let seen = view.world_from_clip * vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, z, 1.0);
    return seen.xyz / seen.w;
}
