import package::p2_render::noise::{pcg, shape_noise, unit_of};

const SIDE: i32 = 128;
const TEXELS: u32 = 16384u;
const APRON: i32 = 2;
const TEXEL_UU: f32 = 2.0;
const AREA: f32 = 4.0;
const WALL: f32 = 1e29;
// Published heights are relative to the tile's middle and kept within HEIGHT_MOST, so a half float tells NO_FLOOR apart.
const NO_FLOOR: f32 = 60000.0;
const HEIGHT_MOST: f32 = 16384.0;
const EMPTY: f32 = 1e-4;
const SHARE_SCALE: f32 = 0.98;
const BLOOD: f32 = 3.0;
const PUKE: f32 = 4.0;
const BLOODY_PUKE: f32 = 5.0;
const GAS: f32 = 1.0;
const URINE: f32 = 2.0;
const BLOODY_URINE: f32 = 7.0;
const NAPALM: f32 = 8.0;
// Fire rides in the kind's whole part as (heat * 32 + scorch) * KINDS; `publish` passes FIRE_BASE + heat * 32 + scorch.
const KINDS: f32 = 16.0;
const LEVELS: f32 = 31.0;
const FIRE_BASE: f32 = 1024.0;
const FUEL: f32 = 0.02;
const SPREAD: f32 = 45.0;
const BURN: f32 = 0.1;
const NAPALM_BURN: f32 = 0.4;
const CHAR: f32 = 0.6;
const DIE: f32 = 3.0;
const SCORCH_LIFE: f32 = 40.0;
const ADDS: u32 = 1u;
const JET: u32 = 4u;
const BURNING: u32 = 2u;
const PASTE_FILM: f32 = 0.8;
const BLOODY_PUKE_SHARE: f32 = 0.6;
const BLOODY_URINE_SHARE: f32 = 0.25;
const SLOPE_FILM: f32 = 0.3;
const SLOPE_LOW: f32 = 0.15;
const SLOPE_HIGH: f32 = 0.8;
const CLIFF_UU: f32 = 5.0;
const SPILL_TEXELS: f32 = 3.0;
const HOLD_BAND: f32 = 4.0;
const FLUX_MOST: f32 = 60000.0;
// Constants here mirror `liquids/`; bit k of a reach word marks liquid that could run off toward `WAYS[k]`.
const WET: u32 = 16u;
const REFILL: f32 = 3.0;
const KICK_BELOW: f32 = 12.0;
const SURGE: f32 = 1.0;
const THROWN: f32 = 0.4;
const BLAST: u32 = 0u;
const MOVER: u32 = 1u;
const TRAIL: u32 = 2u;
const IMPULSE: u32 = 3u;
const PICK: u32 = 4u;
const PICK_RATE: f32 = 5.0;
const PICK_FILM: f32 = 0.15;
const PICK_ABOVE: f32 = 4.0;
const BLOODY: f32 = 0.15;
const MOVER_FLOW: f32 = 1.0;
// `reached`: reach words, four words per probed kick, the wall bead count and four words each,
// then per load slot its taken volume (1/256 cubic units) and top kind word, and the step seed.
const PROBES_FROM: u32 = 64u;
const MOST_PROBES: u32 = 8u;
const EMIT_FROM: u32 = 96u;
const MOST_EMITS: u32 = 64u;
const EMIT_WORDS: u32 = 4u;
const EMPTIED_SCALE: f32 = 256.0;
const LOAD_FROM: u32 = 353u;
const MOST_CARRIERS: u32 = 48u;
const LOAD_WORDS: u32 = 2u;
const LOAD_SCALE: f32 = 256.0;
const TAG_AT: u32 = 449u;
const PUSHED_FILM: f32 = 0.15;
const BLOOD_DAMPING: f32 = 0.97;
const WALL_FILM: f32 = 0.6;
const FINGER_TEXELS: f32 = 3.0;
const WALL_STEEP: f32 = 2.0;
const BEAD: f32 = 2.0;
// Emit texel word: texel in bits 0-13, kind 14-15, way in 256ths of a turn 16-23, speed in SPEED_STEPs 24-31.
const FOOT: u32 = 0u;
const DRIP: u32 = 1u;
const SPILL: u32 = 2u;
const BOW: u32 = 3u;
const SPEED_STEP: f32 = 4.0;
const TURN: f32 = 6.28318531;
const PENDANTS: u32 = 12u;
const DRIP_BEAD: f32 = 1.5;
const SPILL_RATE: f32 = 3.0;
const SPILL_SHARE: f32 = 0.5;
const LEAST_THROW: f32 = 0.25;
const BOW_SPEED: f32 = 80.0;
const BOW_RATE: f32 = 6.0;
const BOW_SHARE: f32 = 0.3;
const BOW_DEPTH: f32 = 2.0;
const BOW_BAND: f32 = 2.0;
const BOW_AHEAD: f32 = 0.5;
const BOW_PACE: f32 = 1.2;

struct Step {
    seconds: f32,
    film: f32,
    drying: f32,
    pull: f32,
    damping: f32,
    seed: u32,
    elapsed: f32,
    pad: f32,
}

struct Slot {
    around: array<i32, 9>,
    first_source: u32,
    sources: u32,
    atlas_x: u32,
    atlas_y: u32,
    mid: f32,
    first_kick: u32,
    kicks: u32,
    plane: u32,
    down: f32,
}

// `Kick` in `liquids/kicks.rs`: a blast in one tile's texels, its middle's height in the units of `floors`.
struct Kick {
    x: f32,
    y: f32,
    z: f32,
    reach: f32,
    crater: f32,
    push: f32,
    way_x: f32,
    way_y: f32,
    age: f32,
    wave: u32,
    probe: u32,
    kind: u32,
}

struct Source {
    x: f32,
    y: f32,
    radius: f32,
    amount: f32,
    kind: f32,
    adds: u32,
    seed: u32,
    z: f32,
    grade_x: f32,
    grade_y: f32,
}

const SHAPE_LOBES: f32 = 0.8;
const SHAPE_LOBE: f32 = 0.35;
const SHAPE_BUMPS: f32 = 2.6;
const SHAPE_BUMP: f32 = 0.07;
const SHAPE_LEAST: f32 = 3.0;
const SHAPE_REACH: f32 = 1.45;

fn cover_of(radius: f32, rel: vec2<f32>) -> f32 {
    return saturate(radius - length(rel) + 0.5);
}

fn outline_of(source: Source, rel: vec2<f32>) -> f32 {
    let way = rel / max(length(rel), 1e-3);
    let s = vec2(unit_of(pcg(source.seed)), unit_of(pcg(source.seed ^ 0x68e31da4u))) * 256.0;
    let watery = source.kind == URINE || source.kind == BLOODY_URINE;
    let paste = source.kind == PUKE || source.kind == BLOODY_PUKE;
    let fuel = source.kind == GAS;
    let lobes = shape_noise(way * select(SHAPE_LOBES, 1.65, watery || paste) + s) - 0.5;
    let bumps = shape_noise(way * select(SHAPE_BUMPS, 5.2, watery || paste) + s.yx) - 0.5;
    var profile = lobes * SHAPE_LOBE + bumps * SHAPE_BUMP;
    if watery {
        profile = 0.22 * lobes + 0.22 * bumps;
    } else if paste {
        profile = 0.32 * lobes + 0.12 * bumps;
    } else if fuel {
        profile = 0.13 * lobes + 0.06 * bumps + 0.04;
    }
    return source.radius + 2.0 * profile * max(source.radius - SHAPE_LEAST, 0.0);
}

@group(0) @binding(0) var<uniform> step: Step;
@group(0) @binding(1) var<storage, read> slots: array<Slot>;
@group(0) @binding(2) var<storage, read> live: array<u32>;
@group(0) @binding(3) var<storage, read> sources: array<Source>;
@group(0) @binding(4) var<storage, read> water_in: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read_write> water_out: array<vec2<f32>>;
@group(0) @binding(6) var<storage, read_write> flux: array<vec2<u32>>;
@group(0) @binding(7) var<storage, read> floors: array<f32>;
@group(0) @binding(8) var atlas: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var<storage, read_write> reached: array<atomic<u32>>;
@group(0) @binding(10) var<storage, read> kicks: array<Kick>;
@group(0) @binding(11) var<storage, read_write> held: array<f32>;

var<private> WAYS: array<vec2<i32>, 4> = array<vec2<i32>, 4>(vec2(-1, 0), vec2(1, 0), vec2(0, -1), vec2(0, 1));

fn texel_of(slot: u32, x: i32, y: i32) -> i32 {
    let dx = select(select(0, 1, x >= SIDE), -1, x < 0);
    let dy = select(select(0, 1, y >= SIDE), -1, y < 0);
    var other = i32(slot);
    if (dx | dy) != 0 {
        other = slots[slot].around[(dy + 1) * 3 + dx + 1];
    }
    if other < 0 || abs(x - dx * SIDE) >= SIDE || abs(y - dy * SIDE) >= SIDE {
        return -1;
    }
    return other * i32(TEXELS) + (y - dy * SIDE) * SIDE + x - dx * SIDE;
}

fn outflow(i: u32) -> vec4<f32> {
    let f = flux[i];
    return vec4(unpack2x16float(f.x), unpack2x16float(f.y));
}

fn kind_of(w: vec2<f32>) -> f32 {
    let whole = floor(w.y);
    return whole - KINDS * floor(whole / KINDS);
}

fn fire_of(w: vec2<f32>) -> vec2<f32> {
    let code = floor(floor(w.y) / KINDS);
    let heat = floor(code / 32.0);
    return vec2(heat, code - heat * 32.0);
}

fn burns(kind: f32) -> bool {
    return kind == GAS || kind == NAPALM;
}

fn share_of(w: vec2<f32>) -> f32 {
    return fract(w.y) / SHARE_SCALE;
}

fn blood_in(kind: f32, share: f32) -> f32 {
    return select(saturate(share), 1.0, kind == BLOOD);
}

fn film_of(kind: f32, share: f32) -> f32 {
    return select(step.film, mix(step.film, PASTE_FILM, 1.0 - saturate(share)), kind == PUKE);
}

fn packed(depth: f32, kind: f32, share: f32, fire: vec2<f32>, dither: f32) -> vec2<f32> {
    let q = clamp(floor(fire + dither), vec2(0.0), vec2(LEVELS));
    let code = (q.x * 32.0 + q.y) * KINDS;
    if depth <= EMPTY {
        return vec2(0.0, code);
    }
    return vec2(depth, code + kind + saturate(share) * SHARE_SCALE);
}

struct Here {
    slot: u32,
    x: i32,
    y: i32,
    index: u32,
}

fn here(id: vec3<u32>) -> Here {
    let slot = live[id.z];
    return Here(slot, i32(id.x), i32(id.y), slot * TEXELS + id.y * u32(SIDE) + id.x);
}

fn wall_base_film(at: Here, w: vec2<f32>) -> f32 {
    let grain = shape_noise(vec2(f32(at.x) / FINGER_TEXELS, f32(at.y) / (8.0 * FINGER_TEXELS)) + f32(pcg(at.slot) & 1023u));
    return WALL_FILM * film_of(kind_of(w), share_of(w)) * mix(0.5, 1.5, grain);
}

fn film_under(at: Here, w: vec2<f32>, kind: f32, share: f32, slope: f32) -> f32 {
    let slot = slots[at.slot];
    if slot.plane == 1u && slot.down > 0.0 {
        return wall_base_film(at, w);
    }
    return film_of(kind, share) * mix(1.0, SLOPE_FILM, smoothstep(SLOPE_LOW, SLOPE_HIGH, slope));
}

fn slope_at(at: Here, floor_here: f32) -> f32 {
    var lowest = floor_here;
    for (var k = 0; k < 4; k++) {
        let j = texel_of(at.slot, at.x + WAYS[k].x, at.y + WAYS[k].y);
        if j >= 0 && floors[j] < WALL && floor_here - floors[j] <= CLIFF_UU {
            lowest = min(lowest, floors[j]);
        }
    }
    return (floor_here - lowest) / TEXEL_UU;
}

@compute @workgroup_size(8, 8, 1)
fn hold(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = here(id);
    let slot = slots[at.slot];
    let floor_here = floors[at.index];
    if floor_here >= WALL || slot.sources == 0u {
        held[at.index] = 0.0;
        return;
    }
    var w = water_out[at.index];
    var depth = w.x;
    var kind = kind_of(w);
    var share = share_of(w);
    var fire = fire_of(w);
    let middle = vec2(f32(at.x), f32(at.y)) + 0.5;
    var refill = 1.0;
    for (var k = 0u; k < slot.kicks; k++) {
        let blast = kicks[slot.first_kick + k];
        if blast.kind == IMPULSE || blast.kind == PICK {
            continue;
        }
        let far = length(vec3(middle - vec2(blast.x, blast.y), (blast.z - floor_here) / TEXEL_UU));
        let healed = smoothstep(0.0, REFILL, blast.age);
        refill = min(refill, mix(healed, 1.0, smoothstep(blast.crater, 2.0 * blast.crater + 1.0, far)));
    }
    var pin = 0.0;
    for (var k = 0u; k < slot.sources; k++) {
        let source = sources[slot.first_source + k];
        let rel = middle - vec2(source.x, source.y);
        let holds = (source.adds & ADDS) == 0u;
        var outline = source.radius;
        if holds {
            let far = source.radius * SHAPE_REACH + 0.5;
            if dot(rel, rel) > far * far {
                continue;
            }
            outline = outline_of(source, rel);
        }
        let plane = source.z + dot(vec2(source.grade_x, source.grade_y), rel);
        var footprint = rel;
        if (source.adds & JET) != 0u {
            let slide = unpack2x16snorm(source.seed);
            let strength = length(slide);
            if strength > 0.01 {
                let axis = slide / strength;
                let stretch = 1.0 + 0.55 * min(strength, 1.0);
                footprint = vec2(dot(rel, axis) / stretch, dot(rel, vec2(-axis.y, axis.x)) * stretch);
            }
        }
        let cover = cover_of(outline, footprint) * (1.0 - smoothstep(HOLD_BAND, 2.0 * HOLD_BAND, abs(floor_here - plane)));
        if cover <= 0.0 {
            continue;
        }
        var added = 0.0;
        if holds {
            let reach = length(rel) / max(outline, 1.0);
            let dome = sqrt(saturate(1.0 - reach * reach));
            var height = dome;
            if source.kind == URINE || source.kind == BLOODY_URINE {
                height = dome * (0.34 + 0.66 * dome * dome);
            } else if source.kind == PUKE || source.kind == BLOODY_PUKE {
                height = dome * (0.24 + 0.76 * (1.0 - smoothstep(0.38, 0.86, reach)));
            } else if source.kind == GAS {
                height = 0.85 * smoothstep(0.0, 0.58, dome);
            }
            let least = source.amount * refill * cover * height;
            pin = max(pin, least);
            added = max(least - depth, 0.0);
        } else {
            added = source.amount * cover / (3.14159265 * max(source.radius * source.radius, 1.0) * AREA);
        }
        let carrier = select(select(source.kind, URINE, source.kind == BLOODY_URINE), PUKE, source.kind == BLOODY_PUKE);
        if added > 0.0 {
            let brought_blood = select(select(select(0.0, BLOODY_URINE_SHARE, source.kind == BLOODY_URINE), BLOODY_PUKE_SHARE, source.kind == BLOODY_PUKE), 1.0, source.kind == BLOOD);
            let own = depth * (1.0 - blood_in(kind, share));
            share = (blood_in(kind, share) * depth + brought_blood * added) / (depth + added);
            if added * (1.0 - brought_blood) > own {
                kind = carrier;
            } else if own <= 0.0 {
                kind = BLOOD;
            }
            depth += added;
        }
        if carrier == URINE {
            if fire.x > 0.0 {
                kind = URINE;
            }
            fire.x = 0.0;
        } else if (source.adds & BURNING) != 0u && cover > 0.5 && burns(kind) && depth > FUEL {
            fire.x = LEVELS;
        }
    }
    held[at.index] = pin;
    water_out[at.index] = packed(depth, kind, share, fire, 0.0);
}

@compute @workgroup_size(8, 8, 1)
fn pipes(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = here(id);
    let floor_here = floors[at.index];
    let w = water_in[at.index];
    if floor_here >= WALL || w.x <= EMPTY {
        flux[at.index] = vec2(0u);
        return;
    }
    var next = array<i32, 4>(-1, -1, -1, -1);
    var lowest = floor_here;
    for (var k = 0; k < 4; k++) {
        let j = texel_of(at.slot, at.x + WAYS[k].x, at.y + WAYS[k].y);
        if j >= 0 && floors[j] < WALL {
            next[k] = j;
            if floor_here - floors[j] <= CLIFF_UU {
                lowest = min(lowest, floors[j]);
            }
        }
    }
    let slope = (floor_here - lowest) / TEXEL_UU;
    let slot = slots[at.slot];
    let kind = kind_of(w);
    let share = share_of(w);
    let base = film_under(at, w, kind, share, slope);
    let film = max(base, held[at.index]);
    let depth = w.x;
    let middle = vec2(f32(at.x), f32(at.y)) + 0.5;
    var pushing = vec4(0.0);
    var pushed = 0.0;
    for (var m = 0u; m < slot.kicks; m++) {
        let body = kicks[slot.first_kick + m];
        if (body.kind != MOVER && body.kind != IMPULSE) || floor_here - body.z > body.crater * TEXEL_UU {
            continue;
        }
        let rel = middle - vec2(body.x, body.y);
        let d = length(rel);
        let rise = max((body.z - floor_here - depth) / TEXEL_UU, 0.0);
        let falloff = 1.0 - length(vec3(rel, rise)) / body.reach;
        if falloff <= 0.0 {
            continue;
        }
        pushed = max(pushed, falloff);
        let inside = 1.0 - smoothstep(0.5 * body.crater, body.crater, d);
        let toward = vec2(body.way_x, body.way_y) + inside * rel / max(d, 1e-3);
        let dir = toward / max(length(toward), 1e-3);
        for (var k = 0; k < 4; k++) {
            if next[k] >= 0 {
                pushing[k] += MOVER_FLOW * body.push * falloff * depth * max(dot(vec2<f32>(WAYS[k]), dir), 0.0);
            }
        }
    }
    if depth <= film && pushed <= 0.0 {
        flux[at.index] = vec2(0u);
        return;
    }
    let height = floor_here + depth;
    let before = outflow(at.index);
    let damping = mix(step.damping, BLOOD_DAMPING, blood_in(kind, share));
    var out = pushing;
    for (var k = 0; k < 4; k++) {
        let j = next[k];
        if j < 0 {
            continue;
        }
        var drop = height - floors[j] - water_in[j].x + f32(-WAYS[k].y) * WALL_STEEP * TEXEL_UU * slot.down;
        if floor_here - floors[j] > CLIFF_UU {
            let lip = film * (1.0 - smoothstep(0.45, 0.6, shape_noise(vec2<f32>(f32(at.x), f32(at.y)) / SPILL_TEXELS + f32(pcg(at.slot) & 1023u))));
            drop = min(drop, depth - film - lip);
        }
        out[k] += max(before[k] * damping + step.seconds * step.pull * drop, 0.0);
    }
    let leaving = (out.x + out.y + out.z + out.w) * step.seconds;
    let movable = max(depth - max(mix(base, base * PUSHED_FILM, pushed), held[at.index]), 0.0) * AREA;
    if leaving > movable {
        out *= movable / leaving;
    }
    out = min(out, vec4(FLUX_MOST));
    flux[at.index] = vec2(pack2x16float(out.xy), pack2x16float(out.zw));
}

@compute @workgroup_size(8, 8, 1)
fn level(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = here(id);
    if floors[at.index] >= WALL {
        water_out[at.index] = vec2(0.0);
        return;
    }
    let w = water_in[at.index];
    let out = outflow(at.index);
    let kept = max(w.x - (out.x + out.y + out.z + out.w) * step.seconds / AREA, 0.0);
    var depth = kept;
    var kind = kind_of(w);
    var blood = kept * blood_in(kind, share_of(w));
    var most = kept - blood;
    var hottest = 0.0;
    for (var k = 0; k < 4; k++) {
        let j = texel_of(at.slot, at.x + WAYS[k].x, at.y + WAYS[k].y);
        if j < 0 {
            continue;
        }
        let other = water_in[j];
        hottest = max(hottest, fire_of(other).x);
        let came = outflow(u32(j))[k ^ 1] * step.seconds / AREA;
        if came <= 0.0 {
            continue;
        }
        let came_blood = came * blood_in(kind_of(other), share_of(other));
        depth += came;
        blood += came_blood;
        if came - came_blood > most {
            most = came - came_blood;
            kind = kind_of(other);
        }
    }
    if most <= 0.0 && depth > 0.0 {
        kind = BLOOD;
    }
    let share = blood / max(depth, EMPTY);
    let slot = slots[at.slot];
    let floor_here = floors[at.index];
    let middle = vec2(f32(at.x), f32(at.y)) + 0.5;
    var left = -1.0;
    if blood_in(kind, share) >= BLOODY {
        for (var k = 0u; k < slot.kicks; k++) {
            let part = kicks[slot.first_kick + k];
            let rise = part.z - floor_here;
            if part.kind != PICK || part.probe >= MOST_CARRIERS || depth <= EMPTY || rise > part.crater * TEXEL_UU + PICK_ABOVE || rise < -part.crater * TEXEL_UU {
                continue;
            }
            let weight = 1.0 - smoothstep(0.5 * part.crater, part.crater, length(middle - vec2(part.x, part.y)));
            if weight <= 0.0 {
                continue;
            }
            if left < 0.0 {
                left = max(PICK_FILM * film_under(at, w, kind, share, slope_at(at, floor_here)), held[at.index]);
            }
            let units = floor(min(depth - left, PICK_RATE * step.seconds * weight * depth) * AREA * LOAD_SCALE);
            if units < 1.0 {
                continue;
            }
            depth -= units / (AREA * LOAD_SCALE);
            let first = LOAD_FROM + part.probe * LOAD_WORDS;
            atomicAdd(&reached[first], u32(units));
            atomicMax(&reached[first + 1u], bitcast<u32>(kind + saturate(share) * SHARE_SCALE));
        }
    }
    depth = max(depth - step.drying * step.seconds, 0.0);
    var fire = fire_of(w);
    let fuel = burns(kind) && depth > FUEL;
    let grain = 0.6 + 0.8 * unit_of(pcg(at.index));
    if fuel && (fire.x > 0.0 || hottest >= LEVELS) {
        fire.x = min(fire.x + LEVELS * SPREAD * grain * step.seconds, LEVELS);
        depth = max(depth - select(BURN, BURN * NAPALM_BURN, kind == NAPALM) * step.seconds * fire.x / LEVELS, 0.0);
    } else if fire.x > 0.0 {
        fire.x -= LEVELS * DIE * step.seconds;
    }
    fire.y += LEVELS * step.seconds * (CHAR * min(fire.x, LEVELS) / LEVELS - 1.0 / SCORCH_LIFE);
    water_out[at.index] = packed(depth, kind, share, fire, unit_of(pcg(at.index ^ pcg(step.seed))));
}

fn carried_from(slot: u32, p: vec2<f32>) -> vec2<f32> {
    let base = floor(p - 0.5);
    let f = p - 0.5 - base;
    var depth = 0.0;
    var weight = 0.0;
    var deepest = vec2(0.0);
    for (var k = 0u; k < 4u; k++) {
        let o = vec2(i32(k & 1u), i32(k >> 1u));
        let j = texel_of(slot, i32(base.x) + o.x, i32(base.y) + o.y);
        if j < 0 || floors[j] >= WALL {
            continue;
        }
        let tap = water_in[j];
        let share = mix(1.0 - f, f, vec2<f32>(o));
        depth += share.x * share.y * tap.x;
        weight += share.x * share.y;
        if tap.x > deepest.x {
            deepest = tap;
        }
    }
    return vec2(depth / max(weight, 1e-3), deepest.y);
}

fn answer(blast: Kick, floor_here: f32) -> u32 {
    let first = PROBES_FROM + blast.probe * 4u;
    atomicStore(&reached[first], blast.wave);
    atomicStore(&reached[first + 3u], bitcast<u32>(floor_here));
    return first;
}

@compute @workgroup_size(8, 8, 1)
fn kick(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = here(id);
    let slot = slots[at.slot];
    let w = water_in[at.index];
    let floor_here = floors[at.index];
    water_out[at.index] = w;
    if floor_here >= WALL {
        return;
    }
    let middle = vec2(f32(at.x), f32(at.y)) + 0.5;
    var whence = middle;
    var gain = 1.0;
    var surge = vec2(0.0);
    var struck = false;
    var emptied = false;
    let probes = slot.plane != 1u;
    let kept = select(1.0, 1.0 - THROWN, probes);
    for (var k = slot.kicks; k > 0u; k--) {
        let blast = kicks[slot.first_kick + k - 1u];
        if blast.wave == 0u || blast.kind != BLAST {
            continue;
        }
        let centre = vec2(blast.x, blast.y);
        if probes && all(vec2<i32>(floor(centre)) == vec2(at.x, at.y)) && blast.probe < MOST_PROBES {
            answer(blast, floor_here);
        }
        let rise = (blast.z - floor_here) / TEXEL_UU;
        let away = whence - centre;
        let d = length(away);
        let far = length(vec3(away, rise));
        if far >= blast.reach || rise < -KICK_BELOW {
            continue;
        }
        struck = true;
        let falloff = 1.0 - far / blast.reach;
        let out = away / max(d, 1e-3) + vec2(blast.way_x, blast.way_y);
        surge += out / max(length(out), 1e-3) * blast.push * falloff;
        let hole = blast.crater * falloff;
        if emptied || hole <= 0.0 {
            continue;
        }
        if d <= hole {
            emptied = true;
            if probes && blast.probe < MOST_PROBES {
                let first = answer(blast, floor_here);
                atomicAdd(&reached[first + 1u], u32(w.x * AREA * EMPTIED_SCALE));
                if w.x > EMPTY {
                    atomicMax(&reached[first + 2u], bitcast<u32>(kind_of(w) + share_of(w) * SHARE_SCALE));
                }
            }
            continue;
        }
        whence = centre + away * (sqrt(d * d - hole * hole) / d);
        gain *= 1.0 + kept * hole * blast.crater / (blast.reach * far);
    }
    if !struck {
        return;
    }
    let scorch = fire_of(w).y;
    if emptied {
        water_out[at.index] = packed(0.0, 0.0, 0.0, vec2(0.0, scorch), 0.0);
        flux[at.index] = vec2(0u);
        return;
    }
    var moved = w;
    if any(whence != middle) {
        moved = carried_from(at.slot, whence);
    }
    let depth = moved.x * gain;
    water_out[at.index] = packed(depth, kind_of(moved), share_of(moved), vec2(fire_of(moved).x, scorch), 0.0);
    var out = outflow(at.index);
    for (var k = 0; k < 4; k++) {
        out[k] += SURGE * depth * TEXEL_UU * max(dot(vec2<f32>(WAYS[k]), surge), 0.0);
    }
    out = min(out, vec4(FLUX_MOST));
    flux[at.index] = vec2(pack2x16float(out.xy), pack2x16float(out.zw));
}

fn chance(at: Here, salt: u32) -> f32 {
    return unit_of(pcg(at.index ^ pcg(step.seed ^ (salt * 0x9e3779b9u))));
}

fn give(at: Here, w: vec2<f32>, volume: f32, kind: u32, way: vec2<f32>, speed: f32) -> bool {
    let most = select(MOST_EMITS / 2u, MOST_EMITS, kind == FOOT);
    var record = atomicLoad(&reached[EMIT_FROM]);
    loop {
        if record >= most {
            return false;
        }
        let tried = atomicCompareExchangeWeak(&reached[EMIT_FROM], record, record + 1u);
        if tried.exchanged {
            break;
        }
        record = tried.old_value;
    }
    let turn = select(0u, u32(round(fract(atan2(way.y, way.x) / TURN + 1.0) * 256.0)) & 255u, speed > 0.0);
    let pace = u32(clamp(round(speed / SPEED_STEP), 0.0, 255.0));
    let first = EMIT_FROM + 1u + record * EMIT_WORDS;
    atomicStore(&reached[first], at.slot);
    atomicStore(&reached[first + 1u], u32(at.y * SIDE + at.x) | (kind << 14u) | (turn << 16u) | (pace << 24u));
    atomicStore(&reached[first + 2u], bitcast<u32>(w.y));
    atomicStore(&reached[first + 3u], bitcast<u32>(volume));
    water_out[at.index] = packed(w.x - volume / AREA, kind_of(w), share_of(w), fire_of(w), 0.0);
    return true;
}

fn foot(at: Here, w: vec2<f32>) {
    let film = max(wall_base_film(at, w), held[at.index]);
    let below = texel_of(at.slot, at.x, at.y - 1);
    if w.x <= BEAD * film || below < 0 || floors[below] < WALL {
        return;
    }
    give(at, w, (w.x - film) * AREA, FOOT, vec2(0.0), 0.0);
}

fn drip(at: Here, w: vec2<f32>) {
    let volume = (w.x - max(film_of(kind_of(w), share_of(w)), held[at.index])) * AREA;
    if pcg(at.index) % PENDANTS != 0u || volume < DRIP_BEAD {
        return;
    }
    give(at, w, volume, DRIP, vec2(0.0), 0.0);
}

fn under_held_source(at: Here) -> bool {
    let slot = slots[at.slot];
    let middle = vec2(f32(at.x), f32(at.y)) + 0.5;
    for (var k = 0u; k < slot.sources; k++) {
        let source = sources[slot.first_source + k];
        if (source.adds & ADDS) == 0u && length(middle - vec2(source.x, source.y)) <= source.radius * SHAPE_REACH + 0.5 {
            return true;
        }
    }
    return false;
}

fn spill(at: Here, w: vec2<f32>) -> bool {
    let floor_here = floors[at.index];
    let out = outflow(at.index);
    var way = -1;
    var most = 0.0;
    for (var k = 0; k < 4; k++) {
        let j = texel_of(at.slot, at.x + WAYS[k].x, at.y + WAYS[k].y);
        if j >= 0 && floors[j] < WALL && floor_here - floors[j] > CLIFF_UU && out[k] > most {
            way = k;
            most = out[k];
        }
    }
    if way < 0 || chance(at, SPILL) >= SPILL_RATE * step.elapsed || under_held_source(at) {
        return false;
    }
    let volume = min(SPILL_SHARE * most / SPILL_RATE, (w.x - max(film_of(kind_of(w), share_of(w)), held[at.index])) * AREA);
    let dir = vec2(select(0.0, select(-1.0, 1.0, way == 1), way < 2), select(select(-1.0, 1.0, way == 3), 0.0, way < 2));
    return volume >= LEAST_THROW && give(at, w, volume, SPILL, dir, most / (TEXEL_UU * w.x));
}

fn bow(at: Here, w: vec2<f32>) {
    let slot = slots[at.slot];
    let floor_here = floors[at.index];
    let film = film_of(kind_of(w), share_of(w));
    if w.x <= BOW_DEPTH * film {
        return;
    }
    let middle = vec2(f32(at.x), f32(at.y)) + 0.5;
    for (var m = 0u; m < slot.kicks; m++) {
        let body = kicks[slot.first_kick + m];
        let rise = (body.z - floor_here) / TEXEL_UU;
        if body.kind != MOVER || body.push <= BOW_SPEED || rise < -body.crater || rise > body.crater + BOW_BAND {
            continue;
        }
        let rel = middle - vec2(body.x, body.y);
        let d = length(rel);
        let way = vec2(body.way_x, body.way_y);
        if d < body.crater || d > body.crater + BOW_BAND || dot(rel, way) < BOW_AHEAD * d {
            continue;
        }
        if chance(at, BOW + m) >= BOW_RATE * step.elapsed * saturate(body.push / BOW_SPEED - 1.0) {
            continue;
        }
        let volume = select(BOW_SHARE * max(w.x - max(film, held[at.index]), 0.0) * AREA, 0.0, under_held_source(at));
        give(at, w, volume, BOW, way + rel / d, body.push * BOW_PACE);
        return;
    }
}

@compute @workgroup_size(8, 8, 1)
fn emit(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = here(id);
    let slot = slots[at.slot];
    let w = water_out[at.index];
    if floors[at.index] >= WALL || w.x <= EMPTY {
        return;
    }
    if slot.plane != 1u {
        if !spill(at, w) {
            bow(at, w);
        }
    } else if slot.down > 0.0 {
        foot(at, w);
    } else {
        drip(at, w);
    }
}

fn mark_reach(slot: u32, x: i32, y: i32, w: vec2<f32>, pinned: f32) {
    var bits = select(0u, WET, w.x > EMPTY);
    if w.x > max(film_of(kind_of(w), share_of(w)) * SLOPE_FILM, pinned) {
        for (var k = 0; k < 4; k++) {
            let next = vec2(x, y) + WAYS[k];
            let outside = next.x < 0 || next.y < 0 || next.x >= SIDE || next.y >= SIDE;
            if outside && slots[slot].around[(WAYS[k].y + 1) * 3 + WAYS[k].x + 1] < 0 {
                bits |= 1u << u32(k);
            }
        }
    }
    if bits != 0u && (atomicLoad(&reached[slot]) & bits) != bits {
        atomicOr(&reached[slot], bits);
    }
}

var<workgroup> wet_block: array<u32, 144>;

@compute @workgroup_size(8, 8, 1)
fn publish(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_id) lane: vec3<u32>, @builtin(local_invocation_index) lane_index: u32) {
    if all(id == vec3(0u)) {
        atomicStore(&reached[TAG_AT], step.seed);
    }
    let slot = live[id.z];
    let x = i32(id.x) - APRON;
    let y = i32(id.y) - APRON;
    let first = vec2(x, y) - vec2<i32>(lane.xy) - 2;
    for (var sweep = 0u; sweep < 3u; sweep++) {
        let cell = lane_index + sweep * 64u;
        if cell < 144u {
            let k = texel_of(slot, first.x + i32(cell % 12u), first.y + i32(cell / 12u));
            wet_block[cell] = select(0u, 1u, k >= 0 && (water_in[k].x > 0.0 || water_in[k].y >= KINDS));
        }
    }
    workgroupBarrier();
    if x >= SIDE + APRON || y >= SIDE + APRON {
        return;
    }
    let into = vec2<i32>(i32(slots[slot].atlas_x) + i32(id.x), i32(slots[slot].atlas_y) + i32(id.y));
    let j = texel_of(slot, x, y);
    if j < 0 || floors[j] >= WALL {
        textureStore(atlas, into, vec4(0.0, 0.0, NO_FLOOR, 0.0));
        return;
    }
    let w = water_in[j];
    if x >= 0 && y >= 0 && x < SIDE && y < SIDE {
        mark_reach(slot, x, y, w, held[j]);
    }
    let out = outflow(u32(j));
    let speed = length(vec2(out.y - out.x, out.w - out.z)) / (TEXEL_UU * max(w.x, step.film));
    let fire = fire_of(w);
    let alight = fire.x + fire.y > 0.0;
    let shown = select(min(speed, FIRE_BASE - 1.0), FIRE_BASE + fire.x * 32.0 + fire.y, alight);
    var near = w.x > 0.0 || alight;
    for (var dy = 0; dy <= 4 && !near; dy++) {
        for (var dx = 0; dx <= 4 && !near; dx++) {
            near = wet_block[(i32(lane.y) + dy) * 12 + i32(lane.x) + dx] != 0u;
        }
    }
    let height = clamp(floors[j] - slots[slot].mid, -HEIGHT_MOST, HEIGHT_MOST);
    textureStore(atlas, into, vec4(w.x, kind_of(w) + fract(w.y), height, select(-1.0, shown, near)));
}
