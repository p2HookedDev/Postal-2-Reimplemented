@if(CLIP_DISTANCES) enable clip_distances;

// Matches `page_record` in `lamps/mover_pass.rs`; `crop` narrows the face's view to one page and its apron, `place`
// is the page's slot in the whole target as a scale (xy) and an offset (zw) of clip space. A sun square's view is
// orthographic: its `axis` is w alone, its `right` and `up` take its half width, and its `lamp.w` is negative.
struct PageView {
    right: vec4<f32>,
    up: vec4<f32>,
    axis: vec4<f32>,
    lamp: vec4<f32>,
    terms: vec4<f32>,
    crop: vec4<f32>,
    place: vec4<f32>,
}

// Matches `body_record`: `cut` is the mask cutoff (x) and the first joint (y).
struct Body {
    world_from_mesh: mat4x4<f32>,
    cut: vec4<f32>,
}

const PAGE_BYTES: u32 = 112u;
const BODY_BYTES: u32 = 80u;

@group(0) @binding(0) var<storage, read> pages: array<PageView>;
@group(0) @binding(1) var<storage, read> bodies: array<Body>;
@group(0) @binding(2) var<storage, read> casts: array<vec2<u32>>;
@group(1) @binding(0) var<storage, read> joints: array<mat4x4<f32>>;

struct Output {
    @builtin(position) clip: vec4<f32>,
    @location(0) from_lamp: vec3<f32>,
    @location(1) @interpolate(flat) inverse_radius: f32,
    @if(CLIP_DISTANCES) @builtin(clip_distances) inside: array<f32, 4>,
}

@if(CLIP_DISTANCES)
fn page_bounds(clip: vec4<f32>) -> array<f32, 4> {
    return array(clip.w - clip.x, clip.w + clip.x, clip.w - clip.y, clip.w + clip.y);
}

@if(CLIP_DISTANCES)
fn in_atlas(clip: vec4<f32>, place: vec4<f32>) -> vec4<f32> {
    return vec4(clip.xy * place.xy + clip.w * place.zw, clip.zw);
}

fn placed(page: u32, world: vec3<f32>) -> Output {
    let caster = pages[page];
    let from_lamp = world - caster.lamp.xyz;
    let along = dot(from_lamp, caster.axis.xyz) + caster.axis.w;
    var out: Output;
    out.clip = vec4(dot(from_lamp, caster.right.xyz), dot(from_lamp, caster.up.xyz), caster.terms.y * along + caster.terms.z, along);
    out.clip = vec4((out.clip.xy - caster.crop.yz * along) * caster.crop.x, out.clip.zw);
    @if(CLIP_DISTANCES) {
        out.inside = page_bounds(out.clip);
        out.clip = in_atlas(out.clip, caster.place);
    }
    out.from_lamp = from_lamp;
    out.inverse_radius = caster.lamp.w;
    return out;
}

@vertex
fn rigid_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>) -> Output {
    return placed(casts[record].x, (bodies[casts[record].y].world_from_mesh * vec4(position, 1.0)).xyz);
}

@vertex
fn static_vertex(@builtin(instance_index) page: u32, @location(0) position: vec3<f32>) -> Output {
    return placed(page, position);
}

fn skinned(record: u32, position: vec3<f32>, joint_indices: vec4<u32>, joint_weights: vec4<f32>) -> Output {
    let first = u32(bodies[casts[record].y].cut.y);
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

// A lamp's page stores the caster's distance over the radius; a square's, its height under the square's anchor over
// the negative scale's units.
fn caster_depth(from_lamp: vec3<f32>, inverse_radius: f32) -> vec4<f32> {
    return vec4(select(from_lamp.y, length(from_lamp), inverse_radius > 0.0) * inverse_radius, 0.0, 0.0, 1.0);
}

@fragment
fn fragment(@location(0) from_lamp: vec3<f32>, @location(1) @interpolate(flat) inverse_radius: f32) -> @location(0) vec4<f32> {
    return caster_depth(from_lamp, inverse_radius);
}

// A masked section's image; a rigid caster binds an empty group 1, so both kinds find the image in group 2.
@group(2) @binding(0) var image: texture_2d<f32>;
@group(2) @binding(1) var image_sampler: sampler;

struct MaskedOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) from_lamp: vec3<f32>,
    @location(1) @interpolate(flat) inverse_radius: f32,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) cutoff: f32,
    @if(CLIP_DISTANCES) @builtin(clip_distances) inside: array<f32, 4>,
}

fn masked(solid: Output, uv: vec2<f32>, cutoff: f32) -> MaskedOutput {
    var out: MaskedOutput;
    out.clip = solid.clip;
    out.from_lamp = solid.from_lamp;
    out.inverse_radius = solid.inverse_radius;
    out.uv = uv;
    out.cutoff = cutoff;
    @if(CLIP_DISTANCES) {
        out.inside = solid.inside;
    }
    return out;
}

@vertex
fn rigid_masked_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>, @location(3) uv: vec2<f32>) -> MaskedOutput {
    return masked(placed(casts[record].x, (bodies[casts[record].y].world_from_mesh * vec4(position, 1.0)).xyz), uv, bodies[casts[record].y].cut.x);
}

@vertex
fn skinned_masked_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>, @location(1) joint_indices: vec4<u32>, @location(2) joint_weights: vec4<f32>, @location(3) uv: vec2<f32>) -> MaskedOutput {
    return masked(skinned(record, position, joint_indices, joint_weights), uv, bodies[casts[record].y].cut.x);
}

@vertex
fn static_masked_vertex(@builtin(instance_index) page: u32, @location(0) position: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) cutoff: f32) -> MaskedOutput {
    return masked(placed(page, position), uv, cutoff);
}

@fragment
fn masked_fragment(@location(0) from_lamp: vec3<f32>, @location(1) @interpolate(flat) inverse_radius: f32, @location(2) uv: vec2<f32>, @location(3) @interpolate(flat) cutoff: f32) -> @location(0) vec4<f32> {
    if textureSampleLevel(image, image_sampler, uv, 0.0).a < cutoff {
        discard;
    }
    return caster_depth(from_lamp, inverse_radius);
}

fn page_triangle(index: u32) -> vec4<f32> {
    return vec4(f32(index & 1u) * 4.0 - 1.0, f32(index >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@vertex
fn clear_vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return page_triangle(index);
}

@if(CLIP_DISTANCES)
struct ClearOutput {
    @builtin(position) clip: vec4<f32>,
    @builtin(clip_distances) inside: array<f32, 4>,
}

@if(CLIP_DISTANCES)
@vertex
fn placed_clear_vertex(@builtin(vertex_index) index: u32, @builtin(instance_index) page: u32) -> ClearOutput {
    let clip = page_triangle(index);
    return ClearOutput(in_atlas(clip, pages[page].place), page_bounds(clip));
}

@fragment
fn clear_fragment() -> @location(0) vec4<f32> {
    return vec4(1.0);
}
