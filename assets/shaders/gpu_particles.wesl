import bevy_pbr::render::mesh_view_bindings::{view, lights};
import package::p2_render::color::{blood_body, to_display, to_linear};
import package::p2_render::depth_surface::{eye_distance, normal_at, on_surface, world_at};
import package::p2_render::sun_shadow::{sun_index, sun_map_visibility};
import package::p2_render::sun_levels::LevelSource;

struct Droplet {
    place: vec4<f32>,
    velocity: vec4<f32>,
    colour: vec4<f32>,
    rect: vec4<f32>,
    shape: vec4<f32>,
    rest: vec4<f32>,
    light: vec4<f32>,
}

struct Push {
    place: vec4<f32>,
    speed: vec4<f32>,
}

const PUSHES: u32 = 8;
const STREAK: u32 = 1u;
const MIST: u32 = 2u;

struct Frame {
    seconds: f32,
    count: u32,
    pushes: u32,
    first: u32,
    push: array<Push, PUSHES>,
}

@group(1) @binding(0) var<storage, read_write> pool: array<Droplet>;
@group(1) @binding(1) var depth: texture_depth_2d;
@group(1) @binding(3) var<uniform> frame: Frame;
@group(1) @binding(4) var<storage, read> drawn: array<Droplet>;
@group(1) @binding(5) var texture_sampler: sampler;
@group(1) @binding(6) var texture_0: texture_2d<f32>;
@group(1) @binding(7) var texture_1: texture_2d<f32>;
@group(1) @binding(8) var texture_2: texture_2d<f32>;
@group(1) @binding(9) var texture_3: texture_2d<f32>;
@group(1) @binding(10) var texture_4: texture_2d<f32>;
@group(1) @binding(11) var texture_5: texture_2d<f32>;
@group(1) @binding(12) var texture_6: texture_2d<f32>;
@group(1) @binding(13) var texture_7: texture_2d<f32>;

const DRAG: f32 = 1.2;
const THICKNESS: f32 = 16.0;
const REST_SPEED: f32 = 25.0;
const RESTITUTION: f32 = 0.35;
const KEEP: f32 = 0.7;
const UNSUPPORTED: f32 = 6.0;
const LIFT: f32 = 0.4;
const SPIN: f32 = 10.0;
const MIST_DRAG: f32 = 6.0;
const UNPUSHED: f32 = 1.0;
const MIST_ALPHA: f32 = 0.7;
const MIST_BILLOW: f32 = 2.5;
const MIST_FILL: f32 = 0.55;
const MIST_ERODE: f32 = 0.6;
const MIST_THINNEST: f32 = 0.5;
const MIST_SOFT_UNITS: f32 = 8.0;
const STREAK_FULL_SPEED: f32 = 367.5;
const STREAK_LONGEST: f32 = 6.0;
const STREAK_WIDTH: f32 = 0.5;
const STREAK_DEPTH: f32 = 0.5;
const LIGHT_LIMIT: f32 = 2.0;

fn alive(d: Droplet) -> bool {
    return d.velocity.w > 0.0 && d.place.w < d.velocity.w;
}

fn lying(d: Droplet) -> bool {
    return dot(d.rest.xyz, d.rest.xyz) > 0.5;
}

fn spin_of(slot: u32) -> f32 {
    return (fract(sin(f32(slot) * 12.9898) * 43758.5453) * 2.0 - 1.0) * SPIN;
}

@compute @workgroup_size(64)
fn simulate(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= frame.count {
        return;
    }
    let slot = (frame.first + id.x) % arrayLength(&pool);
    let d = pool[slot];
    if !alive(d) {
        return;
    }
    let dt = frame.seconds;
    let kind = u32(d.shape.y);
    var age = d.place.w + dt;
    var pushed = vec3(0.0);
    let pushes = select(min(frame.pushes, PUSHES), 0u, d.rest.w == UNPUSHED);
    for (var i = 0u; i < pushes; i++) {
        let off = d.place.xyz - frame.push[i].place.xyz;
        let far = length(off);
        let reach = frame.push[i].place.w;
        if far < reach {
            let away = select(vec3(0.0), off / far, far > 1e-3);
            pushed += normalize(away + frame.push[i].speed.yzw + vec3(0.0, 1.0, 0.0)) * frame.push[i].speed.x * (1.0 - far / reach);
        }
    }
    let thrown = dot(pushed, pushed) > 0.0;
    let before = d.velocity.xyz + pushed;
    let was_lying = lying(d) && !thrown;
    var v = vec3(0.0);
    var p = d.place.xyz;
    var turn = d.shape.z;
    var rest = select(d.rest, vec4(0.0, 0.0, 0.0, d.rest.w), thrown);
    var life = d.velocity.w;
    if !was_lying {
        var drag = DRAG;
        if kind == MIST {
            drag = MIST_DRAG;
        } else if kind == STREAK {
            drag = d.rect.x;
        }
        v = before * exp(-drag * dt) - vec3(0.0, d.shape.w * dt, 0.0);
        p += v * dt;
        if kind != MIST {
            turn += spin_of(slot) * dt;
        }
    }
    let clip = view.clip_from_world * vec4(p, 1.0);
    let ndc = clip.xy / max(clip.w, 1e-4);
    if clip.w > 0.0 && all(abs(ndc) < vec2(1.0)) {
        let size = vec2<f32>(textureDimensions(depth));
        let pixel = clamp(vec2<i32>((ndc * vec2(0.5, -0.5) + 0.5) * size), vec2(1), vec2<i32>(size) - 2);
        let solid = textureLoad(depth, pixel, 0) > 0.0;
        let surface = world_at(depth, view.world_from_clip, pixel, size);
        let behind = eye_distance(view.view_from_world, p) - eye_distance(view.view_from_world, surface);
        if was_lying {
            if !solid || behind < -UNSUPPORTED {
                rest = vec4(0.0, 0.0, 0.0, d.rest.w);
            }
        } else if solid && kind != MIST {
            if behind > 0.0 && behind < THICKNESS {
                let n = normal_at(depth, view.world_from_clip, view.world_position, pixel, size, surface);
                let into = dot(v, n);
                if into < 0.0 && (kind == STREAK || d.rest.w == UNPUSHED) {
                    life = age;
                } else if into < 0.0 {
                    let along = (v - into * n) * KEEP;
                    let hop = -into * RESTITUTION;
                    v = along + hop * n;
                    p = on_surface(view.view_from_world, view.world_position, p, surface, n, LIFT);
                    if length(v) < REST_SPEED {
                        v = vec3(0.0);
                        rest = vec4(n, d.rest.w);
                    }
                }
            }
        }
    }
    pool[slot] = Droplet(vec4(p, age), vec4(v, life), d.colour, d.rect, vec4(d.shape.xy, turn, d.shape.w), rest, d.light);
}

struct DropletOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) @interpolate(flat) slot: u32,
    @location(3) local: vec2<f32>,
    @location(4) @interpolate(flat) kind: u32,
    @location(5) @interpolate(flat) puff: vec2<f32>,
    @location(6) @interpolate(flat) light: vec4<f32>,
    @location(7) world: vec3<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> DropletOutput {
    var out: DropletOutput;
    let d = drawn[index / 6u];
    if !alive(d) {
        out.position = vec4(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    // Two triangles (-1,-1) (1,-1) (1,1), (-1,-1) (1,1) (-1,1): bit v of each mask is that corner's positive axis.
    let v = index % 6u;
    let corner = vec2(select(-1.0, 1.0, ((0x16u >> v) & 1u) != 0u), select(-1.0, 1.0, ((0x34u >> v) & 1u) != 0u));
    let age = d.place.w / d.velocity.w;
    let half = d.colour.w;
    let turn = d.shape.z;
    let turned = vec2(corner.x * cos(turn) - corner.y * sin(turn), corner.x * sin(turn) + corner.y * cos(turn));
    var right = view.world_from_view[0].xyz;
    var up = view.world_from_view[1].xyz;
    if lying(d) {
        let n = d.rest.xyz;
        right = normalize(cross(n, select(vec3(0.0, 1.0, 0.0), vec3(1.0, 0.0, 0.0), abs(n.y) > 0.9)));
        up = cross(n, right);
    }
    var offset = (right * turned.x + up * turned.y) * half;
    var alpha = 1.0 - smoothstep(0.85, 1.0, age);
    let kind = u32(d.shape.y);
    let pixel = 2.0 * length(d.place.xyz - view.world_position.xyz) / (view.clip_from_view[1][1] * view.viewport.w);
    let share = min(1.0, half / pixel);
    if kind == MIST {
        let growth = age * (2.0 - age);
        offset *= growth;
        alpha = MIST_ALPHA * (1.0 - growth);
    } else if kind == STREAK {
        let forward = view.world_from_view[2].xyz;
        let speed = length(d.velocity.xyz);
        let motion = d.velocity.xyz - forward * dot(d.velocity.xyz, forward);
        let seen = length(motion);
        let along = select(up, motion / max(seen, 1e-4), seen > 1e-3);
        let side = normalize(cross(along, forward));
        let stretch = saturate(speed / STREAK_FULL_SPEED);
        let bead = half * (1.0 - age);
        let width = bead * STREAK_WIDTH * mix(0.5, 1.0, stretch);
        let reach = max(width, bead * mix(0.5, STREAK_LONGEST, stretch) * seen / max(speed, 1e-4));
        offset = side * corner.x * max(width, pixel) + along * (corner.y - 1.0) * max(reach, pixel);
        alpha *= min(1.0, width / pixel) * min(1.0, reach / pixel);
    } else if !lying(d) {
        offset *= max(half, pixel) / max(half, 1e-4);
        alpha *= share * share;
    }
    out.colour = vec4(d.colour.rgb, alpha);
    out.world = d.place.xyz + offset;
    out.position = view.clip_from_world * vec4(out.world, 1.0);
    out.local = corner;
    out.kind = kind;
    out.uv = mix(d.rect.xy, d.rect.zw, corner * 0.5 + 0.5);
    out.slot = u32(d.shape.x);
    out.puff = vec2(turn, age);
    out.light = d.light;
    return out;
}

fn lit(in: DropletOutput) -> vec3<f32> {
    var light = in.light.rgb;
    let sun = sun_index();
    if in.light.w > 0.0 && sun < lights.n_directional_lights {
        let to_sun = lights.directional_lights[sun].direction_to_light;
        let seen = sun_map_visibility(LevelSource(0u, 0u), sun, vec4(in.world, 1.0), to_sun, in.position.xy);
        light = min(light + to_display(lights.directional_lights[sun].color.rgb) * (seen * in.light.w), vec3(LIGHT_LIMIT));
    }
    return to_linear(in.colour.rgb * light);
}

fn texel(slot: u32, uv: vec2<f32>) -> vec4<f32> {
    switch slot {
        case 0u: { return textureSampleLevel(texture_0, texture_sampler, uv, 0.0); }
        case 1u: { return textureSampleLevel(texture_1, texture_sampler, uv, 0.0); }
        case 2u: { return textureSampleLevel(texture_2, texture_sampler, uv, 0.0); }
        case 3u: { return textureSampleLevel(texture_3, texture_sampler, uv, 0.0); }
        case 4u: { return textureSampleLevel(texture_4, texture_sampler, uv, 0.0); }
        case 5u: { return textureSampleLevel(texture_5, texture_sampler, uv, 0.0); }
        case 6u: { return textureSampleLevel(texture_6, texture_sampler, uv, 0.0); }
        default: { return textureSampleLevel(texture_7, texture_sampler, uv, 0.0); }
    }
}

fn billow_ramp(c: vec2<f32>, off: vec2<f32>) -> f32 {
    let q = vec2<u32>(vec2<i32>(c)) * vec2(1597334673u, 3812015801u);
    let h = (q.x ^ q.y) * 1597334673u;
    let way = vec2(f32(h >> 20u), f32((h >> 8u) & 0xfffu)) - 2047.5;
    return dot(way, off) * inverseSqrt(dot(way, way));
}

fn billow(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let low = mix(billow_ramp(i, f), billow_ramp(i + vec2(1.0, 0.0), f - vec2(1.0, 0.0)), u.x);
    let high = mix(billow_ramp(i + vec2(0.0, 1.0), f - vec2(0.0, 1.0)), billow_ramp(i + vec2(1.0, 1.0), f - vec2(1.0, 1.0)), u.x);
    return mix(low, high, u.y);
}

@fragment
fn fragment(in: DropletOutput) -> @location(0) vec4<f32> {
    let scene = textureLoad(depth, vec2<i32>(in.position.xy), 0);
    if in.position.z < scene {
        discard;
    }
    if in.kind == MIST {
        let at = in.local * MIST_BILLOW + in.puff.x * vec2(13.7, 7.3);
        let churn = billow(at) + 0.5 * billow(at * 2.03 + vec2(31.0, 17.0));
        let body = (1.0 - smoothstep(0.0, 1.0, dot(in.local, in.local))) * saturate(MIST_FILL + churn);
        let thin = in.puff.y * MIST_ERODE;
        let density = saturate((body - thin) / (1.0 - thin));
        let clip_near = view.clip_from_view[3][2];
        let soft = select(saturate((clip_near / scene - clip_near / in.position.z) / MIST_SOFT_UNITS), 1.0, scene <= 0.0);
        let a = in.colour.a * density * soft;
        if a <= 0.0 {
            return vec4(0.0);
        }
        return vec4(blood_body(mix(MIST_THINNEST, 1.0, density)) * lit(in) * a, a);
    }
    if in.kind == STREAK {
        let a = in.colour.a * (1.0 - in.local.x * in.local.x) * smoothstep(-1.0, 0.6, in.local.y);
        if a <= 0.0 {
            return vec4(0.0);
        }
        return vec4(blood_body(STREAK_DEPTH) * lit(in) * a, a);
    }
    let sampled = texel(in.slot, in.uv);
    let alpha = sampled.a * in.colour.a;
    if alpha <= 0.0 {
        return vec4(0.0);
    }
    return vec4(sampled.rgb * lit(in) * alpha, alpha);
}
