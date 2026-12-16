// Layouts and constants here mirror `lamps/pages.rs`.
const PAGE_TEXELS: f32 = 128.0;
const PAGE_CONTENT: f32 = 126.0;
const PAGE_APRON: f32 = 1.0;
const PAGE_BAND: f32 = 0.25;
const FILTER_TEXELS: f32 = 2.0;
// A table word: whether a page is held at or above its own, that page's mip and its static slot.
const WORD_PRESENT: u32 = 0x20000u;
const WORD_MIP_SHIFT: u32 = 14u;
const WORD_MIP: u32 = 7u;
const WORD_SLOT: u32 = 0x3fffu;
// The page bounds hold a texel a block of the atlas this many texels a side: the block's least and greatest depth as
// two halves, XORed with this so a block never drawn reads as -65504 to 65504 and settles nothing.
const BOUNDS_TEXELS: f32 = 8.0;
const UNDRAWN_BOUNDS: u32 = 0x7bfffbffu;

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

// The coarsest mip whose texel still fits the pixel's footprint and the filter's width, blending toward the next mip
// near its edge where the change would show: a pick led by the filter's width changes at a place that sits still in
// the world; one led by the pixel shifts an edge by half a texel, seen only with texels wider than a pixel (`pixel_band`).
fn page_pick(along: f32, levels: u32, footprint: f32, width: f32, pixel_band: f32) -> PagePick {
    let finest = mip_texel(along, levels, 0u);
    let by_pixel = log2(max(footprint, 1e-6) / finest);
    let by_filter = log2(max(width, 1e-6) / (FILTER_TEXELS * finest));
    let m = clamp(max(by_pixel, by_filter), 0.0, f32(levels - 1u));
    let mip = min(u32(floor(m)), levels - 1u);
    let banded = (pixel_band > 0.0 || by_filter > by_pixel) && mip + 1u < levels;
    let blend = select(0.0, saturate((fract(m) - (1.0 - PAGE_BAND)) / PAGE_BAND), banded);
    return PagePick(mip, blend);
}

// Light grazing a surface stretches a shadow texel along the ground by 1 / cos: the pixel's footprint is scaled by that
// cosine, so the pick keeps a texel no wider than the pixel there too, down to `GRAZED_MOST` (two mips finer at most).
const GRAZED_MOST: f32 = 0.25;

fn grazed_footprint(footprint: f32, ground: vec3<f32>, toward_light: vec3<f32>) -> f32 {
    return footprint * clamp(dot(ground, toward_light), GRAZED_MOST, 1.0);
}

// The pick, read no coarser than `most`.
fn capped_pick(pick: PagePick, most: u32) -> PagePick {
    if pick.mip >= most {
        return PagePick(most, 0.0);
    }
    return pick;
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
