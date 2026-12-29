import package::p2_render::lamp_book::Book;
import bevy_pbr::render::clustered_forward::ClusterableObjectIndexRanges;
import bevy_pbr::render::pbr_types::PbrInput;
import bevy_pbr::render::pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT;
import bevy_pbr::render::forward_io::VertexOutput;
import package::p2_render::lamp_book::book_of;
import bevy_pbr::render::clustered_forward;
import package::p2_render::lamp_book::decal_bin;
import bevy_pbr::render::mesh_functions::get_tag;
import bevy_pbr::decal::clustered::get_view_z;
import bevy_pbr::render::mesh_view_bindings;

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
    let last = min(list.end, list.first + 128);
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
        if !any(inside) {
            continue;
        }
        hold_decal(&held, inside.x, ats.x, tested.x);
        hold_decal(&held, inside.y, ats.y, tested.y);
        hold_decal(&held, inside.z, ats.z, tested.z);
        hold_decal(&held, inside.w, ats.w, tested.w);
    }
}
    return held;
}

fn round_decals(list: DecalList, at: i32, last: i32) -> vec4<i32> {
    if list.binned >= 0 {
        return vec4<i32>(decal_bin(list.book, u32(list.binned) + u32(at + 1) / 4u));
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
fn hold_decal(held: ptr<function, DecalList>, inside: bool, at: i32, decal: i32) {
    if !inside {
        return;
    }
    let bit = u32(at - (*held).first);
    let bits = select(vec4(0u), vec4(1u << (bit % 32u)), vec4(bit / 32u) == vec4(0u, 1u, 2u, 3u));
    (*held).hits |= bits;
    if pool_fields(mesh_view_bindings::clustered_decals.decals[decal].tag,
        i32(mesh_view_bindings::clustered_decals.decals[decal].base_color_texture_index),
        i32(mesh_view_bindings::clustered_decals.decals[decal].normal_map_texture_index),
        i32(mesh_view_bindings::clustered_decals.decals[decal].metallic_roughness_texture_index), true, true) {
        (*held).pools |= bits;
    }
}

fn decal_list(in: VertexOutput, pbr_input: PbrInput, ranges: ClusterableObjectIndexRanges, binned: bool) -> DecalList {
    let world = pbr_input.world_position.xyz;
    let book = book_of(in);
    let clusters = cluster_decals(book, ranges);
    if !binned || clusters.end == clusters.start {
        return held_decals(clusters, world);
    }
    let grid = decal_bin(book, 0u);
    let clip_x = decal_bin(book, 1u);
    let clip_w = decal_bin(book, 2u);
    if grid.w != 1.0 || any(clip_x != mesh_view_bindings::view.clip_from_world[0]) || any(clip_w != mesh_view_bindings::view.clip_from_world[3]) {
        return held_decals(clusters, world);
    }
    let tile = vec2<u32>(pbr_input.frag_coord.xy / grid.y);
    let start = BIN_HEAD_TEXELS + (tile.y * u32(grid.x) + tile.x) * BIN_LIST_TEXELS;
    let counts = decal_bin(book, start).x;
    if counts < 0.0 {
        return held_decals(clusters, world);
    }
    let packed = u32(counts);
    let liquids = i32(packed / BIN_LISTED_SPAN);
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
    return i32(decal_bin(list.book, u32(list.binned) + entry / 4u)[entry % 4u]);
}

struct DecalWalk {
    at: i32,
    base_color_texture_index: i32,
    normal_map_texture_index: i32,
    metallic_roughness_texture_index: i32,
    gradient_texture_index: i32,
    uv: vec2<f32>,
    height: f32,
    tag: u32,
    world_position: vec3<f32>,
    axis: vec3<f32>,
    u_axis: vec3<f32>,
    v_axis: vec3<f32>,
    ahead_at: i32,
    ahead: i32,
}

fn decal_walk(list: DecalList, world: vec3<f32>) -> DecalWalk {
    return DecalWalk(list.start - 1, -1, -1, -1, -1, vec2(0.0), 0.0, 0u, world, vec3(0.0), vec3(0.0), vec3(0.0), -1, -1);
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
    if check && outside_box(local) {
        return false;
    }
    take_decal(walk, decal, local);
    return true;
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn take_decal(walk: ptr<function, DecalWalk>, decal: i32, local: vec3<f32>) {
    let m = mesh_view_bindings::clustered_decals.decals[decal].local_from_world;
    (*walk).base_color_texture_index = i32(mesh_view_bindings::clustered_decals.decals[decal].base_color_texture_index);
    (*walk).normal_map_texture_index = i32(mesh_view_bindings::clustered_decals.decals[decal].normal_map_texture_index);
    (*walk).metallic_roughness_texture_index = i32(mesh_view_bindings::clustered_decals.decals[decal].metallic_roughness_texture_index);
    (*walk).gradient_texture_index = i32(mesh_view_bindings::clustered_decals.decals[decal].emissive_texture_index);
    (*walk).uv = local.xy * vec2(1.0, -1.0) + vec2(0.5);
    (*walk).height = local.z;
    (*walk).tag = mesh_view_bindings::clustered_decals.decals[decal].tag;
    (*walk).axis = vec3(m[0].z, m[1].z, m[2].z);
    (*walk).u_axis = vec3(m[0].x, m[1].x, m[2].x);
    (*walk).v_axis = vec3(m[0].y, m[1].y, m[2].y);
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
fn projector_uv(walk: DecalWalk, point: vec2<f32>) -> vec2<f32> {
    let index = walk.metallic_roughness_texture_index;
    if index < 0 || walk.normal_map_texture_index >= 0 || (walk.tag & (PROJECTOR | WOUND)) != PROJECTOR || (walk.tag & 0x7u) == FB_LIQUID {
        return point;
    }
    let u = textureLoad(mesh_view_bindings::clustered_decal_textures[index], vec2<i32>(0, 0), 0);
    let v = textureLoad(mesh_view_bindings::clustered_decal_textures[index], vec2<i32>(1, 0), 0);
    let edge = textureLoad(mesh_view_bindings::clustered_decal_textures[index], vec2<i32>(2, 0), 0).xy;
    let q = 1.0 + u.w * point.x + v.w * point.y;
    if abs(q) < 1e-6 {
        return point;
    }
    let p = vec3(point, 1.0);
    let uv = vec2(dot(u.xyz, p), dot(v.xyz, p)) / q;
    return select(fract(uv), clamp(uv, edge, vec2(1.0) - edge), edge > vec2(0.0));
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

const POOL_WALL_TILE: u32 = 0x800000u;
const PUKE_SPLAT: u32 = 0x400000u;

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

@if(CLUSTERED_DECALS_ARE_USABLE)
fn pool_wanted(walk: DecalWalk, liquids: bool, floor_tiles: bool) -> bool {
    return pool_fields(walk.tag, walk.base_color_texture_index, walk.normal_map_texture_index, walk.metallic_roughness_texture_index, liquids, floor_tiles);
}

@if(CLUSTERED_DECALS_ARE_USABLE)
fn pool_fields(tag: u32, base_index: i32, normal_index: i32, rough_index: i32, liquids: bool, floor_tiles: bool) -> bool {
    if (tag & (PROJECTOR | 0x7u)) == (PROJECTOR | FB_LIQUID) {
        return liquids && (tag & PUKE_SPLAT) == 0u && ((tag & POOL_WALL_TILE) != 0u || floor_tiles)
            && rough_index >= 0;
    }
    if (tag & PROJECTOR) != 0u && base_index < 0 {
        return liquids && floor_tiles;
    }
    return normal_index >= 0;
}
