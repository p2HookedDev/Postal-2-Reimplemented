@if(!P2_PARTICLE_LEVELS && !BINDLESS)
import bevy_pbr::render::pbr_bindings;
@if(!P2_PARTICLE_LEVELS && BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

@if(P2_PARTICLE_LEVELS)
@group(3) @binding(5) var particle_levels: texture_2d<f32>;
@if(P2_PARTICLE_LEVELS)
@group(3) @binding(6) var particle_levels_sampler: sampler;
@if(LAMP_MASK_PASS)
@group(1) @binding(8) var pass_levels: texture_2d<f32>;
@if(LAMP_MASK_PASS)
@group(1) @binding(9) var pass_levels_sampler: sampler;

const HEADER_BLOCKS: u32 = 1u;
const RECORD_BLOCKS: u32 = 6u;
const WEIGHT_STEPS: f32 = 256.0;

@if(LAMP_MASK_PASS)
const SHARED_BLOCKS: u32 = HEADER_BLOCKS + 8u * RECORD_BLOCKS;
@if(LAMP_MASK_PASS)
var<workgroup> shared_records: array<vec4<f32>, SHARED_BLOCKS>;

struct LevelSource {
    texture: u32,
    sampling: u32,
}

struct LevelAtlas {
    source: LevelSource,
    size: vec2<u32>,
}

struct LevelRecord {
    clip_from_world: mat4x4<f32>,
    texel_size: f32,
    sky: bool,
    direction_to_light: vec3<f32>,
    corner: vec2<f32>,
    size: f32,
}

fn source_size(source: LevelSource) -> vec2<u32> {
@if(LAMP_MASK_PASS) {
    return textureDimensions(pass_levels);
}
@elif(P2_PARTICLE_LEVELS) {
    return textureDimensions(particle_levels);
}
@elif(BINDLESS) {
    return textureDimensions(bindless_textures_2d[source.texture]);
}
@else {
    return textureDimensions(pbr_bindings::depth_map_texture);
}
}

fn source_gather(source: LevelSource, uv: vec2<f32>) -> vec4<f32> {
@if(LAMP_MASK_PASS) {
    return textureGather(0, pass_levels, pass_levels_sampler, uv);
}
@elif(P2_PARTICLE_LEVELS) {
    return textureGather(0, particle_levels, particle_levels_sampler, uv);
}
@elif(BINDLESS) {
    return textureGather(0, bindless_textures_2d[source.texture], bindless_samplers_filtering[source.sampling], uv);
}
@else {
    return textureGather(0, pbr_bindings::depth_map_texture, pbr_bindings::depth_map_sampler, uv);
}
}

fn source_gather_bytes(source: LevelSource, uv: vec2<f32>) -> mat4x4<f32> {
@if(LAMP_MASK_PASS) {
    return mat4x4<f32>(
        textureGather(0, pass_levels, pass_levels_sampler, uv),
        textureGather(1, pass_levels, pass_levels_sampler, uv),
        textureGather(2, pass_levels, pass_levels_sampler, uv),
        textureGather(3, pass_levels, pass_levels_sampler, uv),
    );
}
@elif(P2_PARTICLE_LEVELS) {
    return mat4x4<f32>(
        textureGather(0, particle_levels, particle_levels_sampler, uv),
        textureGather(1, particle_levels, particle_levels_sampler, uv),
        textureGather(2, particle_levels, particle_levels_sampler, uv),
        textureGather(3, particle_levels, particle_levels_sampler, uv),
    );
}
@elif(BINDLESS) {
    return mat4x4<f32>(
        textureGather(0, bindless_textures_2d[source.texture], bindless_samplers_filtering[source.sampling], uv),
        textureGather(1, bindless_textures_2d[source.texture], bindless_samplers_filtering[source.sampling], uv),
        textureGather(2, bindless_textures_2d[source.texture], bindless_samplers_filtering[source.sampling], uv),
        textureGather(3, bindless_textures_2d[source.texture], bindless_samplers_filtering[source.sampling], uv),
    );
}
@else {
    return mat4x4<f32>(
        textureGather(0, pbr_bindings::depth_map_texture, pbr_bindings::depth_map_sampler, uv),
        textureGather(1, pbr_bindings::depth_map_texture, pbr_bindings::depth_map_sampler, uv),
        textureGather(2, pbr_bindings::depth_map_texture, pbr_bindings::depth_map_sampler, uv),
        textureGather(3, pbr_bindings::depth_map_texture, pbr_bindings::depth_map_sampler, uv),
    );
}
}

fn level_atlas(source: LevelSource) -> LevelAtlas {
    return LevelAtlas(source, source_size(source));
}

// Block b's 2x2 texels in the last two rows hold record floats 4b to 4b + 3 in gather lanes x to w.
fn loaded_block(atlas: LevelAtlas, block: u32) -> vec4<f32> {
    return atlas_quad(atlas, vec2(f32(2u * block + 1u), f32(atlas.size.y - 1u)));
}

fn record_block(atlas: LevelAtlas, block: u32) -> vec4<f32> {
@if(LAMP_MASK_PASS) {
    if block < SHARED_BLOCKS {
        return shared_records[block];
    }
}
    return loaded_block(atlas, block);
}

// Every invocation of the workgroup calls this, then a barrier, before any record is read.
@if(LAMP_MASK_PASS)
fn share_records(source: LevelSource, invocation: u32, invocations: u32) {
    let size = source_size(source);
    let atlas = LevelAtlas(source, size);
    for (var index = invocation; index < min(size.x / 2u, SHARED_BLOCKS); index += invocations) {
        shared_records[index] = loaded_block(atlas, index);
    }
}

fn level_count(atlas: LevelAtlas) -> u32 {
    if atlas.size.x <= 1u {
        return 0u;
    }
    return min(u32(record_block(atlas, 0u).x), (atlas.size.x / 2u - HEADER_BLOCKS) / RECORD_BLOCKS);
}

fn level_first(level: u32) -> u32 {
    return HEADER_BLOCKS + level * RECORD_BLOCKS;
}

// Texel size, kind (sky above 0.5), direction to the light x and y.
fn level_meta(atlas: LevelAtlas, level: u32) -> vec4<f32> {
    return record_block(atlas, level_first(level) + 4u);
}

fn level_rows_xy(atlas: LevelAtlas, level: u32) -> mat2x4<f32> {
    let first = level_first(level);
    return mat2x4<f32>(record_block(atlas, first), record_block(atlas, first + 1u));
}

fn level_xy(rows: mat2x4<f32>, position: vec4<f32>) -> vec2<f32> {
    return vec2(dot(rows[0], position), dot(rows[1], position));
}

fn level_record(atlas: LevelAtlas, level: u32) -> LevelRecord {
    let first = level_first(level);
    let rows = mat4x4<f32>(record_block(atlas, first), record_block(atlas, first + 1u), record_block(atlas, first + 2u), record_block(atlas, first + 3u));
    let info = record_block(atlas, first + 4u);
    let tail = record_block(atlas, first + 5u);
    return LevelRecord(transpose(rows), info.x, info.y > 0.5, vec3(info.zw, tail.x), tail.yz, tail.w);
}

fn level_local(record: LevelRecord, position: vec4<f32>) -> vec4<f32> {
    let clip = record.clip_from_world * position;
    if clip.w <= 0.0 {
        return vec4(0.0);
    }
    let ndc = clip.xyz / clip.w;
    if any(ndc.xy < vec2(-1.0)) || ndc.z < 0.0 || any(ndc > vec3(1.0)) {
        return vec4(0.0);
    }
    return vec4(ndc.xy * vec2(0.5, -0.5) + vec2(0.5), ndc.z, 1.0);
}

fn atlas_quad(atlas: LevelAtlas, at: vec2<f32>) -> vec4<f32> {
    let uv = at / vec2<f32>(atlas.size);
@if(SUN_LEVELS_PACKED) {
    let bytes = transpose(source_gather_bytes(atlas.source, uv));
    return vec4(
        bitcast<f32>(pack4x8unorm(bytes[0])),
        bitcast<f32>(pack4x8unorm(bytes[1])),
        bitcast<f32>(pack4x8unorm(bytes[2])),
        bitcast<f32>(pack4x8unorm(bytes[3])),
    );
}
@else {
    return source_gather(atlas.source, uv);
}
}

fn tap_at(record: LevelRecord, uv: vec2<f32>) -> vec4<f32> {
    let spot = clamp(uv * record.size - 0.5, vec2(0.0), vec2(record.size - 1.0 - 1.0 / WEIGHT_STEPS));
    let base = floor(spot);
    return vec4(record.corner + base + 1.0, floor((spot - base) * WEIGHT_STEPS) / WEIGHT_STEPS);
}

fn level_tap(atlas: LevelAtlas, record: LevelRecord, uv: vec2<f32>, depth: f32) -> f32 {
    let at = tap_at(record, uv);
    let lit = step(atlas_quad(atlas, at.xy), vec4(depth));
    return mix(mix(lit.w, lit.z, at.z), mix(lit.x, lit.y, at.z), at.w);
}

fn sky_tap(atlas: LevelAtlas, record: LevelRecord, uv: vec2<f32>, depth: f32) -> vec2<f32> {
    let at = tap_at(record, uv);
    let stored = atlas_quad(atlas, at.xy);
    let blend = at.zw;
    let corners = vec4((1.0 - blend.x) * blend.y, blend.x * blend.y, blend.x * (1.0 - blend.y), (1.0 - blend.x) * (1.0 - blend.y));
    let weights = corners * select(vec4(0.0), vec4(1.0), stored > vec4(0.0));
    return vec2(dot(step(stored, vec4(depth)), weights), dot(weights, vec4(1.0)));
}
