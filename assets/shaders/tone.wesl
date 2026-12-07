import package::p2_render::tone_curve::pbr_neutral;

struct Post {
    sun: vec4<f32>,
    tint: vec4<f32>,
    grade: vec4<f32>,
    lens: vec4<f32>,
    balance: vec4<f32>,
}

@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var<uniform> post: Post;
@group(0) @binding(3) var shafts: texture_2d<f32>;

const LUMINANCE: vec3<f32> = vec3(0.2126, 0.7152, 0.0722);
const RAY_REACH: f32 = 1.3;
const VIGNETTE_FROM: f32 = 0.35;

struct FullscreenOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

fn across(offset: vec2<f32>) -> f32 {
    return length(offset * vec2(post.sun.w, 1.0));
}

fn sun_shafts(uv: vec2<f32>) -> vec3<f32> {
    let reach = saturate(1.0 - across(post.sun.xy - uv) / RAY_REACH);
    return textureSampleLevel(shafts, scene_sampler, uv, 0.0).rgb * post.tint.rgb * (post.sun.z * reach * reach);
}

fn panini(uv: vec2<f32>, strength: f32, half: f32, zoom: f32, aspect: f32) -> vec2<f32> {
    let extent = vec2(half * aspect, half);
    let at = (uv * 2.0 - 1.0) * extent * zoom;
    let away = 1.0 + strength;
    let hyp_sq = at.x * at.x + away * away;
    let slant = at.x * strength;
    let to_cylinder = (-slant * at.x + away * sqrt(hyp_sq - slant * slant)) / hyp_sq;
    let on_cylinder = at * ((to_cylinder + strength) / away);
    return on_cylinder / (to_cylinder * extent) * 0.5 + 0.5;
}

@fragment
fn fragment(in: FullscreenOutput) -> @location(0) vec4<f32> {
    let from_middle = in.uv - vec2(0.5);
    var at = in.uv;
    if post.lens.y > 0.0 {
        at = panini(in.uv, post.lens.y, post.lens.z, post.lens.w, post.sun.w);
    }
    var color = textureSample(scene, scene_sampler, at).rgb;
    let fringe = post.lens.x;
    if fringe > 0.0 {
        let shift = from_middle * (2.0 * fringe * length(from_middle));
        color.r = textureSampleLevel(scene, scene_sampler, at + shift, 0.0).r;
        color.b = textureSampleLevel(scene, scene_sampler, at - shift, 0.0).b;
    }
    color = (color * post.grade.x + sun_shafts(at)) * post.balance.rgb;
    color = pbr_neutral(color);
    let grey = dot(color, LUMINANCE);
    color = max(mix(vec3(grey), color, post.grade.y), vec3(0.0));
    let shown = max((sqrt(color) - 0.5) * post.grade.z + 0.5, vec3(0.0));
    color = shown * shown;
    let corner = saturate((across(from_middle) - VIGNETTE_FROM) / (across(vec2(0.5)) - VIGNETTE_FROM));
    color *= 1.0 - post.grade.w * corner * corner;
    return vec4<f32>(saturate(color), 1.0);
}
