// Matches `shader_layers.rs` and `actor_light.rs`.

struct StageData {
    ops: vec4<u32>,
    args: vec4<u32>,
    u: vec4<f32>,
    v: vec4<f32>,
}

const LIGHT_1X: u32 = 1u;
const LIGHT_UNLIT: u32 = 2u;
const SWITCHABLE: u32 = 4u;

struct DecorationParams {
    color: u32,
    enabled: u32,
    fadeout_radius: vec2<f32>,
}

struct ShaderLayers {
    detail: vec4<f32>,
    specular: vec4<f32>,
    secondary_u: vec4<f32>,
    secondary_v: vec4<f32>,
    blend: vec4<f32>,
    decoration: DecorationParams,
    stage_count: u32,
    moving_row: u32,
    flags: u32,
    blend_cutoff: f32,
    factor: vec4<f32>,
    base_u: vec4<f32>,
    base_v: vec4<f32>,
    stages: array<StageData, 8>,
}

struct LayerIndices {
    data: u32,
    detail: u32,
    detail_sampler: u32,
    specular: u32,
    specular_sampler: u32,
    flat_specular: u32,
    flat_specular_sampler: u32,
    unused_107: u32,
    unused_108: u32,
    alpha_map: u32,
    alpha_map_sampler: u32,
    stages: array<u32, 16>,
    stage_cube: u32,
    stage_cube_sampler: u32,
    moving: u32,
    actor_lights: u32,
    unused_131: u32,
    unused_132: u32,
    unused_133: u32,
    unused_134: u32,
    modern_flags: u32,
    lamp_book: u32,
    lamp_lists: u32,
    lamp_states: u32,
    decal_bins: u32,
}

struct HardwareLight {
    position: vec4<f32>,
    direction: vec3<f32>,
    kind: u32,
    color: vec4<f32>,
    attenuation: vec4<f32>,
}

struct Lighting {
    ambient: vec3<f32>,
    count: u32,
    lights: array<HardwareLight, 8>,
}

// Mirrors ActorLightRecord in actor_light/records.rs.
struct ActorLightRecord {
    lighting: Lighting,
    overlay: u32,
    reach: f32,
    free: f32,
    glow: f32,
}

struct ActorLights {
    records: array<ActorLightRecord>,
}
