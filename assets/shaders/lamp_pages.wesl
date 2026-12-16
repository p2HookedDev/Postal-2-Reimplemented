// Layouts and constants here mirror `lamps/pages.rs`.
const PAGE_TEXELS: f32 = 128.0;
const PAGE_CONTENT: f32 = 126.0;
const PAGE_APRON: f32 = 1.0;
const PAGE_BAND: f32 = 0.25;
const FILTER_TEXELS: f32 = 2.0;

struct PagePick {
    mip: u32,
    blend: f32,
}

// A face's own square, 0 to 1 across, rows from the top as the pages are drawn.
fn face_uv(seen: vec3<f32>) -> vec2<f32> {
    return vec2(seen.x, -seen.y) / max(seen.z, 1e-4) * 0.5 + 0.5;
}

fn pages_across(levels: u32, mip: u32) -> u32 {
    return 1u << (levels - 1u - mip);
}

// The world size of one texel at `along` units out on the face's axis.
fn mip_texel(along: f32, levels: u32, mip: u32) -> f32 {
    return 2.0 * along / (PAGE_CONTENT * f32(pages_across(levels, mip)));
}

// The coarsest mip whose texel still fits the pixel's footprint and the filter's width; near the next mip's edge the
// pick blends toward it, so a page change fades instead of stepping.
fn page_pick(along: f32, levels: u32, footprint: f32, width: f32) -> PagePick {
    let finest = mip_texel(along, levels, 0u);
    let want = max(log2(max(footprint, 1e-6) / finest), log2(max(width, 1e-6) / (FILTER_TEXELS * finest)));
    let m = clamp(want, 0.0, f32(levels - 1u));
    let mip = min(u32(floor(m)), levels - 1u);
    let blend = select(saturate((fract(m) - (1.0 - PAGE_BAND)) / PAGE_BAND), 0.0, mip + 1u >= levels);
    return PagePick(mip, blend);
}

fn page_word(first: u32, levels: u32, face: u32, mip: u32, page: vec2<u32>) -> u32 {
    let face_words = ((1u << (2u * levels)) - 1u) / 3u;
    let mip_start = ((1u << (2u * levels)) - (1u << (2u * (levels - mip)))) / 3u;
    return first + face * face_words + mip_start + page.y * pages_across(levels, mip) + page.x;
}

// The virtual texel at a face point for one mip, 0 to the mip's width.
fn mip_coord(uv: vec2<f32>, levels: u32, mip: u32) -> vec2<f32> {
    return uv * (PAGE_CONTENT * f32(pages_across(levels, mip)));
}

fn page_of(coord: vec2<f32>, levels: u32, mip: u32) -> vec2<u32> {
    return min(vec2<u32>(max(floor(coord / PAGE_CONTENT), vec2(0.0))), vec2(pages_across(levels, mip) - 1u));
}
