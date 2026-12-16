const SHADOW_BIAS: f32 = 1.0;
const SHADOW_NORMAL_OFFSET: f32 = 1.5;
const SOFT_EDGE_UNITS: f32 = 1.5;
const SOFT_EDGE_MOST_TEXELS: f32 = 8.0;
const SOFT_EDGE_TAPS: i32 = 12;
const SOFT_EDGE_DISK: array<vec2<f32>, 12> = array<vec2<f32>, 12>(
    vec2(0.204124145, 0.000000000),
    vec2(-0.260699246, 0.238821907),
    vec2(0.039904120, -0.454687799),
    vec2(0.328594758, 0.428593224),
    vec2(-0.603011434, -0.106664010),
    vec2(0.571224959, -0.363366728),
    vec2(-0.191062876, 0.710747244),
    vec2(-0.364379602, -0.701589271),
    vec2(0.790556879, 0.288709464),
    vec2(-0.822442295, 0.339492767),
    vec2(0.396471272, -0.847236998),
    vec2(0.292982695, 0.934074127),
);
const SUN_FACING_FADE: f32 = 0.05;
// The open-sky term's kernel, read alike from the sky map and the pool's sky square, and its floor under a roof.
const SKY_KERNEL_TEXELS: f32 = 2.0;
const SKY_FLAT_MOST: f32 = 0.005;
const SKY_SLOPED_LEAST: f32 = 0.02;
const SKY_WALL_REACHES = vec2<f32>(2.0, 4.0);
const SKY_WALL_ALONG: i32 = 3;
const ROOFED_SKY: f32 = 0.1;
// A sun level is read where a point lies within this share of its half width from the eye, fading toward the next
// level from LEVEL_FADE_FROM; past the last level's reach the shadow fades out between these shares of its half width.
const LEVEL_FADE_FROM: f32 = 0.45;
const LEVEL_USABLE: f32 = 0.75;
const LAST_LEVEL_FADE_FROM: f32 = 0.55;
const LAST_LEVEL_FADE_TO: f32 = 0.74;
const SHADOW_NORMAL_OFFSET_MOST: f32 = 8.0;
const GOLDEN_ANGLE: f32 = 2.3999632;

struct ShadowLookup {
    offset: f32,
    sky: f32,
}

fn world_lookup() -> ShadowLookup {
    return ShadowLookup(1.0, 1.0);
}

// Only the first-person weapon's overlay pipelines make a held lookup (offset 0), so others compile its paths out.
fn held_lookup(lookup: ShadowLookup) -> bool {
@if(OVERLAY_ACTOR) {
    return lookup.offset == 0.0;
}
@else {
    return false;
}
}

// Fixed taps, never turned per pixel or per frame: with no temporal antialiasing a turned disk stays as grain.
fn vogel_tap(tap: i32, count: i32) -> vec2<f32> {
    let angle = f32(tap) * GOLDEN_ANGLE;
    return vec2(cos(angle), sin(angle)) * sqrt((f32(tap) + 0.5) / f32(count));
}

fn shadow_tilt(ground: vec3<f32>, to_light: vec3<f32>) -> f32 {
    let faces = dot(ground, to_light);
    return min(sqrt(saturate(1.0 - faces * faces)) / max(faces, 0.1), 4.0);
}
