import bevy_render::view::View;

struct SkyParams {
    frame_size: vec2<u32>,
    reset: u32,
    rate: f32,
}

@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var<uniform> view: View;
@group(0) @binding(2) var<uniform> params: SkyParams;
@group(0) @binding(3) var source: texture_2d<f32>;
@group(0) @binding(4) var accumulated: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var mip_in: texture_2d<f32>;
@group(0) @binding(6) var mip_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var mips: texture_2d<f32>;
@group(0) @binding(8) var screen: texture_storage_2d<rgba32float, write>;

const GROUP_SIDE: u32 = 8u;
const PUBLISH_SIDE: u32 = 16u;
const PUBLISH_THREADS: u32 = PUBLISH_SIDE * PUBLISH_SIDE;
const FOLDED: u32 = PUBLISH_THREADS / 2u;
const MAP_SIDE: u32 = 32u;
const MAP_TEXELS: u32 = MAP_SIDE * MAP_SIDE;
const MIP_SIDE: u32 = 16u;
const MIP_TEXELS: u32 = 341u;
const SH_TERMS: u32 = 4u;
const SH_FROM: u32 = 8u;
const MIPS_FROM: u32 = 12u;
const PUBLISH_WIDTH: u32 = MIPS_FROM + MIP_TEXELS;
const PUBLISHED_TEXEL = vec2<u32>(4u, 0u);
const SKY_REACH: f32 = 1000.0;
const L1_FROM_COVARIANCE: f32 = 3.0;

var<workgroup> sums: array<array<vec4<f32>, SH_TERMS>, FOLDED>;

fn texel_direction(texel: vec2<u32>) -> vec3<f32> {
    let f = (vec2<f32>(texel) + 0.5) / f32(MAP_SIDE) * 2.0 - 1.0;
    let up = 1.0 - abs(f.x) - abs(f.y);
    let xz = select(f, (1.0 - abs(f.yx)) * sign(f), up < 0.0);
    return normalize(vec3(xz.x, up, xz.y));
}

// a = 1 when d lands on a sky pixel, rgb = the mean of the sky pixels around it; else all 0.
fn sky_seen(d: vec3<f32>) -> vec4<f32> {
    let clip = view.clip_from_world * vec4(view.world_position + d * SKY_REACH, 1.0);
    if clip.w <= 0.0 {
        return vec4(0.0);
    }
    let ndc = clip.xy / clip.w;
    if any(abs(ndc) > vec2(1.0)) {
        return vec4(0.0);
    }
    let last = vec2<i32>(params.frame_size) - 1;
    let centre = min(vec2<i32>((vec2(ndc.x, -ndc.y) * 0.5 + 0.5) * vec2<f32>(params.frame_size)), last);
    if textureLoad(frame, centre, 0).a != 0.0 {
        return vec4(0.0);
    }
    var sum = vec3(0.0);
    var count = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let pixel = textureLoad(frame, clamp(centre + vec2(x, y), vec2(0), last), 0);
            if pixel.a == 0.0 {
                sum += pixel.rgb;
                count += 1.0;
            }
        }
    }
    return vec4(sum / count, 1.0);
}

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn capture(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= vec2(MAP_SIDE)) {
        return;
    }
    let prev = textureLoad(source, id.xy, 0);
    let seen = sky_seen(texel_direction(id.xy));
    let reset = params.reset == 1u;
    var next = select(prev, vec4(0.0), reset);
    if seen.a > 0.0 {
        let w = max(params.rate, 1.0 - prev.a);
        let blended = vec4(mix(prev.rgb, seen.rgb, w), prev.a + (1.0 - prev.a) * params.rate);
        next = select(blended, vec4(seen.rgb, 1.0), reset);
    }
    textureStore(accumulated, id.xy, next);
}

fn merged(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>) -> vec4<f32> {
    let weight = a.a + b.a + c.a + d.a;
    let sum = a.rgb * a.a + b.rgb * b.a + c.rgb * c.a + d.rgb * d.a;
    return vec4(select(vec3(0.0), sum / weight, weight > 0.0), weight * 0.25);
}

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn downsample_first(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(mip_out)) {
        return;
    }
    let at = id.xy * 2u;
    textureStore(mip_out, id.xy, merged(
        textureLoad(source, at, 0),
        textureLoad(source, at + vec2(1u, 0u), 0),
        textureLoad(source, at + vec2(0u, 1u), 0),
        textureLoad(source, at + vec2(1u, 1u), 0),
    ));
}

@compute @workgroup_size(GROUP_SIDE, GROUP_SIDE, 1)
fn downsample(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(mip_out)) {
        return;
    }
    let at = id.xy * 2u;
    textureStore(mip_out, id.xy, merged(
        textureLoad(mip_in, at, 0),
        textureLoad(mip_in, at + vec2(1u, 0u), 0),
        textureLoad(mip_in, at + vec2(0u, 1u), 0),
        textureLoad(mip_in, at + vec2(1u, 1u), 0),
    ));
}

fn mip_texel(m: u32) -> vec4<f32> {
    var level = 0u;
    var first = 0u;
    var side = MIP_SIDE;
    while m >= first + side * side {
        first += side * side;
        side /= 2u;
        level++;
    }
    let local = m - first;
    return textureLoad(mips, vec2(local % side, local / side), level);
}

@compute @workgroup_size(PUBLISH_SIDE, PUBLISH_SIDE, 1)
fn publish(@builtin(local_invocation_index) index: u32) {
    if textureDimensions(screen).x < PUBLISH_WIDTH {
        return;
    }
    for (var m = index; m < MIP_TEXELS; m += PUBLISH_THREADS) {
        textureStore(screen, vec2(MIPS_FROM + m, 0u), mip_texel(m));
    }
    var own: array<vec4<f32>, SH_TERMS>;
    for (var t = index; t < MAP_TEXELS; t += PUBLISH_THREADS) {
        let at = vec2(t % MAP_SIDE, t / MAP_SIDE);
        let texel = textureLoad(source, at, 0);
        let d = texel_direction(at);
        let weighted = vec4(texel.rgb * texel.a, texel.a);
        own[0] += weighted;
        own[1] += weighted * d.y;
        own[2] += weighted * d.z;
        own[3] += weighted * d.x;
    }
    if index < FOLDED {
        sums[index] = own;
    }
    workgroupBarrier();
    if index >= FOLDED {
        for (var j = 0u; j < SH_TERMS; j++) {
            sums[index - FOLDED][j] += own[j];
        }
    }
    workgroupBarrier();
    for (var stride = FOLDED / 2u; stride > 0u; stride /= 2u) {
        if index < stride {
            for (var j = 0u; j < SH_TERMS; j++) {
                sums[index][j] += sums[index + stride][j];
            }
        }
        workgroupBarrier();
    }
    if index != 0u {
        return;
    }
    let weight = sums[0][0].a;
    let l0 = select(vec3(0.0), sums[0][0].rgb / weight, weight > 0.0);
    textureStore(screen, vec2(SH_FROM, 0u), vec4(l0, weight / f32(MAP_TEXELS)));
    for (var j = 1u; j < SH_TERMS; j++) {
        // Centred on L0 so a sky seen from one side only does not lean toward that side.
        let l1 = L1_FROM_COVARIANCE * (sums[0][j].rgb - l0 * sums[0][j].a) / weight;
        textureStore(screen, vec2(SH_FROM + j, 0u), vec4(select(vec3(0.0), l1, weight > 0.0), 0.0));
    }
    textureStore(screen, PUBLISHED_TEXEL, vec4(1.0, 0.0, 0.0, 0.0));
}
