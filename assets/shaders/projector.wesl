import bevy_pbr::render::{
    pbr_bindings,
    pbr_types::{PbrInput, STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT, STANDARD_MATERIAL_FLAGS_UNLIT_BIT},
    clustered_forward,
    clustered_forward::ClusterableObjectIndexRanges,
    forward_io::VertexOutput,
    mesh_functions::get_tag,
    mesh_view_bindings,
};
@if(BINDLESS)
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};
@if(BINDLESS)
import bevy_pbr::render::{mesh_bindings::mesh, pbr_bindings::material_indices};
import bevy_pbr::decal::clustered::get_view_z;
import package::p2_render::modern_base::LUMINANCE;
import package::p2_render::color::{BLOOD_BODY, BLOOD_SIGMA, blood_body, to_display, to_linear};
import package::p2_render::lamp_shadow::{BOOK_WIDTH, Book, DECAL_BINS_FROM_END, book_of, book_texel};
import package::p2_render::noise::{pcg, shape_noise};

@if(HALF_FLOATS) enable f16;
@if(HALF_FLOATS) alias half = f16;
@else alias half = f32;

const PROJECTOR: u32 = 0x80000000u;
// `EProjectorBlending` (the material stage, tag bits 8..16).
const PB_MODULATE: u32 = 1u;
const PB_ALPHA_BLEND: u32 = 2u;
const PB_ADD: u32 = 3u;
// `EFrameBufferBlending` (tag bits 0..8).
const FB_OVERWRITE: u32 = 0u;
const FB_MODULATE: u32 = 1u;
const FB_ALPHA_BLEND: u32 = 2u;
const FB_ALPHA_MODULATE: u32 = 3u;
const FB_TRANSLUCENT: u32 = 4u;
const FB_DARKEN: u32 = 5u;
const FB_BRIGHTEN: u32 = 6u;
const FB_LIQUID: u32 = 7u;
// The alpha test bit; `AlphaRef` in bits 22..30.
const ALPHA_TEST: u32 = 0x200000u;
const TARGET_BSP: u32 = 0x10000u;
const TARGET_TERRAIN: u32 = 0x20000u;
const TARGET_ACTOR: u32 = 0x80000u;
const TARGET_MESH: u32 = 0xc0000u;
const TARGETS: u32 = 0xf0000u;
const ON_UNLIT: u32 = 0x100000u;
const TAGGED: u32 = 0x40000000u;
// `MeshTag` bits as `map/spawned.rs` `projector_mesh_tag` writes them.
const NO_PROJECTORS: u32 = 1u;
const ATTACHED: u32 = 2u;
const STATIC_MESH: u32 = 4u;
const MOVER: u32 = 8u;
const ON_MOVER: u32 = 0x80u;
// Blood drying in bits 3..7, fading in bits 10..15, 0 = as retail; matches `map/decal_aging.rs` and `render/wounds.rs`.
const DRY_SHIFT: u32 = 3u;
const DRY_MASK: u32 = 0xfu;
const FADE_SHIFT: u32 = 10u;
const FADE_MASK: u32 = 0x1fu;
const WOUND: u32 = 0x8000u;
const DRY_TINT: vec3<f32> = vec3(0.6, 0.42, 0.36);
const LUMA: vec3<f32> = vec3(0.2126, 0.7152, 0.0722);

fn section_target(instance_index: u32, kind: u32) -> u32 {
    let tag = get_tag(instance_index);
    if (tag & NO_PROJECTORS) != 0u {
        return 0u;
    }
    var surface = kind;
    if (tag & STATIC_MESH) != 0u {
        surface = TARGET_MESH;
    }
    if (tag & ATTACHED) != 0u {
        surface |= TAGGED;
    }
    if (tag & MOVER) != 0u {
        surface |= ON_MOVER;
    }
    return surface;
}

fn mesh_target(instance_index: u32) -> u32 {
    return section_target(instance_index, TARGET_MESH);
}

fn actor_target(instance_index: u32) -> u32 {
    return section_target(instance_index, TARGET_ACTOR);
}

fn cluster_ranges(pbr_input: PbrInput) -> ClusterableObjectIndexRanges {
@if(SKY_VIEW) {
    var none: ClusterableObjectIndexRanges;
    return none;
}
@if(!SKY_VIEW) {
    let view_z = get_view_z(pbr_input.world_position.xyz);
    let cluster_index = clustered_forward::view_fragment_cluster_index(pbr_input.frag_coord.xy, view_z, pbr_input.is_orthographic);
    return clustered_forward::unpack_clusterable_object_index_ranges(cluster_index);
}
}

struct DecalList {
    book: Book,
    binned: i32,
    start: i32,
    end: i32,
    // Bit i: entry `first + i` holds this pixel; entries past the first 128 are tested as walked.
    first: i32,
    hits: vec4<u32>,
    pools: vec4<u32>,
}

const BIN_HEAD_TEXELS: u32 = 4u;
const BIN_LIST_TEXELS: u32 = 16u;
const BIN_LISTED_SPAN: u32 = 64u;

fn cluster_decals(book: Book, ranges: ClusterableObjectIndexRanges) -> DecalList {
@if(SKY_VIEW) {
    return DecalList(book, -1, 0, 0, 0, vec4(0u), vec4(0u));
}
@if(!SKY_VIEW) {
    let start = i32(ranges.first_decal_offset);
    return DecalList(book, -1, start, i32(ranges.last_clusterable_object_index_offset), start, vec4(0u), vec4(0u));
}
}

fn held_decals(list: DecalList, world: vec3<f32>) -> DecalList {
    var held = list;
@if(CLUSTERED_DECALS_ARE_USABLE) {
    var probe = decal_walk(list, world);
    let last = min(list.end, list.first + 128);
    // Four entries a round so loads overlap; a binned round is one book texel, entry `at` in component (at + 1) % 4.
    var at = list.first - select(0, (list.first + 1) % 4, list.binned >= 0);
    var decals = vec4(0);
    if at < last {
        decals = round_decals(list, at, last);
    }
    while at < last {
        let ats = vec4(at) + vec4(0, 1, 2, 3);
        let listed = (ats >= vec4(list.first)) & (ats < vec4(last));
        let tested = select(vec4(0), decals, listed);
        let local_x = decal_local(tested.x, world);
        let local_y = decal_local(tested.y, world);
        let local_z = decal_local(tested.z, world);
        let local_w = decal_local(tested.w, world);
        let inside = listed & !vec4(outside_box(local_x), outside_box(local_y), outside_box(local_z), outside_box(local_w));
        at += 4;
        if at < last {
            decals = round_decals(list, at, last);
        }
        hold_decal(&held, &probe, inside.x, ats.x, tested.x, local_x);
        hold_decal(&held, &probe, inside.y, ats.y, tested.y, local_y);
        hold_decal(&held, &probe, inside.z, ats.z, tested.z, local_z);
        hold_decal(&held, &probe, inside.w, ats.w, tested.w, local_w);
    }
}
    return held;
}

fn round_decals(list: DecalList, at: i32, last: i32) -> vec4<i32> {
    if list.binned >= 0 {
        return vec4<i32>(book_texel(list.book, u32(list.binned) + u32(at + 1) / 4u));
    }
    let ats = vec4<u32>(min(vec4(at) + vec4(0, 1, 2, 3), vec4(last - 1)));
    return vec4<i32>(vec4(
        clustered_forward::get_clusterable_object_id(ats.x),
        clustered_forward::get_clusterable_object_id(ats.y),
        clustered_forward::get_clusterable_object_id(ats.z),
        clustered_forward::get_clusterable_object_id(ats.w)
    ));
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn hold_decal(held: ptr<function, DecalList>, probe: ptr<function, DecalWalk>, inside: bool, at: i32, decal: i32, local: vec3<f32>) {
    if !inside {
        return;
    }
    take_decal(probe, decal, local);
    let bit = u32(at - (*held).first);
    let bits = select(vec4(0u), vec4(1u << (bit % 32u)), vec4(bit / 32u) == vec4(0u, 1u, 2u, 3u));
    (*held).hits |= bits;
    if pool_wanted(*probe, true, true) {
        (*held).pools |= bits;
    }
}

fn decal_list(in: VertexOutput, pbr_input: PbrInput, ranges: ClusterableObjectIndexRanges, binned: bool) -> DecalList {
    let world = pbr_input.world_position.xyz;
    let book = book_of(in);
    let clusters = cluster_decals(book, ranges);
    if !binned || clusters.end == clusters.start || book.size.x != BOOK_WIDTH || book.size.y < DECAL_BINS_FROM_END {
        return held_decals(clusters, world);
    }
    let head = (book.size.y - DECAL_BINS_FROM_END) * BOOK_WIDTH;
    // Loaded before the test, as `||` branches and would fetch them one after another.
    let grid = book_texel(book, head);
    let clip_x = book_texel(book, head + 1u);
    let clip_w = book_texel(book, head + 2u);
    if grid.w != 1.0 || any(clip_x != mesh_view_bindings::view.clip_from_world[0]) || any(clip_w != mesh_view_bindings::view.clip_from_world[3]) {
        return held_decals(clusters, world);
    }
    let tile = vec2<u32>(pbr_input.frag_coord.xy / grid.y);
    let start = head + BIN_HEAD_TEXELS + (tile.y * u32(grid.x) + tile.x) * BIN_LIST_TEXELS;
    let counts = book_texel(book, start).x;
    if counts < 0.0 {
        return held_decals(clusters, world);
    }
    let packed = u32(counts);
    let liquids = i32(packed / BIN_LISTED_SPAN);
    // The mask starts at entry 0, so pool walks skip unheld liquids too; a bin lists at most 63.
    return held_decals(DecalList(book, i32(start), liquids, i32(packed % BIN_LISTED_SPAN), 0, vec4(0u), vec4(0u)), world);
}

fn whole_list(list: DecalList) -> DecalList {
    if list.binned < 0 {
        return list;
    }
    return DecalList(list.book, list.binned, 0, list.end, list.first, list.hits, list.pools);
}

fn liquid_list(list: DecalList) -> DecalList {
    if list.binned < 0 {
        return list;
    }
    return DecalList(list.book, list.binned, 0, list.start, list.first, list.hits, list.pools);
}

fn listed_decal(list: DecalList, at: i32) -> i32 {
    if list.binned < 0 {
        return i32(clustered_forward::get_clusterable_object_id(u32(at)));
    }
    let entry = u32(at) + 1u;
    return i32(book_texel(list.book, u32(list.binned) + entry / 4u)[entry % 4u]);
}

struct DecalWalk {
    at: i32,
    decal: i32,
    base_color_texture_index: i32,
    normal_map_texture_index: i32,
    metallic_roughness_texture_index: i32,
    gradient_texture_index: i32,
    uv: vec2<f32>,
    depth: f32,
    tag: u32,
    world_position: vec3<f32>,
    axis: vec3<f32>,
    ahead_at: i32,
    ahead: i32,
}

fn decal_walk(list: DecalList, world: vec3<f32>) -> DecalWalk {
    return DecalWalk(list.start - 1, -1, -1, -1, -1, -1, vec2(0.0), 0.0, 0u, world, vec3(0.0), -1, -1);
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn decal_local(decal: i32, world: vec3<f32>) -> vec3<f32> {
    return (mesh_view_bindings::clustered_decals.decals[decal].local_from_world * vec4(world, 1.0)).xyz;
}

fn outside_box(local: vec3<f32>) -> bool {
    return any((local < vec3(-0.5)) | (local > vec3(0.5)));
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn decal_holds(walk: ptr<function, DecalWalk>, decal: i32, check: bool) -> bool {
    let local = decal_local(decal, (*walk).world_position);
    // Taken into a copy first, so the record's loads do not wait on the box test.
    var taken = *walk;
    take_decal(&taken, decal, local);
    if check && outside_box(local) {
        return false;
    }
    *walk = taken;
    return true;
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn take_decal(walk: ptr<function, DecalWalk>, decal: i32, local: vec3<f32>) {
    let m = mesh_view_bindings::clustered_decals.decals[decal].local_from_world;
    (*walk).decal = decal;
    (*walk).base_color_texture_index = i32(mesh_view_bindings::clustered_decals.decals[decal].base_color_texture_index);
    (*walk).normal_map_texture_index = i32(mesh_view_bindings::clustered_decals.decals[decal].normal_map_texture_index);
    (*walk).metallic_roughness_texture_index = i32(mesh_view_bindings::clustered_decals.decals[decal].metallic_roughness_texture_index);
    (*walk).gradient_texture_index = i32(mesh_view_bindings::clustered_decals.decals[decal].emissive_texture_index);
    (*walk).uv = local.xy * vec2(1.0, -1.0) + vec2(0.5);
    (*walk).depth = 0.5 - local.z;
    (*walk).tag = mesh_view_bindings::clustered_decals.decals[decal].tag;
    (*walk).axis = vec3(m[0].z, m[1].z, m[2].z);
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn next_decal(walk: ptr<function, DecalWalk>, list: DecalList, hits: vec4<u32>) -> bool {
    (*walk).at += 1;
    while (*walk).at < list.end {
        let bit = (*walk).at - list.first;
        let masked = bit >= 0 && bit < 128;
        var decal = (*walk).ahead;
        if masked {
            let bits = hits[bit / 32] >> u32(bit % 32);
            if bits == 0u {
                (*walk).at += 32 - bit % 32;
                continue;
            }
            let step = firstTrailingBit(bits);
            (*walk).at += i32(step);
            if (*walk).at != (*walk).ahead_at {
                decal = listed_decal(list, (*walk).at);
            }
            (*walk).ahead_at = -1;
            // Two shifts: WGSL takes the shift count mod 32, so one shift by 32 would keep the bits.
            let rest = (bits >> step) >> 1u;
            if rest != 0u {
                let next = (*walk).at + 1 + i32(firstTrailingBit(rest));
                if next < list.end {
                    (*walk).ahead_at = next;
                    (*walk).ahead = listed_decal(list, next);
                }
            }
        } else {
            decal = listed_decal(list, (*walk).at);
        }
        if decal_holds(walk, decal, !masked) {
            return true;
        }
        (*walk).at += 1;
    }
    return false;
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn decal_texel(index: i32, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(
        mesh_view_bindings::clustered_decal_textures[index],
        mesh_view_bindings::clustered_decal_sampler,
        uv,
        0.0
    );
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn decal_alpha_soft(index: i32, uv: vec2<f32>) -> f32 {
    return textureSampleLevel(mesh_view_bindings::clustered_decal_textures[index], mesh_view_bindings::clustered_decal_sampler, uv, 2.0).a;
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn faces_projector(axis: vec3<f32>, normal: vec3<f32>) -> bool {
    let direction = -normalize(axis);
    return dot(normalize(normal), direction) < -0.0001;
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn projector_texel(pbr_input: PbrInput, tag: u32, index: i32, axis: vec3<f32>, uv: vec2<f32>, surface: u32) -> vec4<f32> {
    let refused = vec4(-1.0);
    let wound = (tag & WOUND) != 0u && surface == 0u;
    if (tag & (PROJECTOR | 0x7u)) == (PROJECTOR | FB_LIQUID) {
        return refused;
    }
    if (tag & PROJECTOR) == 0u || index < 0 || ((tag & surface & TARGETS) == 0u && !wound) {
        return refused;
    }
    if (tag & TAGGED) != 0u && (surface & TARGET_MESH) != 0u && (surface & TAGGED) == 0u {
        return refused;
    }
    if (tag & ON_MOVER) != 0u && (surface & ON_MOVER) == 0u {
        return refused;
    }
    // Only BSP's unlit flag means retail's unlit; terrain and meshes are flagged unlit as they light themselves.
    if surface == TARGET_BSP && (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u && (tag & ON_UNLIT) == 0u {
        return refused;
    }
    if (surface == TARGET_BSP || (tag & WOUND) != 0u) && !faces_projector(axis, pbr_input.world_normal) {
        return refused;
    }
    let texel = decal_texel(index, uv);
    if (tag & ALPHA_TEST) != 0u && texel.a * 255.0 <= f32((tag >> 22u) & 0xffu) {
        return refused;
    }
    return texel;
}

fn unfaded(tag: u32) -> f32 {
    return 1.0 - f32((tag >> FADE_SHIFT) & FADE_MASK) / 31.0;
}

struct Pool {
    through: vec3<f32>,
    color: vec3<f32>,
    wet: f32,
    normal: vec3<f32>,
    roughness: f32,
    sheen: vec3<f32>,
    tint: vec3<f32>,
    glow: vec3<f32>,
    soak: f32,
    grain: f32,
}

// Constants here mirror `liquids/layer.rs` and `liquid_layer.wesl`: 128-texel slots, 8 a row.
const POOL_SIDE: f32 = 128.0;
const BLOOD_RECORD: f32 = 2.0;
const POOL_APRON: i32 = 2;
const POOL_SLOT_SIDE: i32 = 132;
const POOL_SLOTS_SIDE: u32 = 8u;
const POOL_TEXEL_UU: f32 = 2.0;
const POOL_FILM: f32 = 0.3;
const POOL_PASTE_FILM: f32 = 0.8;
const POOL_EDGE: f32 = 0.25;
const POOL_SOFT_UU: f32 = 0.25;
const POOL_RISE: f32 = 0.35;
const POOL_NO_FLOOR: f32 = 30000.0;
const POOL_LEAST_LEAN: f32 = 0.35;
const POOL_LEAN_FROM: f32 = 0.38;
const POOL_LEAN_TO: f32 = 0.55;
const POOL_FACE_SOFT: f32 = 0.05;
const POOL_LEAST_WEIGHT: f32 = 1e-3;
const POOL_WEIGHT_FROM: f32 = 0.05;
const POOL_WEIGHT_TO: f32 = 0.35;
const POOL_WARP_SIZE_UU: f32 = 16.0;
const POOL_WARP_UU: f32 = 2.5;
const POOL_GROUT_UU: f32 = 3.0;
const POOL_GROUT_FROM: f32 = 0.1;
const POOL_GROUT_DARK: f32 = 0.25;
const POOL_EVEN_TONE: f32 = 1.0;
const POOL_SOAK_UU: f32 = 0.6;
const POOL_REACH_UU: f32 = 8.0;
const POOL_WALL_TILE: u32 = 0x800000u;
const POOL_WALL_REACH_UU: f32 = 6.0;
const POOL_FACE_MATCH: f32 = 0.9;
const POOL_FLOW_PERIOD: f32 = 1.2;
const POOL_RIPPLE_UU: f32 = 5.0;
const POOL_RIPPLE: f32 = 0.15;
const POOL_RUNNING: f32 = 6.0;
const POOL_WALL_SLIDE: f32 = 0.3;
const POOL_RUN_DROP_UU: f32 = 24.0;
const POOL_RUN_FADE_UU: f32 = 6.0;
const POOL_RUN_FILM: f32 = 0.4;
const POOL_RUN_MOST_RISE: f32 = 0.15;
const POOL_CLIFF_UU: f32 = 5.0;
const POOL_SPILL_TEXELS: f32 = 3.0;
const SOAKED: f32 = 0.6;
const POOL_BLOOD: u32 = 3u;
const POOL_GAS: u32 = 1u;
const POOL_URINE: u32 = 2u;
const POOL_PUKE: u32 = 4u;
const POOL_BLOODY_PUKE: u32 = 5u;
const POOL_BLOODY_URINE: u32 = 7u;
const POOL_NAPALM: u32 = 8u;
const POOL_BLOODY_PUKE_SHARE: f32 = 0.6;
const POOL_BLOODY_URINE_SHARE: f32 = 0.25;
const POOL_PUKE_STAIN: f32 = 0.85;
const POOL_CHUNKS_FROM: f32 = 0.3;
const POOL_CHUNKS_TO: f32 = 0.75;
const POOL_PUKE_TEXTURE_FROM: f32 = 0.05;
const POOL_PUKE_TEXTURE_TO: f32 = 0.5;
const BLOOD_ROUGHNESS: f32 = 0.03;
const BLOOD_DRIED_ROUGHNESS: f32 = 0.7;
const BLOOD_RIM_DEPTH: f32 = 0.0015;
const BLOOD_DYE_UU: f32 = 1.25;
const BLOOD_RIM_TILT: f32 = 0.8;
const BLOOD_RIM_UU: f32 = 0.7;
const BLOOD_FRONT_RISE: f32 = 1.3;
const BLOOD_SOAK_UU: f32 = 1.0;
const BLOOD_SOAK: f32 = 0.5;
const BLOOD_STAIN_UU: f32 = 0.0006;
const SPLAT_SOAK_FRESH: f32 = 0.4;
const SPLAT_SOAK_DRIED: f32 = 0.1;
const SPLAT_LEAST_SLOPE: f32 = 0.05;
const BLOOD_SHEEN: vec3<f32> = vec3(0.75, 0.45, 0.41);
const BLOOD_LUMP_UU: f32 = 6.0;
const BLOOD_FINE_UU: f32 = 2.5;
const BLOOD_LUMP_SLOPE: f32 = 0.25;
const BLOOD_DRIFT: f32 = 6.0;
const BLOOD_NOISE_MEAN: vec4<f32> = vec4(0.5, 0.0, 0.0, 0.5);
const BLOOD_LUMP_FLOOR: f32 = 0.3;
const BLOOD_COVER: f32 = 3.0;
const BLOOD_RIM_RELIEF_UU: f32 = 1.0;
const BLOOD_LUMP_RELIEF_UU: f32 = 0.05;
const BLOOD_MOST_TILT: f32 = 0.35;
const BLOOD_GLOSS: f32 = 3.0;
const BLOOD_GLOSS_MEAN: f32 = 0.34;
const BLOOD_GLOSS_SPREAD: f32 = 1.4;
const BLOOD_WET_ROUGHNESS: f32 = 0.05;
const BLOOD_GLOSS_RANGE: f32 = 0.05;
const BLOOD_COLOUR_FIELD: f32 = 0.15;
const SPLAT_SEAM: f32 = 0.1;
const POOL_OIL_NM: f32 = 380.0;
const POOL_OIL_SPREAD_NM: f32 = 260.0;
const POOL_OIL: f32 = 0.3;
const POOL_GAS_DARK: f32 = 0.8;
const POOL_FIRE_BASE: f32 = 1024.0;
const POOL_FIRE_LEVELS: f32 = 31.0;
const POOL_EMBER: vec3<f32> = vec3(1.0, 0.22, 0.03);
const POOL_FLAME: vec3<f32> = vec3(1.0, 0.55, 0.14);
const POOL_FIRE_GLOW: f32 = 2.0;
const POOL_SCORCH_DARK: f32 = 0.75;
const POOL_SOOT: vec3<f32> = vec3(0.008, 0.007, 0.006);
const POOL_LUMP_UU: f32 = 5.0;
const POOL_LUMP_TILT: f32 = 0.5;
const POOL_CHUNK_UU: f32 = 3.2;
const POOL_BIT_UU: f32 = 1.3;
const POOL_CHUNKS: f32 = 0.55;
const POOL_CHUNK_RISE_UU: f32 = 0.5;
const POOL_CHUNK_DEPTH: f32 = 1.0;
const POOL_PUKE_BILE: vec3<f32> = vec3(0.17, 0.19, 0.03);
const POOL_PUKE_BEIGE: vec3<f32> = vec3(0.36, 0.28, 0.15);
const POOL_PUKE_ORANGE: vec3<f32> = vec3(0.30, 0.13, 0.03);
const POOL_PUKE_CARROT: vec3<f32> = vec3(0.55, 0.18, 0.03);
const POOL_PUKE_CORN: vec3<f32> = vec3(0.52, 0.40, 0.06);
const POOL_PUKE_BREAD: vec3<f32> = vec3(0.50, 0.42, 0.28);
const POOL_PUKE_GREEN: vec3<f32> = vec3(0.10, 0.14, 0.03);

// A pool's share vector holds gas, urine, puke and napalm; the rest that is not blood is gonorrhea.
const POOL_GAS_SIGMA: vec3<f32> = vec3(0.03, 0.08, 0.25);
const POOL_URINE_SIGMA: vec3<f32> = vec3(0.10, 0.33, 1.4);
const POOL_PUKE_SIGMA: vec3<f32> = vec3(1.5, 2.0, 4.0);
const POOL_NAPALM_SIGMA: vec3<f32> = vec3(0.8, 1.6, 3.0);
const POOL_GONORRHEA_SIGMA: vec3<f32> = vec3(1.0, 0.8, 2.5);
const POOL_URINE_BODY: vec3<f32> = vec3(0.02, 0.016, 0.0);
const POOL_PUKE_BODY: vec3<f32> = vec3(0.30, 0.24, 0.07);
const POOL_NAPALM_BODY: vec3<f32> = vec3(0.10, 0.06, 0.01);
const POOL_GONORRHEA_BODY: vec3<f32> = vec3(0.25, 0.28, 0.06);
const POOL_ROUGHNESS: vec4<f32> = vec4(0.02, 0.04, 0.35, 0.1);
const POOL_GONORRHEA_ROUGHNESS: f32 = 0.2;

fn no_pool(normal: vec3<f32>) -> Pool {
    return Pool(vec3(1.0), vec3(0.0), 0.0, normal, 1.0, vec3(1.0), vec3(1.0), vec3(0.0), 0.0, 0.5);
}

fn pool_blood(pool: Pool) -> f32 {
    return saturate((1.0 - pool.tint.g) / (1.0 - BLOOD_SHEEN.g));
}

fn pool_mirror(pool: Pool) -> f32 {
    let mirror = pool.wet * (1.0 - smoothstep(0.2, 0.5, pool.roughness));
    return select(mirror, BLOOD_RECORD + mirror, pool_blood(pool) > mix(0.35, 0.65, pool.grain));
}

fn pool_flame(ground: vec2<f32>, heat: f32) -> vec3<f32> {
    let t = mesh_view_bindings::globals.time;
    let n = pool_noise(ground / 7.0 + vec2(t * 0.7, -t * 1.9)) * 0.6 + pool_noise(ground / 2.5 - vec2(t * 2.3, t * 0.9)) * 0.4;
    let hot = heat * (0.45 + 1.1 * n);
    return mix(POOL_EMBER, POOL_FLAME, saturate(hot - 0.4)) * (POOL_FIRE_GLOW * hot);
}

fn thin_film(cos_v: f32, nm: f32) -> vec3<f32> {
    let cos_t = sqrt(1.0 - (1.0 - cos_v * cos_v) / 1.96);
    return 0.5 + 0.5 * cos(6.2831853 * 2.8 * nm * cos_t / vec3(650.0, 530.0, 450.0));
}

fn pool_way(c: vec2<f32>) -> vec2<f32> {
    let q = vec2<u32>(vec2<i32>(c)) * vec2(1597334673u, 3812015801u);
    let h = (q.x ^ q.y) * 1597334673u;
    let way = vec2(f32(h >> 20u), f32((h >> 8u) & 0xfffu)) - 2047.5;
    return way * inverseSqrt(dot(way, way));
}

fn pool_ramp(c: vec2<f32>, off: vec2<f32>) -> f32 {
    return dot(pool_way(c), off);
}

fn pool_noise(at: vec2<f32>) -> f32 {
    let p = at * 0.6;
    let i = floor(p);
    let f = p - i;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let low = mix(pool_ramp(i, f), pool_ramp(i + vec2(1.0, 0.0), f - vec2(1.0, 0.0)), u.x);
    let high = mix(pool_ramp(i + vec2(0.0, 1.0), f - vec2(0.0, 1.0)), pool_ramp(i + vec2(1.0, 1.0), f - vec2(1.0, 1.0)), u.x);
    return saturate(0.5 + mix(low, high, u.y));
}

fn pool_cell(c: vec2<f32>) -> vec4<f32> {
    var v = vec4<u32>(vec2<u32>(vec2<i32>(c)), 0x9e3779b9u, 0x85ebca6bu);
    v = v * 1664525u + 1013904223u;
    v.x += v.y * v.w;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v.w += v.y * v.z;
    v ^= v >> vec4(16u);
    v.x += v.y * v.w;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v.w += v.y * v.z;
    return vec4<f32>(v >> vec4(8u)) / 16777216.0;
}

fn pool_noise_slope(at: vec2<f32>) -> vec3<f32> {
    let p = at * 0.6;
    let i = floor(p);
    let f = p - i;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let ga = pool_way(i);
    let gb = pool_way(i + vec2(1.0, 0.0));
    let gc = pool_way(i + vec2(0.0, 1.0));
    let gd = pool_way(i + vec2(1.0, 1.0));
    let a = dot(ga, f);
    let b = dot(gb, f - vec2(1.0, 0.0));
    let c = dot(gc, f - vec2(0.0, 1.0));
    let d = dot(gd, f - vec2(1.0, 1.0));
    let twist = a - b - c + d;
    let value = 0.5 + a + u.x * (b - a) + u.y * (c - a) + u.x * u.y * twist;
    let slope = ga + u.x * (gb - ga) + u.y * (gc - ga) + u.x * u.y * (ga - gb - gc + gd) + du * vec2(b - a + u.y * twist, c - a + u.x * twist);
    let inside = select(0.0, 0.6, value > 0.0 && value < 1.0);
    return vec3(saturate(value), slope * inside);
}

struct BloodField {
    value: f32,
    slope: vec3<f32>,
    gloss: f32,
}

fn blood_noise(ground: vec2<f32>) -> vec4<f32> {
    let coarse = pool_noise_slope(ground / BLOOD_LUMP_UU + 13.0);
    let fine = pool_noise_slope(ground / BLOOD_FINE_UU + 41.0);
    return vec4(coarse * vec3(0.65, vec2(0.65 / BLOOD_LUMP_UU)) + fine * vec3(0.35, vec2(0.35 / BLOOD_FINE_UU)), fine.x);
}

fn blood_noise_blend(a: vec4<f32>, b: vec4<f32>, t: f32) -> vec4<f32> {
    return BLOOD_NOISE_MEAN + ((1.0 - t) * (a - BLOOD_NOISE_MEAN) + t * (b - BLOOD_NOISE_MEAN)) * inverseSqrt((1.0 - t) * (1.0 - t) + t * t);
}

fn drifting_noise(ground: vec2<f32>, way: vec2<f32>) -> vec4<f32> {
    let gone = fract(mesh_view_bindings::globals.time / POOL_FLOW_PERIOD);
    let carried = way * (BLOOD_DRIFT * POOL_FLOW_PERIOD);
    let first = blood_noise(ground - carried * gone);
    let second = blood_noise(ground - carried * fract(gone + 0.5) + 17.0);
    return blood_noise_blend(first, second, abs(2.0 * gone - 1.0));
}

fn blood_shape(noise: vec4<f32>, across: vec3<f32>, along: vec3<f32>) -> BloodField {
    let s = saturate((noise.x - 0.3) / 0.4);
    let slope = noise.yz * (15.0 * s * (1.0 - s) * (1.0 - BLOOD_LUMP_FLOOR));
    let gloss = saturate(BLOOD_GLOSS_MEAN + (noise.w - 0.5) * BLOOD_GLOSS_SPREAD);
    return BloodField(BLOOD_LUMP_FLOOR + (1.0 - BLOOD_LUMP_FLOOR) * s * s * (3.0 - 2.0 * s), across * slope.x + along * slope.y, gloss);
}

fn blood_field(ground: vec2<f32>, across: vec3<f32>, along: vec3<f32>) -> BloodField {
    return blood_shape(blood_noise(ground), across, along);
}

fn blood_carve(value: f32, share: f32) -> f32 {
    return mix(value, 1.0, saturate(2.0 * share - 1.0));
}

struct BloodLook {
    cover: f32,
    color: vec3<f32>,
    tilt: vec3<f32>,
    roughness: f32,
}

fn blood_surface(t: f32, shade: f32, rim: vec3<f32>, lumps: vec3<f32>, gloss: f32, dryness: f32, edge: f32, front: f32) -> BloodLook {
    let cover = saturate(BLOOD_COVER * t);
    let bevel = (rim * (BLOOD_RIM_RELIEF_UU * front) + lumps * BLOOD_LUMP_RELIEF_UU) * cover;
    let rising = rim + lumps;
    let meniscus = BLOOD_RIM_TILT * front * (1.0 - smoothstep(0.0, BLOOD_RIM_UU, edge)) * (1.0 - dryness);
    let tilt = bevel * min(1.0, BLOOD_MOST_TILT / max(length(bevel), 1e-4)) + rising * (meniscus / max(length(rising), 1e-4));
    let shine = saturate(cover * gloss * BLOOD_GLOSS);
    let dull = saturate(2.0 * dryness - t);
    let roughness = mix(BLOOD_WET_ROUGHNESS + BLOOD_GLOSS_RANGE * (1.0 - shine), BLOOD_DRIED_ROUGHNESS, dull);
    return BloodLook(cover, blood_body(shade), tilt * min(1.0, max(BLOOD_MOST_TILT, meniscus) / max(length(tilt), 1e-4)), roughness);
}

fn blood_depth(depth: f32, edge: f32) -> f32 {
    return BLOOD_RIM_DEPTH * pow(max(depth / BLOOD_RIM_DEPTH, 1.0), smoothstep(-POOL_SOFT_UU, BLOOD_DYE_UU, edge));
}

fn blood_stain(ring: f32) -> vec3<f32> {
    return exp(-BLOOD_SIGMA * (2.0 * BLOOD_STAIN_UU * ring));
}

fn spline_weights(f: f32) -> vec4<f32> {
    let g = 1.0 - f;
    return vec4(g * g * g, 3.0 * f * f * f - 6.0 * f * f + 4.0, -3.0 * f * f * f + 3.0 * f * f + 3.0 * f + 1.0, f * f * f) / 6.0;
}

fn spline_slopes(f: f32) -> vec4<f32> {
    let g = 1.0 - f;
    return vec4(-0.5 * g * g, 1.5 * f * f - 2.0 * f, -1.5 * f * f + f + 0.5, 0.5 * f * f);
}

struct PoolChunk {
    amount: f32,
    tilt: vec2<f32>,
    seed: vec4<f32>,
}

struct PoolLook {
    body: vec3<f32>,
    roughness: f32,
    tilt: vec2<f32>,
    through: vec3<f32>,
}

fn pool_chunks(ground: vec2<f32>, soft: f32, density: f32) -> PoolChunk {
    var chunk = PoolChunk(0.0, vec2(0.0), vec4(0.0));
    let kept = POOL_CHUNKS * density;
    let lumpy = ground + (vec2(pool_noise(ground / 1.5), pool_noise(ground / 1.5 + 19.0)) - 0.5) * 1.2;
    for (var g = 0; g < 2; g++) {
        let side = select(POOL_BIT_UU, POOL_CHUNK_UU, g == 0);
        let p = lumpy / side + f32(g) * 0.5;
        let cell = floor(p);
        let h = pool_cell(cell + f32(g) * 157.0);
        let r = mix(0.28, 0.48, h.z);
        let off = (p - (cell + r + h.xy * (1.0 - 2.0 * r))) / r;
        let d = length(off);
        let c = (1.0 - smoothstep(1.0 - soft / (r * side), 1.0, d)) * saturate((kept - h.w) * 10.0);
        if c > chunk.amount {
            chunk = PoolChunk(c, -off / max(sqrt(max(1.0 - d * d, 0.0)), 0.3) * (POOL_CHUNK_RISE_UU / (r * side)), h);
        }
    }
    return chunk;
}

fn pool_look(blood: f32, kinds: vec4<f32>, wet: f32, thickness: f32, shade: f32, edge: f32, ground: vec2<f32>, chunk: PoolChunk, splat: vec4<f32>) -> PoolLook {
    let gonorrhea = max(1.0 - blood - dot(kinds, vec4(1.0)), 0.0);
    let rest = max(1.0 - blood, 1e-3);
    let sigma = (POOL_GAS_SIGMA * kinds.x + POOL_URINE_SIGMA * kinds.y + POOL_PUKE_SIGMA * kinds.z + POOL_NAPALM_SIGMA * kinds.w + POOL_GONORRHEA_SIGMA * gonorrhea) / rest;
    let body = (POOL_URINE_BODY * kinds.y + POOL_PUKE_BODY * kinds.z + POOL_NAPALM_BODY * kinds.w + POOL_GONORRHEA_BODY * gonorrhea) / rest;
    let roughness = (dot(POOL_ROUGHNESS, kinds) + POOL_GONORRHEA_ROUGHNESS * gonorrhea) / rest;
    var look = PoolLook(mix(body, blood_body(shade), blood), mix(roughness, BLOOD_ROUGHNESS, blood), vec2(0.0), vec3(0.0));
    let paste = kinds.z;
    var deep = thickness;
    if paste > 0.0 {
        let mottle = mix(mix(POOL_PUKE_BILE, POOL_PUKE_BEIGE, smoothstep(0.3, 0.7, pool_noise(ground / 19.0))), POOL_PUKE_ORANGE, smoothstep(0.55, 0.8, pool_noise(ground / 7.0 + 23.0)));
        let pick = fract(chunk.seed.w * 7.31 + chunk.seed.z * 3.7);
        let bit = select(select(select(POOL_PUKE_GREEN, POOL_PUKE_BREAD, pick < 0.8), POOL_PUKE_CORN, pick < 0.55), POOL_PUKE_CARROT, pick < 0.3);
        let drawn = mix(mottle * 0.7, bit * mix(0.8, 1.1, chunk.seed.x), chunk.amount);
        let own = mix(drawn, splat.rgb * mix(1.0, mix(0.85, 1.1, chunk.seed.x), chunk.amount), splat.a);
        let stain = blood / max(blood + paste, 1e-3);
        look.body = mix(look.body, mix(own, blood_body(shade), POOL_PUKE_STAIN * stain), paste);
        look.roughness = mix(look.roughness, mix(0.06, mix(0.4, 0.8, chunk.seed.y), chunk.amount), paste);
        let lumps = pool_noise_slope(ground / POOL_LUMP_UU).yz / POOL_LUMP_UU;
        look.tilt = (lumps * (POOL_LUMP_TILT * wet) + chunk.tilt * chunk.amount) * paste;
        deep = mix(deep, mix(deep * 0.6, deep + POOL_CHUNK_DEPTH, chunk.amount), paste);
    }
    let bloody = blood * (1.0 - paste);
    look.through = exp(-mix(sigma, BLOOD_SIGMA, blood) * (2.0 * mix(deep, blood_depth(deep, edge), bloody))) * mix(1.0, POOL_GAS_DARK, kinds.x);
    return look;
}

fn pool_oil(sheen: vec3<f32>, ground: vec2<f32>, middle: f32, seen: f32, show: f32) -> vec3<f32> {
    let drift = mesh_view_bindings::globals.time * 0.02;
    let marble = pool_noise(ground / 9.0 + pool_noise(ground / 23.0 + drift) * 3.0 - drift);
    let nm = POOL_OIL_NM + POOL_OIL_SPREAD_NM * (marble - 0.5) * 2.0 + 60.0 * saturate(middle);
    let film = thin_film(seen, nm);
    let slick = smoothstep(0.55, 0.8, pool_noise(ground / 16.0 + 5.0 + drift));
    let shown = POOL_OIL * show * slick * smoothstep(0.45, 0.9, 1.0 - seen);
    return mix(sheen, sheen * (0.35 + 1.3 * film), shown);
}

const PUKE_SPLAT: u32 = 0x400000u;
const PUKE_UNSOUGHT: i32 = -2;

@if(CLUSTERED_DECALS_ARE_USABLE)
fn puke_splat_index(world: vec3<f32>, list: DecalList) -> i32 {
    let liquids = liquid_list(list);
    var walk = decal_walk(liquids, world);
    while next_decal(&walk, liquids, liquids.hits) {
        if (walk.tag & (PROJECTOR | 0x7u | PUKE_SPLAT)) == (PROJECTOR | FB_LIQUID | PUKE_SPLAT) {
            return walk.metallic_roughness_texture_index;
        }
    }
    return -1;
}

fn puke_texture(index: i32, ground: vec2<f32>, pixel: f32) -> vec4<f32> {
    if index < 0 {
        return vec4(0.0);
    }
    let side = f32(textureDimensions(mesh_view_bindings::clustered_decal_textures[index]).x);
    var sum = vec4(0.0);
    for (var k = 0; k < 3; k++) {
        let f = f32(k);
        let size = 15.0 + 11.0 * f;
        let turn = 2.1 * f;
        let p = (mat2x2<f32>(cos(turn), sin(turn), -sin(turn), cos(turn)) * ground) / size + vec2(0.37, 0.71) * f;
        let lod = log2(max(pixel * side / size, 1.0));
        let t = textureSampleLevel(mesh_view_bindings::clustered_decal_textures[index], mesh_view_bindings::clustered_decal_sampler, fract(p), lod);
        sum += vec4(t.rgb * t.a, t.a);
    }
    return vec4(sum.rgb / max(sum.a, 1e-4), saturate(sum.a * 2.0));
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn splat_tilt(tag: u32, index: i32, decal: i32, uv: vec2<f32>, size: vec2<u32>) -> vec3<f32> {
    let pitch = 4.0 / vec2<f32>(size);
    let slope = vec2(
        decal_alpha_soft(index, uv + vec2(pitch.x, 0.0)) - decal_alpha_soft(index, uv - vec2(pitch.x, 0.0)),
        decal_alpha_soft(index, uv + vec2(0.0, pitch.y)) - decal_alpha_soft(index, uv - vec2(0.0, pitch.y))
    ) / (2.0 * pitch) * unfaded(tag);
    let m = mesh_view_bindings::clustered_decals.decals[decal].local_from_world;
    return vec3(m[0].x, m[1].x, m[2].x) * slope.x - vec3(m[0].y, m[1].y, m[2].y) * slope.y;
}

struct SplatSum {
    wet: f32,
    weight: f32,
    dry: f32,
    tilt: vec3<f32>,
    dome: f32,
    soak: f32,
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn add_blood_splat(sum: ptr<function, SplatSum>, pbr_input: PbrInput, tag: u32, index: i32, decal: i32, axis: vec3<f32>, uv: vec2<f32>, receiver: u32) {
    let fade = unfaded(tag);
    // A refused index gives shape -1 below, so the size of entry 0 is never used.
    let size = textureDimensions(mesh_view_bindings::clustered_decal_textures[max(index, 0)]);
    let shape = projector_texel(pbr_input, tag, index, axis, uv, receiver).a;
    if shape < 0.0 || fade <= 0.0 {
        return;
    }
    let dry = (tag >> DRY_SHIFT) & DRY_MASK;
    let soft = decal_alpha_soft(index, uv);
    var tilt = vec3(0.0);
    if shape > 0.0 && dry < DRY_MASK {
        tilt = splat_tilt(tag, index, decal, uv, size);
    }
    let dome = soft * fade;
    (*sum).soak = max((*sum).soak, smoothstep(mix(SPLAT_SOAK_FRESH, SPLAT_SOAK_DRIED, f32(dry) / 15.0), 0.5, dome));
    if shape > 0.0 {
        if dry < DRY_MASK {
            (*sum).tilt += tilt;
        }
        (*sum).dry += f32(dry) / 15.0 * shape;
        (*sum).weight += shape;
        (*sum).wet = 1.0 - (1.0 - (*sum).wet) * (1.0 - shape);
        (*sum).dome = 1.0 - (1.0 - (*sum).dome) * (1.0 - dome);
    }
}

const PRINT_LEFT: u32 = 0x100u;
const PRINT_SMEAR: u32 = 0x200u;
const PRINT_WET_SHIFT: u32 = 22u;
const PRINT_END_SHIFT: u32 = 26u;
const PRINT_WET_MASK: u32 = 0xfu;
const PRINT_FLOOR: f32 = 0.7;
const PRINT_BAND_UU: f32 = 1.5;
const PRINT_DRIEST: f32 = 0.55;
const PRINT_WETTEST: f32 = 0.85;
const PRINT_STREAK_LOW: f32 = 0.75;
const PRINT_TREAD_UU: f32 = 1.3;
const PRINT_TREAD: f32 = 0.7;
const PRINT_STREAK_UU: f32 = 0.8;
const PRINT_STREAK_STRETCH: f32 = 12.0;
const PRINT_STREAK_EDGE_UU: f32 = 0.8;
const PRINT_STEP_UU: f32 = 0.25;

fn rounded_box(p: vec2<f32>, size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - size + radius;
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

fn sole_distance(p: vec2<f32>) -> f32 {
    let ball = rounded_box(p - vec2(0.2, 3.2), vec2(3.0, 3.8), 2.8);
    let waist = rounded_box(p - vec2(1.4, -1.6), vec2(1.2, 1.8), 1.0);
    let heel = rounded_box(p - vec2(0.3, -5.2), vec2(2.5, 2.0), 1.3);
    return min(min(ball, heel), waist);
}

fn print_distance(p: vec2<f32>, size: vec2<f32>, tag: u32, run: f32) -> vec2<f32> {
    let start = f32((tag >> PRINT_WET_SHIFT) & PRINT_WET_MASK) / 15.0;
    if (tag & PRINT_SMEAR) == 0u {
        return vec2(sole_distance(vec2(select(p.x, -p.x, (tag & PRINT_LEFT) != 0u), p.y)), mix(PRINT_DRIEST, PRINT_WETTEST, start));
    }
    let end = f32((tag >> PRINT_END_SHIFT) & PRINT_WET_MASK) / 15.0;
    let radius = 0.5 * size.x;
    let core = max(0.5 * size.y - radius, 0.0);
    let along = clamp(p.y, -core, core);
    let wet = mix(start, end, 0.5 + along / max(2.0 * core, 1e-4));
    let streak = pool_noise(vec2(p.x / PRINT_STREAK_UU, run / (PRINT_STREAK_UU * PRINT_STREAK_STRETCH)));
    let edge = length(vec2(p.x, p.y - along)) - radius * (0.75 + 0.25 * wet) + (0.5 - streak) * PRINT_STREAK_EDGE_UU;
    return vec2(edge, mix(PRINT_DRIEST, PRINT_WETTEST, wet) * mix(PRINT_STREAK_LOW, 1.0, streak));
}

fn print_dome(at: vec2<f32>) -> f32 {
    return at.y * smoothstep(0.0, PRINT_BAND_UU, -at.x);
}

fn sole_treads(p: vec2<f32>, pixel: f32) -> f32 {
    let groove = abs(fract(p.y / PRINT_TREAD_UU) - 0.5) * PRINT_TREAD_UU;
    let width = 0.2 * PRINT_TREAD_UU;
    return (1.0 - smoothstep(width - 0.5 * pixel, width + 0.5 * pixel, groove)) * (1.0 - smoothstep(0.25, 0.6, pixel / PRINT_TREAD_UU));
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn add_print(sum: ptr<function, SplatSum>, pbr_input: PbrInput, tag: u32, decal: i32, axis: vec3<f32>, uv: vec2<f32>, normal: vec3<f32>, receiver: u32) {
    let fade = unfaded(tag);
    if fade <= 0.0 || (tag & receiver & TARGETS) == 0u || (receiver & ON_MOVER) != 0u || (receiver & TAGGED) != 0u || normalize(normal).y < PRINT_FLOOR || !faces_projector(axis, normal) {
        return;
    }
    let world = pbr_input.world_position.xyz;
    let pixel = max(2.0 * distance(world, mesh_view_bindings::view.world_position.xyz) / (mesh_view_bindings::view.clip_from_view[1][1] * mesh_view_bindings::view.viewport.w), 1e-4);
    let m = mesh_view_bindings::clustered_decals.decals[decal].local_from_world;
    let across = vec3(m[0].x, m[1].x, m[2].x);
    let along = vec3(m[0].y, m[1].y, m[2].y);
    let size = 1.0 / vec2(length(across), length(along));
    let way = normalize(along);
    let p = (vec2(uv.x, 1.0 - uv.y) - 0.5) * size;
    let run = dot(world, way);
    let here = print_distance(p, size, tag, run);
    var shape = saturate(0.5 - here.x / pixel);
    if shape <= 0.0 {
        return;
    }
    let rise = print_dome(here);
    let side = print_dome(print_distance(p + vec2(PRINT_STEP_UU, 0.0), size, tag, run));
    let ahead = print_dome(print_distance(p + vec2(0.0, PRINT_STEP_UU), size, tag, run + PRINT_STEP_UU));
    let slope = (vec2(side, ahead) - rise) / PRINT_STEP_UU * fade;
    let tilt = normalize(across) * slope.x + way * slope.y;
    var dome = rise * fade;
    if (tag & PRINT_SMEAR) == 0u {
        let treads = sole_treads(p, pixel) * PRINT_TREAD;
        shape *= 1.0 - treads;
        dome *= 1.0 - treads;
    }
    let dry = (tag >> DRY_SHIFT) & DRY_MASK;
    (*sum).soak = max((*sum).soak, smoothstep(mix(SPLAT_SOAK_FRESH, SPLAT_SOAK_DRIED, f32(dry) / 15.0), 0.5, dome));
    if shape > 0.0 {
        if dry < DRY_MASK {
            (*sum).tilt += tilt;
        }
        (*sum).dry += f32(dry) / 15.0 * shape;
        (*sum).weight += shape;
        (*sum).wet = 1.0 - (1.0 - (*sum).wet) * (1.0 - shape);
        (*sum).dome = 1.0 - (1.0 - (*sum).dome) * (1.0 - dome);
    }
}

fn plane_field(world: vec3<f32>, across: vec3<f32>, along: vec3<f32>) -> BloodField {
    return blood_field(vec2(dot(world, across), dot(world, along)), across, along);
}

fn add_field(sum: ptr<function, BloodField>, weight: f32, field: BloodField) {
    *sum = BloodField((*sum).value + weight * field.value, (*sum).slope + weight * field.slope, (*sum).gloss + weight * field.gloss);
}

fn splat_field(world: vec3<f32>, normal: vec3<f32>) -> BloodField {
    let a = abs(normal);
    let w = max(a - (max(max(a.x, a.y), a.z) - SPLAT_SEAM), vec3(0.0));
    var sum = BloodField(0.0, vec3(0.0), 0.0);
    if w.y > 0.0 {
        add_field(&sum, w.y, plane_field(world, vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0)));
    }
    if w.x > 0.0 {
        add_field(&sum, w.x, plane_field(world, vec3(0.0, 0.0, 1.0), vec3(0.0, 1.0, 0.0)));
    }
    if w.z > 0.0 {
        add_field(&sum, w.z, plane_field(world, vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0)));
    }
    let total = w.x + w.y + w.z;
    return BloodField(sum.value / total, sum.slope / total, sum.gloss / total);
}

fn blood_splat(normal: vec3<f32>, sum: SplatSum, field: BloodField) -> Pool {
    let value = blood_carve(field.value, sum.dome);
    let edge = (sum.dome - 0.5) / max(length(sum.tilt), SPLAT_LEAST_SLOPE);
    let look = blood_surface(sum.dome * value, sum.dome * mix(1.0, field.value, BLOOD_COLOUR_FIELD), sum.tilt * value, field.slope * sum.dome, field.gloss, sum.dry / sum.weight, edge, 1.0);
    let dye = exp(-BLOOD_SIGMA * (2.0 * blood_depth(sum.dome * value * POOL_FILM, edge)));
    let wet = look.cover * sum.wet;
    let surface = normalize(normal - (look.tilt - normal * dot(look.tilt, normal)));
    return Pool(mix(vec3(1.0), dye, wet), look.color * (1.0 - dye) * wet, wet, surface, look.roughness, vec3(1.0), BLOOD_SHEEN, vec3(0.0), 0.0, 0.5);
}

fn splat_pool(pbr_input: PbrInput, list: DecalList, normal: vec3<f32>, receiver: u32) -> Pool {
    var pool = no_pool(normal);
@if(CLUSTERED_DECALS_ARE_USABLE) {
    var sum = SplatSum(0.0, 0.0, 0.0, vec3(0.0), 0.0, 0.0);
    var walk = decal_walk(list, pbr_input.world_position.xyz);
    while next_pool_decal(&walk, list, false, false) {
        add_blood_splat(&sum, pbr_input, walk.tag, walk.base_color_texture_index, walk.decal, walk.axis, walk.uv, receiver);
    }
    if sum.wet > 0.0 {
        pool = blood_splat(normal, sum, BloodField(1.0, vec3(0.0), BLOOD_GLOSS_MEAN));
    }
}
    if pool.tint.g != 1.0 {
        pool.grain = pool_cell(pbr_input.frag_coord.xy).x;
    }
    return pool;
}

struct TapLiquid {
    blood: f32,
    carrier: vec4<f32>,
}

fn tap_liquid(kind: f32) -> TapLiquid {
    let k = u32(kind);
    let carrier = select(select(k, POOL_URINE, k == POOL_BLOODY_URINE), POOL_PUKE, k == POOL_BLOODY_PUKE);
    let least = select(select(0.0, POOL_BLOODY_URINE_SHARE, k == POOL_BLOODY_URINE), POOL_BLOODY_PUKE_SHARE, k == POOL_BLOODY_PUKE);
    let blood = select(max(saturate(fract(kind) / 0.98), least), 1.0, k == POOL_BLOOD);
    return TapLiquid(blood, select(vec4<f32>(0.0), vec4<f32>(1.0), vec4<bool>(carrier == POOL_GAS, carrier == POOL_URINE, carrier == POOL_PUKE, carrier == POOL_NAPALM)));
}

fn flow_ripple(world: vec3<f32>, way: vec3<f32>, speed: f32, across: vec3<f32>, along: vec3<f32>) -> vec3<f32> {
    let phase = mesh_view_bindings::globals.time / POOL_FLOW_PERIOD;
    var tilt = vec3(0.0);
    for (var k = 0; k < 2; k++) {
        let gone = fract(phase + 0.5 * f32(k));
        let carried = world - way * (speed * gone * POOL_FLOW_PERIOD);
        let ripple = pool_noise_slope(vec2(dot(carried, across), dot(carried, along)) / POOL_RIPPLE_UU + f32(k) * 17.0).yz / POOL_RIPPLE_UU;
        tilt += (across * ripple.x + along * ripple.y) * (1.0 - abs(2.0 * gone - 1.0));
    }
    return tilt * POOL_RIPPLE;
}

fn over_pool(pool: Pool, top: Pool) -> Pool {
    let over = top.wet / (top.wet + pool.wet);
    return Pool(pool.through * top.through, mix(pool.color + pool.through * top.color, top.color + top.through * pool.color, over), 1.0 - (1.0 - pool.wet) * (1.0 - top.wet), normalize(mix(pool.normal, top.normal, over)), mix(pool.roughness, top.roughness, over), mix(pool.sheen, top.sheen, over), mix(pool.tint, top.tint, over), max(pool.glow, top.glow), max(pool.soak, top.soak), pool.grain);
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn riser_run(pool: Pool, index: i32, slot: u32, corner: vec2<i32>, p: vec2<f32>, standing: f32, world: vec3<f32>, normal: vec3<f32>, along_u: vec3<f32>, along_v: vec3<f32>) -> Pool {
    let toward = vec2(dot(normal, along_u), dot(normal, along_v));
    let behind = textureLoad(mesh_view_bindings::clustered_decal_textures[index], corner + vec2<i32>(round(p - toward)), 0).z - standing;
    let fade = 1.0 - smoothstep(POOL_RUN_DROP_UU - POOL_RUN_FADE_UU, POOL_RUN_DROP_UU, behind);
    if !(behind > 0.0 && fade > 0.0) {
        return pool;
    }
    let ahead = select(vec2<i32>(0, i32(sign(toward.y))), vec2<i32>(i32(sign(toward.x)), 0), abs(toward.x) >= abs(toward.y));
    let seed = f32(pcg(slot) & 1023u);
    let base = floor(p);
    let f = p - base;
    let wx = spline_weights(f.x);
    let wy = spline_weights(f.y);
    var above = 0.0;
    var poured = 0.0;
    var speed = 0.0;
    var blood = 0.0;
    var kinds = vec4(0.0);
    // Always 4, kept opaque as in `pool_at` so only one row's taps are held at once.
    let rows = 4 + min(index, 0);
    for (var j = 0; j < rows; j++) {
        for (var i = 0; i < 4; i++) {
            let texel = vec2<i32>(base) + vec2(i - 1, j - 1);
            let t = textureLoad(mesh_view_bindings::clustered_decal_textures[index], corner + texel, 0);
            let fall = t.z - standing;
            if !(fall > 0.0 && fall <= POOL_RUN_DROP_UU) {
                continue;
            }
            let w = wx[i] * wy[j];
            above += w;
            let film = select(POOL_FILM, mix(POOL_FILM, POOL_PASTE_FILM, 1.0 - saturate(fract(t.y) / 0.98)), u32(t.y) == POOL_PUKE);
            let next = clamp(texel + ahead, vec2(-POOL_APRON), vec2(POOL_SLOT_SIDE - POOL_APRON - 1));
            if t.w < POOL_FIRE_BASE && t.x > film && t.z - textureLoad(mesh_view_bindings::clustered_decal_textures[index], corner + next, 0).z > POOL_CLIFF_UU {
                let lip = film * (1.0 - smoothstep(0.45, 0.6, shape_noise(vec2<f32>(texel) / POOL_SPILL_TEXELS + seed)));
                let c = w * saturate((t.x - film - lip) / film);
                let liquid = tap_liquid(t.y);
                poured += c;
                speed += c * t.w;
                blood += c * liquid.blood;
                kinds += liquid.carrier * (c * (1.0 - liquid.blood));
            }
        }
    }
    if poured <= 0.0 {
        return pool;
    }
    let wet = poured / above * fade;
    speed /= poured;
    blood /= poured;
    kinds /= poured;
    let across = normalize(cross(normal, vec3(0.0, 1.0, 0.0)));
    let rise = cross(across, normal);
    let ground = vec2(dot(world, across), dot(world, rise));
    let look = pool_look(blood, kinds, wet, POOL_RUN_FILM * POOL_FILM, POOL_RUN_FILM, BLOOD_DYE_UU * wet, ground, PoolChunk(0.0, vec2(0.0), vec4(0.0)), vec4(0.0));
    let tilt = flow_ripple(world, -rise, speed, across, rise) * saturate(speed / POOL_RUNNING) + across * look.tilt.x + rise * look.tilt.y;
    let surface = normalize(normal - (tilt - normal * dot(tilt, normal)));
    let color = max(look.body * (1.0 - look.through), vec3(0.0)) * wet;
    let bloody = blood * (1.0 - kinds.z);
    return over_pool(pool, Pool(mix(vec3(1.0), look.through, wet), color, wet, surface, look.roughness, vec3(1.0), mix(vec3(1.0), BLOOD_SHEEN, bloody), vec3(0.0), wet, pool.grain));
}

const MEAN_LEVEL: f32 = 4.0;
const POOL_BASE_TONE: f32 = -1.0;

fn base_tone(pbr_input: PbrInput, uv: vec2<f32>, instance: u32) -> f32 {
    var tone = 1.0;
@if(VERTEX_UVS_A) {
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
@if(BINDLESS)
        let slot = mesh[instance].material_and_lightmap_bind_group_slot & 0xffffu;
@if(BINDLESS)
        let mean = textureSampleLevel(bindless_textures_2d[material_indices[slot].base_color_texture], bindless_samplers_filtering[material_indices[slot].base_color_sampler], uv, MEAN_LEVEL);
@else
        let mean = textureSampleLevel(pbr_bindings::base_color_texture, pbr_bindings::base_color_sampler, uv, MEAN_LEVEL);
        tone = sqrt(dot(pbr_input.material.base_color.rgb, LUMINANCE) / max(dot(mean.rgb, LUMINANCE), 1e-4));
    }
}
    return tone;
}

fn pool_at(pbr_input: PbrInput, list: DecalList, normal: vec3<f32>, receiver: u32, tone: f32, base_uv: vec2<f32>, instance: u32) -> Pool {
    var pool = no_pool(normal);
@if(CLUSTERED_DECALS_ARE_USABLE) {
    var grout_tone = tone;
    let floor_tiles = normal.y > -POOL_LEAST_LEAN;
    let world = pbr_input.world_position.xyz;
    var puke = PUKE_UNSOUGHT;
    var splats = SplatSum(0.0, 0.0, 0.0, vec3(0.0), 0.0, 0.0);
    let whole = whole_list(list);
    var walk = decal_walk(whole, world);
    while next_pool_decal(&walk, whole, true, floor_tiles) {
        if (walk.tag & (PROJECTOR | 0x7u)) != (PROJECTOR | FB_LIQUID) {
            if walk.base_color_texture_index < 0 {
                add_print(&splats, pbr_input, walk.tag, walk.decal, walk.axis, walk.uv, normal, receiver);
            } else {
                add_blood_splat(&splats, pbr_input, walk.tag, walk.base_color_texture_index, walk.decal, walk.axis, walk.uv, receiver);
            }
            continue;
        }
        let wall_tile = (walk.tag & POOL_WALL_TILE) != 0u;
        let index = walk.metallic_roughness_texture_index;
        let slot = (walk.tag >> 8u) & 0xffu;
        let corner = vec2<i32>(i32(slot % POOL_SLOTS_SIDE), i32(slot / POOL_SLOTS_SIDE)) * POOL_SLOT_SIDE + POOL_APRON;
        let p = clamp(walk.uv, vec2(0.0), vec2(1.0)) * POOL_SIDE - 0.5;
        let nearest = textureLoad(mesh_view_bindings::clustered_decal_textures[index], corner + vec2<i32>(round(p)), 0);
        if nearest.w < 0.0 {
            continue;
        }
        let m = mesh_view_bindings::clustered_decals.decals[walk.decal].local_from_world;
        let along_u = normalize(vec3(m[0].x, m[1].x, m[2].x));
        let along_v = -normalize(vec3(m[0].y, m[1].y, m[2].y));
        let along_n = normalize(vec3(m[0].z, m[1].z, m[2].z));
        let upright = dot(normal, along_n);
        let lean = select(smoothstep(POOL_LEAN_FROM, POOL_LEAN_TO, upright), smoothstep(POOL_FACE_MATCH - POOL_FACE_SOFT, POOL_FACE_MATCH + POOL_FACE_SOFT, upright), wall_tile);
        let standing = (m * vec4(world, 1.0)).z / max(length(vec3(m[0].z, m[1].z, m[2].z)), 1e-6);
        if lean <= 0.0 {
            if !wall_tile && abs(normal.y) < POOL_RUN_MOST_RISE {
                pool = riser_run(pool, index, slot, corner, p, standing, world, normal, along_u, along_v);
            }
            continue;
        }
        let reach = select(POOL_REACH_UU, POOL_WALL_REACH_UU, wall_tile);
        let incline = select(-POOL_TEXEL_UU * vec2(dot(normal, along_u), dot(normal, along_v)) / max(upright, POOL_LEAST_LEAN), vec2(0.0), wall_tile);
        let base = floor(p);
        let f = p - base;
        let wx = spline_weights(f.x);
        let wy = spline_weights(f.y);
        let sx = spline_slopes(f.x);
        let sy = spline_slopes(f.y);
        var weight_h: half = 0.0;
        var weight_slope_h = vec2<half>(0.0);
        var depth_h: half = 0.0;
        var height = 0.0;
        var speed_h: half = 0.0;
        var fire_h = vec2<half>(0.0);
        var held_h: half = 0.0;
        var blood_h: half = 0.0;
        var kinds_h = vec4<half>(0.0);
        var depth_slope_h = vec2<half>(0.0);
        var height_slope = vec2(0.0);
        var dry_h: half = 0.0;
        var dry_slope_h = vec2<half>(0.0);
        // Always 4 but unfoldable, so the rows stay a loop holding one row's taps at a time.
        let rows = 4 + min(index, 0);
        for (var j = 0; j < rows; j++) {
            for (var i = 0; i < 4; i++) {
                let t = textureLoad(mesh_view_bindings::clustered_decal_textures[index], corner + vec2<i32>(base) + vec2(i - 1, j - 1), 0);
                let off = t.z - standing - dot(incline, vec2(f32(i) - 1.0, f32(j) - 1.0) - f);
                let floored = abs(t.z) < POOL_NO_FLOOR;
                if floored && !wall_tile && off < -0.5 * reach {
                    let below = smoothstep(0.5 * reach, reach, -off);
                    dry_h += half(wx[i] * wy[j] * below);
                    dry_slope_h += vec2<half>(vec2(sx[i] * wy[j], wx[i] * sy[j]) * below);
                }
                if !(floored && abs(off) < reach) {
                    continue;
                }
                let near = 1.0 - smoothstep(0.5 * reach, reach, abs(off));
                let w = wx[i] * wy[j] * near;
                let s = vec2(sx[i] * wy[j], wx[i] * sy[j]) * near;
                let wh = half(w);
                let sh = vec2<half>(s);
                let xh = half(t.x);
                weight_h += wh;
                weight_slope_h += sh;
                depth_h += xh * wh;
                height += (t.z - standing + t.x) * w;
                let liquid = tap_liquid(t.y);
                let b = half(liquid.blood);
                let c = select(half(0.0), wh * max(xh, half(1.0 / 64.0)), xh > half(0.0));
                held_h += c;
                blood_h += c * b;
                kinds_h += vec4<half>(liquid.carrier) * (c * (half(1.0) - b));
                if t.w >= POOL_FIRE_BASE {
                    let code = t.w - POOL_FIRE_BASE;
                    let heat = floor(code / 32.0);
                    fire_h += vec2<half>(vec2(heat, code - heat * 32.0)) * wh;
                } else {
                    speed_h += half(max(t.w, 0.0)) * wh;
                }
                depth_slope_h += xh * sh;
                height_slope += (t.z - standing + t.x) * s;
            }
        }
        let weight = f32(weight_h);
        if weight < POOL_LEAST_WEIGHT {
            continue;
        }
        let weight_slope = vec2<f32>(weight_slope_h);
        let speed = f32(speed_h) / weight;
        let lip = 1.0 - saturate(speed / POOL_RUNNING);
        let all_weight = weight + f32(dry_h) * lip;
        let depth = f32(depth_h) / all_weight;
        height /= weight;
        let fire = vec2<f32>(fire_h) / (weight * POOL_FIRE_LEVELS);
        let depth_slope = (vec2<f32>(depth_slope_h) - depth * (weight_slope + vec2<f32>(dry_slope_h) * lip)) / all_weight;
        height_slope = (height_slope - height * weight_slope) / weight;
        let held = max(f32(held_h), 1e-4);
        let blood = saturate(f32(blood_h) / held);
        let kinds = vec4<f32>(kinds_h) / held;
        let paste = kinds.z;
        let oily = kinds.x + kinds.w;
        let bloody = blood * (1.0 - paste);
        let reached = smoothstep(POOL_WEIGHT_FROM, POOL_WEIGHT_TO, weight) * lean;
        let depth_world = (along_u * depth_slope.x + along_v * depth_slope.y) / POOL_TEXEL_UU;
        let pixel = 2.0 * distance(world, mesh_view_bindings::view.world_position.xyz) / (mesh_view_bindings::view.clip_from_view[1][1] * mesh_view_bindings::view.viewport.w);
        let ground = vec2(dot(world, along_u), dot(world, along_v));
        let down = vec3(0.0, -1.0, 0.0) + along_n * along_n.y;
        let flow = select(-(along_u * height_slope.x + along_v * height_slope.y), down, wall_tile && length(down) > POOL_WALL_SLIDE);
        let running = saturate(speed / POOL_RUNNING) * select(0.0, 1.0, dot(flow, flow) > 1e-8);
        let way = flow / max(length(flow), 1e-4);
        let rising = max(length(depth_world), 1e-4);
        let warp = (pool_noise(ground / POOL_WARP_SIZE_UU) - 0.5) * 2.0 * POOL_WARP_UU;
        if grout_tone < 0.0 {
            grout_tone = base_tone(pbr_input, base_uv, instance);
        }
        let grout = POOL_GROUT_UU * saturate((POOL_EVEN_TONE - POOL_GROUT_FROM - grout_tone) / POOL_GROUT_DARK);
        let soft = max(POOL_SOFT_UU, 0.7 * pixel);
        let edge_rise = max(rising, POOL_FILM * POOL_EDGE * (1.0 - BLOOD_LUMP_FLOOR) * BLOOD_LUMP_SLOPE * bloody);
        let shift = (warp + grout) * rising / edge_rise;
        let soaking = mix(POOL_SOAK_UU, BLOOD_SOAK_UU, bloody);
        var field = BloodField(1.0, vec3(0.0), BLOOD_GLOSS_MEAN);
        if bloody > 0.0 && clamp((depth - POOL_FILM * POOL_EDGE) / edge_rise, -16.0, 16.0) + shift > -soft - soaking {
            var noise = vec4(0.0);
            if running < 1.0 {
                noise = blood_noise(ground);
            }
            if running > 0.0 {
                noise = blood_noise_blend(noise, drifting_noise(ground, vec2(dot(way, along_u), dot(way, along_v))), running);
            }
            field = blood_shape(noise, along_u, along_v);
        }
        let lumped = mix(1.0, blood_carve(field.value, depth / POOL_FILM), bloody);
        let shade = depth / POOL_FILM * mix(1.0, field.value, BLOOD_COLOUR_FIELD * bloody);
        let thick = depth * lumped;
        let thick_world = depth_world * lumped + field.slope * (depth * bloody);
        let inside = clamp((thick - POOL_FILM * POOL_EDGE) / edge_rise, -16.0, 16.0) + shift;
        var wet = smoothstep(-soft, soft, inside);
        var chunk = PoolChunk(0.0, vec2(0.0), vec4(0.0));
        if paste > POOL_CHUNKS_FROM {
            chunk = pool_chunks(ground, soft, smoothstep(POOL_CHUNKS_FROM, POOL_CHUNKS_TO, paste));
            wet = max(wet, chunk.amount * saturate(inside + 2.0));
        }
        wet *= reached;
        let ring = smoothstep(-soft - soaking, -soft, inside) * reached;
        let soak = max(wet, ring * mix(1.0, BLOOD_SOAK, bloody));
        var soot = 0.0;
        if fire.y > 0.0 {
            soot = fire.y * (0.7 + 0.3 * pool_noise(ground / 3.0)) * reached;
        }
        var glow = vec3(0.0);
        if fire.x > 0.0 {
            glow = pool_flame(ground, fire.x) * reached;
        }
        let scorched = (1.0 - POOL_SCORCH_DARK * soot) * blood_stain(ring * BLOOD_SOAK * bloody * (1.0 - wet));
        if wet <= 0.0 {
            pool.color += pool.through * (POOL_SOOT * soot);
            pool.through *= scorched;
            pool.glow = max(pool.glow, glow);
            pool.soak = max(pool.soak, soak);
            continue;
        }
        var splat = vec4(0.0);
        if paste > POOL_PUKE_TEXTURE_FROM {
            if puke == PUKE_UNSOUGHT {
                puke = puke_splat_index(world, list);
            }
            splat = puke_texture(puke, ground, pixel);
            splat.a *= smoothstep(POOL_PUKE_TEXTURE_FROM, POOL_PUKE_TEXTURE_TO, paste);
        }
        let look = pool_look(blood, kinds, wet, max(thick, 0.0), shade, inside, ground, chunk, splat);
        var tilt = thick_world * POOL_RISE + along_u * look.tilt.x + along_v * look.tilt.y;
        var roughness = look.roughness;
        if bloody > 0.0 {
            let front = 1.0 + (BLOOD_FRONT_RISE - 1.0) * running * saturate(-dot(way, depth_world) / rising) * (1.0 - smoothstep(0.0, BLOOD_RIM_UU, inside));
            let bleeding = blood_surface(max(thick, 0.0) / POOL_FILM, shade, depth_world * (lumped / POOL_FILM), field.slope * (depth * bloody / POOL_FILM), field.gloss, 0.0, inside, front);
            tilt = mix(tilt, bleeding.tilt, bloody);
            roughness = mix(roughness, bleeding.roughness, bloody);
        }
        if fire.x > 0.01 {
            let t = mesh_view_bindings::globals.time;
            let shimmer = pool_noise_slope(ground / 3.0 + vec2(t * 1.3, -t * 2.1)).yz / 3.0;
            tilt += (along_u * shimmer.x + along_v * shimmer.y) * (0.15 * fire.x);
            roughness = mix(roughness, 0.12, fire.x);
        }
        if running > 0.0 {
            tilt += flow_ripple(world, way, speed, along_u, along_v) * running;
        }
        let surface = normalize(normal - (tilt - normal * dot(tilt, normal)));
        let scattered = look.body * (1.0 - look.through);
        var sheen = vec3(1.0);
        if oily > 0.0 {
            let seen = abs(dot(normalize(mesh_view_bindings::view.world_position.xyz - world), surface));
            sheen = pool_oil(sheen, ground, depth / POOL_FILM, seen, wet * (1.0 - fire.x) * oily);
        }
        let through = mix(vec3(1.0), look.through, wet) * scorched;
        let color = max(scattered, vec3(0.0)) * wet + POOL_SOOT * soot;
        pool = over_pool(pool, Pool(through, color, wet, surface, roughness, sheen, mix(vec3(1.0), BLOOD_SHEEN, bloody), glow, soak, pool.grain));
    }
    if splats.wet > 0.0 {
        var field = BloodField(1.0, vec3(0.0), BLOOD_GLOSS_MEAN);
        let hidden = smoothstep(0.9, 1.0, pool.wet);
        if hidden < 1.0 {
            let bare = splat_field(world, normal);
            field = BloodField(mix(bare.value, 1.0, hidden), bare.slope * (1.0 - hidden), mix(bare.gloss, BLOOD_GLOSS_MEAN, hidden));
        }
        let under = blood_splat(normal, splats, field);
        let wet = pool.wet;
        pool = Pool(pool.through * under.through, pool.color + pool.through * under.color, 1.0 - (1.0 - wet) * (1.0 - under.wet), normalize(mix(under.normal, pool.normal, wet)), mix(under.roughness, pool.roughness, wet), mix(under.sheen, pool.sheen, wet), mix(under.tint, pool.tint, wet), pool.glow, pool.soak, pool.grain);
    }
    let ring = splats.soak * BLOOD_SOAK;
    if ring != 0.0 {
        pool.through *= blood_stain(ring * (1.0 - pool.wet));
    }
    pool.soak = max(pool.soak, ring);
}
    if pool.tint.g != 1.0 {
        pool.grain = pool_cell(pbr_input.frag_coord.xy).x;
    }
    return pool;
}

fn wet_color(color: vec3<f32>, pool: Pool) -> vec3<f32> {
    let soaked = color * mix(vec3(1.0), color, SOAKED * pool.soak);
    return soaked * pool.through + pool.color;
}

fn wet_normal(bumped: vec3<f32>, pool: Pool) -> vec3<f32> {
    return normalize(mix(bumped, pool.normal, pool.wet));
}

// The liquid rides in the metallic-roughness map, which Bevy's decal pass reads only under a base colour.
@if(CLUSTERED_DECALS_ARE_USABLE)
fn next_pool_decal(walk: ptr<function, DecalWalk>, list: DecalList, liquids: bool, floor_tiles: bool) -> bool {
    while next_decal(walk, list, list.pools) {
        if pool_wanted(*walk, liquids, floor_tiles) {
            return true;
        }
    }
    return false;
}

// Wanted with `liquids` or `floor_tiles` off only if also wanted with both on, so `pools` may skip the rest.
@if(CLUSTERED_DECALS_ARE_USABLE)
fn pool_wanted(walk: DecalWalk, liquids: bool, floor_tiles: bool) -> bool {
    let tag = walk.tag;
    if (tag & (PROJECTOR | 0x7u)) == (PROJECTOR | FB_LIQUID) {
        return liquids && (tag & PUKE_SPLAT) == 0u && ((tag & POOL_WALL_TILE) != 0u || floor_tiles)
            && walk.metallic_roughness_texture_index >= 0;
    }
    if (tag & PROJECTOR) != 0u && walk.base_color_texture_index < 0 {
        return liquids && floor_tiles;
    }
    return walk.normal_map_texture_index >= 0;
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn next_pasted_decal(walk: ptr<function, DecalWalk>, list: DecalList, pooled: bool) -> bool {
    while next_decal(walk, list, list.hits) {
        if ((*walk).tag & (PROJECTOR | 0x7u)) != (PROJECTOR | FB_LIQUID) && !(pooled && (*walk).normal_map_texture_index >= 0) {
            return true;
        }
    }
    return false;
}

fn project(pbr_input: PbrInput, list: DecalList, texture: vec3<f32>, color: vec4<f32>, surface: u32, pooled: bool) -> vec4<f32> {
    var out = color;
@if(CLUSTERED_DECALS_ARE_USABLE) {
    var walk = decal_walk(list, pbr_input.world_position.xyz);
    var base = vec3(0.0);
    var frame = vec3(0.0);
    var shine = 1.0;
    var drawn = false;
    while next_pasted_decal(&walk, list, pooled) {
        var texel = projector_texel(pbr_input, walk.tag, walk.base_color_texture_index, walk.axis, walk.uv, surface);
        if texel.a < 0.0 {
            continue;
        }
        if !drawn {
            base = to_display(texture);
            frame = to_display(color.rgb);
            shine = clamp(dot(frame, LUMA) / max(dot(base, LUMA), 0.04), 0.0, 2.0);
            drawn = true;
        }
        var projected = to_display(texel.rgb);
        if walk.gradient_texture_index >= 0 {
            // The gradient fades a modulating projection to its colour, an alpha blend's alpha, an added one to black.
            let fade = decal_texel(walk.gradient_texture_index, vec2(0.5, walk.depth));
            let mode = walk.tag & 0x7u;
            if mode == FB_MODULATE {
                projected = mix(fade.rgb, projected, fade.a);
            } else if mode == FB_ALPHA_BLEND {
                texel.a *= fade.a;
            } else if mode == FB_TRANSLUCENT {
                projected *= fade.a;
            }
        }
        let material = (walk.tag >> 8u) & 0x3u;
        var src = projected;
        if material == PB_MODULATE {
            src = projected * base;
        } else if material == PB_ALPHA_BLEND {
            src = mix(projected, base, texel.a);
        } else if material == PB_ADD {
            src = min(projected + base, vec3(1.0));
        }
        let under = frame;
        if walk.normal_map_texture_index >= 0 {
            frame = mix(frame, to_display(BLOOD_BODY) * shine, texel.a);
        } else {
            switch walk.tag & 0x7u {
                case FB_OVERWRITE: { frame = src; }
                case FB_MODULATE: { frame = 2.0 * src * frame; }
                case FB_ALPHA_BLEND: { frame = mix(frame, src, texel.a); }
                case FB_ALPHA_MODULATE: { frame = src + frame * (1.0 - texel.a); }
                case FB_TRANSLUCENT: { frame = src + frame; }
                case FB_DARKEN: { frame = frame * (1.0 - src); }
                case FB_BRIGHTEN: { frame = src + frame * (1.0 - src); }
                default: {}
            }
        }
        let dry = (walk.tag >> DRY_SHIFT) & DRY_MASK;
        if dry != 0u {
            frame = mix(frame, frame * DRY_TINT, f32(dry) / 15.0 * saturate(distance(frame, under) * 2.0));
        }
        let fade = (walk.tag >> FADE_SHIFT) & FADE_MASK;
        if fade != 0u {
            frame = mix(frame, under, f32(fade) / 31.0);
        }
        frame = min(frame, vec3(1.0));
    }
    if drawn {
        out = vec4(to_linear(frame), color.a);
    }
}
    return out;
}
