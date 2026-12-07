struct Chunk {
    center: vec3<f32>,
    bucket: u32,
    half_size: vec3<f32>,
    instance: u32,
    first_index: u32,
    index_count: u32,
    base_vertex: i32,
    flags: u32,
    zones: array<u32, 8>,
}

struct DrawArgs {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

struct CullView {
    planes: array<vec4<f32>, 6>,
    first_args: u32,
    first_count: u32,
    casters_only: u32,
    view_volumes: u32,
    seen_zones: array<vec4<u32>, 2>,
}

const CASTS: u32 = 1u;
const ZONED: u32 = 2u;
const UNDRAWN: u32 = 4u;
// A floor or wall flush with a portal lies on its volume's plane; rounding must not put it outside.
const VOLUME_SLACK: f32 = 1.0;

@group(0) @binding(0) var<storage> chunks: array<Chunk>;
@group(0) @binding(1) var<storage> bucket_firsts: array<u32>;
@group(0) @binding(2) var<storage, read_write> args: array<DrawArgs>;
@group(0) @binding(3) var<storage, read_write> counts: array<atomic<u32>>;
@group(0) @binding(4) var<uniform> view: CullView;
@group(0) @binding(5) var<storage> zone_sets: array<vec4<u32>>;
@group(0) @binding(6) var<storage> zone_planes: array<vec4<f32>>;

fn touches(volume: vec4<u32>, center: vec3<f32>, half_size: vec3<f32>) -> bool {
    for (var i = volume.x; i < volume.x + volume.y; i++) {
        let plane = zone_planes[i];
        if dot(plane.xyz, center) + dot(abs(plane.xyz), half_size) + plane.w < 0.0 {
            return false;
        }
    }
    return true;
}

fn wholly_inside(volume: vec4<u32>, center: vec3<f32>, half_size: vec3<f32>) -> bool {
    for (var i = volume.x; i < volume.x + volume.y; i++) {
        let plane = zone_planes[i];
        if dot(plane.xyz, center) - dot(abs(plane.xyz), half_size) + plane.w < 0.0 {
            return false;
        }
    }
    return true;
}

fn seen_in_zone(zone: u32, center: vec3<f32>, half_size: vec3<f32>) -> bool {
    let header = zone_sets[zone];
    var inside = false;
    for (var i = header.x; i < header.x + header.y && !inside; i++) {
        inside = touches(zone_sets[i], center, half_size);
    }
    if !inside {
        return false;
    }
    for (var i = header.z; i < header.z + header.w; i++) {
        if wholly_inside(zone_sets[i], center, half_size) {
            return false;
        }
    }
    return true;
}

fn zone_seen(index: u32) -> bool {
    let chunk = &chunks[index];
    let half_size = (*chunk).half_size + VOLUME_SLACK;
    for (var word = 0u; word < 8u; word++) {
        var bits = (*chunk).zones[word] & view.seen_zones[word >> 2u][word & 3u];
        while bits != 0u {
            if view.view_volumes == 0u || seen_in_zone(word * 32u + firstTrailingBit(bits), (*chunk).center, half_size) {
                return true;
            }
            bits &= bits - 1u;
        }
    }
    return false;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&chunks) {
        return;
    }
    let chunk = &chunks[id.x];
    if view.casters_only != 0u && ((*chunk).flags & CASTS) == 0u {
        return;
    }
    if view.casters_only == 0u && ((*chunk).flags & UNDRAWN) != 0u {
        return;
    }
    for (var i = 0u; i < 6u; i++) {
        let plane = view.planes[i];
        if dot(plane.xyz, (*chunk).center) + dot(abs(plane.xyz), (*chunk).half_size) + plane.w < 0.0 {
            return;
        }
    }
    if ((*chunk).flags & ZONED) != 0u && !zone_seen(id.x) {
        return;
    }
    let slot = atomicAdd(&counts[view.first_count + (*chunk).bucket], 1u);
    args[view.first_args + bucket_firsts[(*chunk).bucket] + slot] = DrawArgs((*chunk).index_count, 1u, (*chunk).first_index, (*chunk).base_vertex, (*chunk).instance);
}
