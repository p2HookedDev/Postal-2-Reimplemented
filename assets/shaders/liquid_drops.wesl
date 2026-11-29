import package::p2_render::liquid_look::{AirIn, AirOut, BLOOD_FULL_PATH, SHAPE_BLOOM, SHAPE_SEGMENT, SHAPE_SHEET, TAU, air_shade, hash1, is_puke, noise1, optics_of, pcg, pixel_units, puke_splat, puke_splat_sampler, surface_of, texture_lod, textured_surface};
import bevy_pbr::render::{
    mesh_view_bindings::view,
    view_transformations::position_world_to_clip,
};

const MOST_STREAK: f32 = 4.0;
const LEAST_STREAK: f32 = 0.8;
const TAIL_POW: f32 = 0.6;
const WOBBLE: f32 = 0.4;
const ROOM: f32 = 1.25;
const GROW_SECONDS: f32 = 0.0133;
const TEAR: f32 = 0.2;
const TEAR_CELLS: f32 = 1.7;
const TEAR_DRIFT: f32 = 0.8;
const ERODE_FROM: f32 = 0.5;
const ERODE_DEPTH: f32 = 1.25;
const SHEET_PIVOT: f32 = 0.4;
const SHEET_GROW_SHARE: f32 = 0.1335;
const SHEET_GROW_FULL: f32 = 0.7;
const SHEET_STRETCH_SPEED: f32 = 315.0;
const SHEET_WIDE_LEAST: f32 = 0.5;
const SHEET_WIDE_MOST: f32 = 1.5;
const SHEET_LONG_LEAST: f32 = 0.5;
const SHEET_LONG_MOST: f32 = 2.0;
const SHEET_EASE: f32 = 0.53;
const SHEET_SOFT: f32 = 0.3;
const SHEET_OPACITY: f32 = 2.0;
const SHEET_RELIEF: f32 = 0.12;
const SHEET_MOST_TILT: f32 = 0.35;
const SHEET_LOBES: u32 = 4u;
const SHEET_SATELLITES: u32 = 3u;
const BLOOM_LOBES: u32 = 5u;
const SPLAT_FLOOR: f32 = 0.3;
const SPLAT_RISE: f32 = 3.9;
const SEGMENT_ROOM: f32 = 1.2;
const SEGMENT_NEAR: f32 = 0.05;
const SEGMENT_SWALLOWED: f32 = 1e-4;

// Matches `drop_record` in `liquids/air_draw.rs`; the first record is a header with the drop count in `life`.
struct DropRecord {
    center: vec3<f32>,
    life: f32,
    way: vec3<f32>,
    seed: f32,
    light: vec3<f32>,
    age: f32,
    look: vec4<f32>,
}

@group(3) @binding(15) var<storage, read> drops: array<DropRecord>;

struct GridIn {
    @location(0) position: vec3<f32>,
}

@vertex
fn vertex(grid: GridIn) -> AirOut {
    let quad = u32(grid.position.x + 0.5);
    let corner = u32(grid.position.y + 0.5);
    if quad >= u32(drops[0].life) {
        var out: AirOut;
        out.position = vec4(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    let record = drops[quad + 1u];
    let corners = vec2(select(-1.0, 1.0, corner == 1u || corner == 2u), select(-1.0, 1.0, corner >= 2u));
    if abs(record.look.z - SHAPE_SEGMENT) < 0.5 {
        return segment_vertex(record, corners);
    }
    if record.look.z > SHAPE_SHEET - 0.5 {
        return sheet_vertex(record, corners);
    }
    let grown = 1.0 - exp(-record.age / GROW_SECONDS);
    let look = vec4(record.look.x * grown, record.look.yzw);
    let in = AirIn(record.center, record.way, corners, vec4(record.light, record.seed), look, vec4(record.age, record.life, 0.0, 0.0));
    let radius = max(in.look.x, pixel_units(in.center));
    let speed = length(in.way);
    let toward = select(vec3(0.0, -1.0, 0.0), in.way / max(speed, 1e-6), speed > 1e-6);
    let axis = toward * clamp(speed, LEAST_STREAK * in.look.x, MOST_STREAK * in.look.x);
    let to_eye = normalize(view.world_position.xyz - in.center);
    let flat = axis - to_eye * dot(axis, to_eye);
    let up = normalize(select(flat, cross(to_eye, vec3(1.0, 0.0, 0.0)), dot(flat, flat) < 1e-8));
    let side = normalize(cross(up, to_eye));
    let half_length = length(flat) * 0.5;
    var out: AirOut;
    out.half = vec2(radius, half_length);
    let edge = 0.5 * pixel_units(in.center);
    out.local = vec2(in.corner.x * (radius * ROOM + edge), in.corner.y * (half_length + radius + edge));
    let world = in.center - axis * 0.5 + side * out.local.x + up * out.local.y;
    out.side = side;
    out.up = up;
    out.position = position_world_to_clip(world);
    out.world = world;
    out.light = in.light.rgb;
    out.look = in.look;
    out.seed = in.light.w;
    out.axis = in.axis;
    return out;
}

@fragment
fn fragment(in: AirOut) -> @location(0) vec4<f32> {
    if abs(in.look.z - SHAPE_SEGMENT) < 0.5 {
        return segment_fragment(in);
    }
    if in.look.z > SHAPE_SHEET - 0.5 {
        return sheet_fragment(in);
    }
    let pixel = pixel_units(in.world);
    let radius = max(in.look.x, pixel);
    let area = min(1.0, in.look.x / pixel);
    let to_eye = normalize(view.world_position.xyz - in.world);
    let seed = in.seed;
    let s = in.local.y;
    let x = in.local.x;
    var w: f32;
    var lean: f32;
    if s >= in.half.y {
        let ahead = s - in.half.y;
        w = sqrt(max(radius * radius - ahead * ahead, 0.0));
        lean = ahead;
    } else {
        let span = 2.0 * in.half.y + radius;
        let t = max((s + in.half.y + radius) / span, 1e-4);
        w = radius * pow(t, TAIL_POW);
        lean = -radius * radius * TAIL_POW * pow(t, 2.0 * TAIL_POW - 1.0) / span;
    }
    let right = select(0.0, 9.0, x > 0.0);
    let ragged = optics_of(in.look.y).ragged;
    w *= 1.0 + ragged * WOBBLE * (noise1(s / radius * 1.3 + seed * 41.0 + right) - 0.5);
    let age = in.axis.x;
    let torn = 0.5 * (noise1(s / radius * TEAR_CELLS + seed * 67.0 + age * TEAR_DRIFT) + noise1(x / radius * TEAR_CELLS + seed * 23.0));
    let late = smoothstep(ERODE_FROM, 1.0, age / in.axis.y);
    w -= ((ragged * TEAR + late) * torn + late * ERODE_DEPTH) * radius;
    let cover = saturate((w - abs(x)) / pixel + 0.5) * area * area;
    if cover <= 0.0 {
        discard;
    }
    let body = max(w, 0.0);
    let z = sqrt(max(body * body - x * x, 0.0));
    let n = normalize(in.side * x + in.up * lean + to_eye * max(z, 1e-4));
    var surface = surface_of(in.look.y, in.local / radius + vec2(seed * 31.0));
    if is_puke(in.look.y) && textureDimensions(puke_splat).x > 1u {
        let extent = vec2(radius * ROOM, in.half.y + radius);
        let turn = seed * TAU;
        let p = in.local / (2.0 * extent);
        let uv = vec2(cos(turn) * p.x - sin(turn) * p.y, sin(turn) * p.x + cos(turn) * p.y) + 0.5;
        let side = vec2<f32>(textureDimensions(puke_splat));
        let lod = texture_lod(max(side.x, side.y), 2.0 * min(extent.x, extent.y), pixel);
        let texel = textureSampleLevel(puke_splat, puke_splat_sampler, fract(uv), lod);
        surface = textured_surface(surface, in.look.y, texel.rgb, smoothstep(0.0, 0.3, texel.a));
    }
    return air_shade(in.world, n, 2.0 * z, in.look, in.light, in.position, cover, 0.0, surface);
}

fn segment_vertex(record: DropRecord, corners: vec2<f32>) -> AirOut {
    let a = record.center;
    let b = record.center + record.way;
    let eye = view.world_position.xyz;
    let middle = 0.5 * (a + b);
    let toward = middle - eye;
    let ahead = select(-view.world_from_view[2].xyz, normalize(toward), dot(toward, toward) > 1e-6);
    let depth = max(dot(toward, ahead), 1e-3);
    let near_a = max(dot(a - eye, ahead), SEGMENT_NEAR * depth);
    let near_b = max(dot(b - eye, ahead), SEGMENT_NEAR * depth);
    let seen_a = eye + (a - eye) * (depth / near_a);
    let seen_b = eye + (b - eye) * (depth / near_b);
    let widest = max(record.look.x / near_a, record.look.w / near_b) * depth * SEGMENT_ROOM + pixel_units(middle);
    let span = seen_b - seen_a;
    let flat = span - ahead * dot(span, ahead);
    let fallback = cross(ahead, select(vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), abs(ahead.x) > 0.9));
    let up = normalize(select(flat, fallback, dot(flat, flat) < 1e-8));
    let side = normalize(cross(up, ahead));
    let centre = 0.5 * (seen_a + seen_b);
    let extent = vec2(widest, 0.5 * length(flat) + widest);
    let world = centre + side * (corners.x * extent.x) + up * (corners.y * extent.y);
    var out: AirOut;
    out.position = position_world_to_clip(world);
    out.world = world;
    out.side = a;
    out.up = b;
    out.local = corners * extent;
    out.half = extent;
    out.light = record.light;
    out.look = record.look;
    out.seed = record.seed;
    out.axis = vec4(record.age, record.life, 0.0, 0.0);
    return out;
}

fn segment_fragment(in: AirOut) -> vec4<f32> {
    let a = in.side;
    let b = in.up;
    let ra = in.look.x;
    let rb = in.look.w;
    let eye = view.world_position.xyz;
    let rd = normalize(in.world - eye);
    let middle = 0.5 * (a + b);
    let reach = 0.5 * distance(a, b) + max(ra, rb) + 1.0;
    let ro = eye + rd * max(dot(middle - eye, rd) - reach, 0.0);
    let ba = b - a;
    let across = ba - rd * dot(ba, rd);
    let to_a = (a - ro) - rd * dot(a - ro, rd);
    let lean = dot(across, across);
    let u = select(saturate(-dot(to_a, across) / max(lean, 1e-12)), select(0.0, 1.0, rb > ra), lean < 1e-8);
    let axis = a + ba * u;
    let nearest = ro + rd * dot(axis - ro, rd);
    let gap = distance(nearest, axis);
    let r = mix(ra, rb, u);
    let pixel = pixel_units(nearest);
    let cover = saturate(0.5 + (r - gap) / pixel) - saturate(0.5 - (r + gap) / pixel);
    if cover <= 0.0 {
        discard;
    }
    let hit = round_cone_hit(ro, rd, a, b, ra, rb);
    var p = nearest;
    var n = select(-rd, (nearest - axis) / max(gap, 1e-6), gap > 1e-6);
    var thickness = 0.0;
    if hit.x >= 0.0 {
        p = ro + rd * hit.x;
        n = hit.yzw;
        let far = dot(middle - ro, rd) + reach;
        let back = round_cone_hit(ro + rd * far, -rd, a, b, ra, rb);
        thickness = select(0.0, max(far - back.x - hit.x, 0.0), back.x >= 0.0);
    }
    let clip = position_world_to_clip(p);
    let frag = vec4(in.position.xy, select(in.position.z, clip.z / max(clip.w, 1e-6), clip.w > 1e-6), in.position.w);
    let surface = surface_of(in.look.y, p.xz * 0.5 + vec2(in.seed * 31.0));
    return air_shade(p, n, thickness, in.look, in.light, frag, cover, 0.0, surface);
}

fn round_cone_hit(ro: vec3<f32>, rd: vec3<f32>, a: vec3<f32>, b: vec3<f32>, ra: f32, rb: f32) -> vec4<f32> {
    let ba = b - a;
    let oa = ro - a;
    let ob = ro - b;
    let rr = ra - rb;
    let m0 = dot(ba, ba);
    let d2 = m0 - rr * rr;
    if d2 <= SEGMENT_SWALLOWED {
        return ball_hit(ro, rd, select(b, a, ra >= rb), max(ra, rb));
    }
    let m1 = dot(ba, oa);
    let m2 = dot(ba, rd);
    let m3 = dot(rd, oa);
    let m5 = dot(oa, oa);
    let m6 = dot(ob, rd);
    let m7 = dot(ob, ob);
    let k2 = d2 - m2 * m2;
    let k1 = d2 * m3 - m1 * m2 + m2 * rr * ra;
    let k0 = d2 * m5 - m1 * m1 + m1 * rr * ra * 2.0 - m0 * ra * ra;
    let h = k1 * k1 - k0 * k2;
    if h < 0.0 {
        return vec4(-1.0, 0.0, 0.0, 0.0);
    }
    if abs(k2) > 1e-9 {
        let t = (-sqrt(h) - k1) / k2;
        let y = m1 - ra * rr + t * m2;
        if y > 0.0 && y < d2 {
            return vec4(t, normalize(d2 * (oa + t * rd) - ba * y));
        }
    }
    let h1 = m3 * m3 - m5 + ra * ra;
    let h2 = m6 * m6 - m7 + rb * rb;
    var hit = vec4(-1.0, 0.0, 0.0, 0.0);
    if h1 > 0.0 {
        let t = -m3 - sqrt(h1);
        hit = vec4(t, (oa + t * rd) / ra);
    }
    if h2 > 0.0 {
        let t = -m6 - sqrt(h2);
        if hit.x < 0.0 || t < hit.x {
            hit = vec4(t, (ob + t * rd) / rb);
        }
    }
    return hit;
}

fn ball_hit(ro: vec3<f32>, rd: vec3<f32>, centre: vec3<f32>, radius: f32) -> vec4<f32> {
    let oc = ro - centre;
    let b = dot(oc, rd);
    let h = b * b - dot(oc, oc) + radius * radius;
    if h < 0.0 {
        return vec4(-1.0, 0.0, 0.0, 0.0);
    }
    let t = -b - sqrt(h);
    return vec4(t, (oc + t * rd) / max(radius, 1e-4));
}

fn sheet_vertex(record: DropRecord, corners: vec2<f32>) -> AirOut {
    let bloom = abs(record.look.z - SHAPE_BLOOM) < 0.5;
    let t = saturate(record.age / max(record.life, 1e-4));
    let speed = length(record.way);
    let aim = record.way / max(speed, 1e-6);
    let stretch = saturate(speed / SHEET_STRETCH_SPEED);
    let grown = select(sheet_grow(t), t * (2.0 - t), bloom);
    let extent = 0.5 * grown * vec2(record.look.w * mix(SHEET_WIDE_LEAST, SHEET_WIDE_MOST, stretch), record.look.x * mix(SHEET_LONG_LEAST, SHEET_LONG_MOST, stretch));
    let to_eye = normalize(view.world_position.xyz - record.center);
    let flat = aim - to_eye * dot(aim, to_eye);
    let up = select(aim, normalize(select(flat, cross(to_eye, vec3(1.0, 0.0, 0.0)), dot(flat, flat) < 1e-8)), bloom);
    let across = cross(up, to_eye);
    let fallback = cross(up, select(vec3(0.0, 1.0, 0.0), vec3(1.0, 0.0, 0.0), abs(up.y) > 0.9));
    let side = normalize(select(across, fallback, dot(across, across) < 1e-8));
    let centre = record.center + up * (select(SHEET_PIVOT, 0.0, bloom) * 2.0 * extent.y);
    var out: AirOut;
    out.half = extent;
    out.local = corners * extent;
    let world = centre + side * out.local.x + up * out.local.y;
    out.side = side;
    out.up = up;
    out.position = position_world_to_clip(world);
    out.world = world;
    out.light = record.light;
    out.look = record.look;
    out.seed = record.seed;
    out.axis = vec4(record.age, record.life, 0.0, 0.0);
    return out;
}

fn sheet_grow(t: f32) -> f32 {
    return min((1.0 - exp(-t / SHEET_GROW_SHARE)) / (1.0 - exp(-SHEET_GROW_FULL / SHEET_GROW_SHARE)), 1.0);
}

fn sheet_fragment(in: AirOut) -> vec4<f32> {
    let bloom = abs(in.look.z - SHAPE_BLOOM) < 0.5;
    let extent = max(in.half, vec2(1e-4));
    let p = in.local / extent;
    var splat: Splat;
    if bloom {
        splat = bloom_splat(p, in.seed);
    } else {
        splat = sheet_splat(p, in.seed);
    }
    let t = saturate(in.axis.x / max(in.axis.y, 1e-4));
    let dissolve = t * t * select(1.0 + SHEET_EASE * (1.0 - t), 1.0, bloom);
    let soft = max(SHEET_SOFT, length(splat.slope / extent) * pixel_units(in.world));
    let cover = saturate(SHEET_OPACITY * saturate((splat.t - dissolve) / soft));
    if cover <= 0.0 {
        discard;
    }
    let to_eye = normalize(view.world_position.xyz - in.world);
    let face = normalize(cross(in.side, in.up));
    let tilt = (in.side * splat.slope.x + in.up * splat.slope.y) * SHEET_RELIEF;
    let n = normalize(select(face, -face, dot(face, to_eye) < 0.0) - tilt * min(1.0, SHEET_MOST_TILT / max(length(tilt), 1e-4)));
    return air_shade(in.world, n, splat.t * BLOOD_FULL_PATH, in.look, in.light, in.position, cover, 0.0, surface_of(in.look.y, p));
}

struct Splat {
    t: f32,
    slope: vec2<f32>,
}

fn lump(p: vec2<f32>, at: vec2<f32>, radius: f32, amount: f32) -> vec3<f32> {
    let d = p - at;
    let k = 1.0 / (radius * radius);
    let e = amount * exp(-dot(d, d) * k);
    return vec3(e, d * (-2.0 * k * e));
}

fn shaped(field: vec3<f32>, p: vec2<f32>, seed: f32) -> Splat {
    let fray = 0.65 + 0.45 * gradient2(p * 2.5 + seed * 37.0) + 0.25 * gradient2(p * 6.0 + seed * 53.0 + 17.0);
    let raw = field.x * fray - SPLAT_FLOOR;
    if raw <= 0.0 {
        return Splat(0.0, vec2(0.0));
    }
    let t = 1.0 - exp(-SPLAT_RISE * raw);
    return Splat(t, field.yz * (fray * SPLAT_RISE * (1.0 - t)));
}

fn sheet_splat(p: vec2<f32>, seed: f32) -> Splat {
    let wander = vec4(hash1(seed + 1.0), hash1(seed + 2.0), hash1(seed + 3.0), hash1(seed + 4.0)) - 0.5;
    let head = vec2(0.2 * wander.x, 0.35);
    var field = lump(p, head, 0.5, 1.0);
    field += lump(p, vec2(0.2 * wander.y, -0.1), 0.34, 0.9);
    field += lump(p, vec2(0.16 * wander.z, -0.5), 0.22, 0.75);
    field += lump(p, vec2(0.1 * wander.w, -0.78), 0.12, 0.6);
    for (var k = 0u; k < SHEET_LOBES; k++) {
        let a = hash1(seed + 5.0 + f32(k));
        let flank = select(-1.0, 1.0, (k & 1u) == 0u);
        let rise = 0.5 * (hash1(seed + 9.0 + f32(k)) - 0.5);
        field += lump(p, head + vec2(flank * (0.36 + 0.12 * a), rise), 0.14 + 0.06 * a, 0.8);
    }
    for (var k = 0u; k < SHEET_SATELLITES; k++) {
        let a = hash1(seed + 13.0 + f32(k));
        let aside = 1.1 * (hash1(seed + 17.0 + f32(k)) - 0.5);
        field += lump(p, vec2(aside, 0.7 + 0.15 * a), 0.05 + 0.03 * a, 0.55);
    }
    return shaped(field, p, seed);
}

fn bloom_splat(p: vec2<f32>, seed: f32) -> Splat {
    var field = lump(p, vec2(0.0), 0.55, 1.0);
    for (var k = 0u; k < BLOOM_LOBES; k++) {
        let a = hash1(seed + 21.0 + f32(k));
        let turn = TAU * (f32(k) + 0.6 * a) / f32(BLOOM_LOBES);
        field += lump(p, vec2(cos(turn), sin(turn)) * (0.32 + 0.12 * a), 0.2 + 0.08 * a, 0.75);
    }
    return shaped(field, p, seed);
}

fn gradient2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let low = mix(ramp(i, f), ramp(i + vec2(1.0, 0.0), f - vec2(1.0, 0.0)), u.x);
    let high = mix(ramp(i + vec2(0.0, 1.0), f - vec2(0.0, 1.0)), ramp(i + vec2(1.0, 1.0), f - vec2(1.0, 1.0)), u.x);
    return saturate(0.5 + mix(low, high, u.y));
}

fn ramp(cell: vec2<f32>, off: vec2<f32>) -> f32 {
    let c = vec2<u32>(vec2<i32>(cell));
    let turn = f32(pcg(c.x ^ pcg(c.y))) * (TAU / 4294967296.0);
    return dot(vec2(cos(turn), sin(turn)), off);
}
