struct Caster {
    right: vec4<f32>,
    up: vec4<f32>,
    axis: vec4<f32>,
    lamp: vec4<f32>,
    terms: vec4<f32>,
    world_from_mesh: mat4x4<f32>,
}

@group(0) @binding(0) var<storage, read> casters: array<Caster>;
@group(1) @binding(0) var<storage, read> joints: array<mat4x4<f32>>;

struct Output {
    @builtin(position) clip: vec4<f32>,
    @location(0) from_lamp: vec3<f32>,
    @location(1) @interpolate(flat) inverse_radius: f32,
}

fn placed(record: u32, world: vec3<f32>) -> Output {
    let caster = casters[record];
    let from_lamp = world - caster.lamp.xyz;
    let along = dot(from_lamp, caster.axis.xyz);
    var out: Output;
    out.clip = vec4(dot(from_lamp, caster.right.xyz) * caster.terms.x, dot(from_lamp, caster.up.xyz) * caster.terms.x, caster.terms.y * along + caster.terms.z, along);
    out.from_lamp = from_lamp;
    out.inverse_radius = caster.lamp.w;
    return out;
}

@vertex
fn rigid_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>) -> Output {
    return placed(record, (casters[record].world_from_mesh * vec4(position, 1.0)).xyz);
}

fn skinned(record: u32, position: vec3<f32>, joint_indices: vec4<u32>, joint_weights: vec4<f32>) -> Output {
    let first = u32(casters[record].terms.w);
    let local = vec4(position, 1.0);
    let world = joint_weights.x * (joints[first + joint_indices.x] * local)
        + joint_weights.y * (joints[first + joint_indices.y] * local)
        + joint_weights.z * (joints[first + joint_indices.z] * local)
        + joint_weights.w * (joints[first + joint_indices.w] * local);
    return placed(record, world.xyz);
}

@vertex
fn skinned_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>, @location(1) joint_indices: vec4<u32>, @location(2) joint_weights: vec4<f32>) -> Output {
    return skinned(record, position, joint_indices, joint_weights);
}

@fragment
fn fragment(in: Output) -> @location(0) vec4<f32> {
    return vec4(length(in.from_lamp) * in.inverse_radius, 0.0, 0.0, 1.0);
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
}

fn masked(record: u32, solid: Output, uv: vec2<f32>) -> MaskedOutput {
    return MaskedOutput(solid.clip, solid.from_lamp, solid.inverse_radius, uv, casters[record].axis.w);
}

@vertex
fn rigid_masked_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>, @location(3) uv: vec2<f32>) -> MaskedOutput {
    return masked(record, placed(record, (casters[record].world_from_mesh * vec4(position, 1.0)).xyz), uv);
}

@vertex
fn skinned_masked_vertex(@builtin(instance_index) record: u32, @location(0) position: vec3<f32>, @location(1) joint_indices: vec4<u32>, @location(2) joint_weights: vec4<f32>, @location(3) uv: vec2<f32>) -> MaskedOutput {
    return masked(record, skinned(record, position, joint_indices, joint_weights), uv);
}

@fragment
fn masked_fragment(in: MaskedOutput) -> @location(0) vec4<f32> {
    if textureSampleLevel(image, image_sampler, in.uv, 0.0).a < in.cutoff {
        discard;
    }
    return vec4(length(in.from_lamp) * in.inverse_radius, 0.0, 0.0, 1.0);
}

@vertex
fn clear_vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(index & 1u) * 4.0 - 1.0, f32(index >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn clear_fragment() -> @location(0) vec4<f32> {
    return vec4(1.0);
}
