@if(CLIP_DISTANCES) enable clip_distances;

// Matches `tile_record` in `lamps/atlas_draw.rs`; a sun square's view is orthographic, its `lamp.w` negative.
struct TileView {
    right: vec4<f32>,
    up: vec4<f32>,
    axis: vec4<f32>,
    lamp: vec4<f32>,
    terms: vec4<f32>,
    place: vec4<f32>,
}

struct Mask {
    cut: vec4<f32>,
    uv_u: vec4<f32>,
    uv_v: vec4<f32>,
}

struct Body {
    world_from_mesh: mat4x4<f32>,
    mask: Mask,
}

const TILE_BYTES: u32 = 96u;
const BODY_BYTES: u32 = 112u;
const MASK_BYTES: u32 = 48u;

@group(0) @binding(0) var<storage, read> tiles: array<TileView>;
@group(0) @binding(1) var<storage, read> bodies: array<Body>;
@group(0) @binding(2) var<storage, read> casts: array<vec2<u32>>;
@group(1) @binding(0) var<storage, read> joints: array<mat4x4<f32>>;
@group(1) @binding(1) var<storage, read> fixed_masks: array<Mask>;

struct Output {
    @builtin(position) clip: vec4<f32>,
    @location(0) from_lamp: vec3<f32>,
    @location(1) @interpolate(flat) depth_terms: vec2<f32>,
    @if(CLIP_DISTANCES) @builtin(clip_distances) inside: array<f32, 4>,
}

@if(CLIP_DISTANCES)
fn tile_bounds(clip: vec4<f32>) -> array<f32, 4> {
    return array(clip.w - clip.x, clip.w + clip.x, clip.w - clip.y, clip.w + clip.y);
}

@if(CLIP_DISTANCES)
fn in_atlas(clip: vec4<f32>, place: vec4<f32>) -> vec4<f32> {
    return vec4(clip.xy * place.xy + clip.w * place.zw, clip.zw);
}

fn placed(tile_at: u32, world: vec3<f32>) -> Output {
    let caster = tiles[tile_at];
    let from_lamp = world - caster.lamp.xyz;
    let along = dot(from_lamp, caster.axis.xyz) + caster.axis.w;
    var out: Output;
    out.clip = vec4(dot(from_lamp, caster.right.xyz), dot(from_lamp, caster.up.xyz), caster.terms.y * along + caster.terms.z, along);
    @if(CLIP_DISTANCES) {
        out.inside = tile_bounds(out.clip);
        out.clip = in_atlas(out.clip, caster.place);
    }
    out.from_lamp = from_lamp;
    out.depth_terms = vec2(caster.lamp.w, caster.terms.w);
    return out;
}

@vertex
fn rigid_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>) -> Output {
    return placed(casts[record].x, (bodies[casts[record].y].world_from_mesh * vec4(position, 1.0)).xyz);
}

@vertex
fn static_vertex(@builtin(instance_index) tile_at: u32, @location(0) position: vec3<f32>) -> Output {
    return placed(tile_at, position);
}

fn skinned(record: u32, position: vec3<f32>, joint_indices: vec4<u32>, joint_weights: vec4<f32>) -> Output {
    let first = u32(bodies[casts[record].y].mask.cut.y);
    let local = vec4(position, 1.0);
    let world = joint_weights.x * (joints[first + joint_indices.x] * local)
        + joint_weights.y * (joints[first + joint_indices.y] * local)
        + joint_weights.z * (joints[first + joint_indices.z] * local)
        + joint_weights.w * (joints[first + joint_indices.w] * local);
    return placed(casts[record].x, world.xyz);
}

@vertex
fn skinned_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>, @location(1) joint_indices: vec4<u32>, @location(2) joint_weights: vec4<f32>) -> Output {
    return skinned(record, position, joint_indices, joint_weights);
}

fn caster_depth(from_lamp: vec3<f32>, terms: vec2<f32>) -> vec4<f32> {
    return vec4(select(from_lamp.y, length(from_lamp) - terms.y, terms.x > 0.0) * terms.x, 0.0, 0.0, 1.0);
}

@fragment
fn fragment(@location(0) from_lamp: vec3<f32>, @location(1) @interpolate(flat) depth_terms: vec2<f32>) -> @location(0) vec4<f32> {
    return caster_depth(from_lamp, depth_terms);
}

@group(2) @binding(0) var image: texture_2d<f32>;
@group(2) @binding(1) var image_sampler: sampler;

struct MaskedOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) from_lamp: vec3<f32>,
    @location(1) @interpolate(flat) depth_terms: vec2<f32>,
    @location(2) uv: vec3<f32>,
    @location(3) @interpolate(flat) cutoff: f32,
    @if(CLIP_DISTANCES) @builtin(clip_distances) inside: array<f32, 4>,
}

fn masked(solid: Output, uv: vec2<f32>, mask: Mask) -> MaskedOutput {
    let u = mask.uv_u;
    let v = mask.uv_v;
    var out: MaskedOutput;
    out.clip = solid.clip;
    out.from_lamp = solid.from_lamp;
    out.depth_terms = solid.depth_terms;
    // Interpolate the divisor in z before dividing, as in the main pass.
    out.uv = vec3(dot(u.xyz, vec3(uv, 1.0)), dot(v.xyz, vec3(uv, 1.0)), 1.0 + u.w * uv.x + v.w * uv.y);
    out.cutoff = mask.cut.x;
    @if(CLIP_DISTANCES) {
        out.inside = solid.inside;
    }
    return out;
}

@vertex
fn rigid_masked_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>, @location(3) uv: vec2<f32>) -> MaskedOutput {
    return masked(placed(casts[record].x, (bodies[casts[record].y].world_from_mesh * vec4(position, 1.0)).xyz), uv, bodies[casts[record].y].mask);
}

@vertex
fn skinned_masked_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>, @location(1) joint_indices: vec4<u32>, @location(2) joint_weights: vec4<f32>, @location(3) uv: vec2<f32>) -> MaskedOutput {
    return masked(skinned(record, position, joint_indices, joint_weights), uv, bodies[casts[record].y].mask);
}

@vertex
fn static_masked_vertex(@builtin(instance_index) tile_at: u32, @location(0) position: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) mask_index: f32) -> MaskedOutput {
    return masked(placed(tile_at, position), uv, fixed_masks[u32(mask_index)]);
}

@fragment
fn masked_fragment(@location(0) from_lamp: vec3<f32>, @location(1) @interpolate(flat) depth_terms: vec2<f32>, @location(2) uv: vec3<f32>, @location(3) @interpolate(flat) cutoff: f32) -> @location(0) vec4<f32> {
    if textureSampleLevel(image, image_sampler, uv.xy / uv.z, 0.0).a < cutoff {
        discard;
    }
    return caster_depth(from_lamp, depth_terms);
}

fn tile_triangle(index: u32) -> vec4<f32> {
    return vec4(f32(index & 1u) * 4.0 - 1.0, f32(index >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@vertex
fn clear_vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return tile_triangle(index);
}

@if(CLIP_DISTANCES)
struct ClearOutput {
    @builtin(position) clip: vec4<f32>,
    @builtin(clip_distances) inside: array<f32, 4>,
}

@if(CLIP_DISTANCES)
@vertex
fn placed_clear_vertex(@builtin(vertex_index) index: u32, @builtin(instance_index) tile_at: u32) -> ClearOutput {
    let clip = tile_triangle(index);
    return ClearOutput(in_atlas(clip, tiles[tile_at].place), tile_bounds(clip));
}

@fragment
fn clear_fragment() -> @location(0) vec4<f32> {
    return vec4(65504.0);
}
