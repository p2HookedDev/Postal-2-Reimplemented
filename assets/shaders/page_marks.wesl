import package::p2_render::lamp_book::PoolParams;
import package::p2_render::lamp_pages::{capped_pick, mip_coord, page_of, page_pick, page_word};
import package::p2_render::lamp_tiles::SEARCH_SHARE;

// `count` goes on past MOST_REQUESTS; `run_words` hands out the tiles' runs in screen_blocks. The lamp screen counts
// the lamps its pixels list, the lamps that light them, and their shadow lookups.
struct Requests {
    count: atomic<u32>,
    run_words: atomic<u32>,
    inline_tiles: atomic<u32>,
    listed: atomic<u32>,
    lighting: atomic<u32>,
    lookups: atomic<u32>,
    words: array<u32>,
}

@group(0) @binding(2) var<storage, read_write> marks: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> requests: Requests;

const MOST_REQUESTS: u32 = 16384u;
// The shading gives no light where its normal faces away from the light; the prepass normal may lack the relief, so
// only a surface turned clearly away skips its pages.
const BACK_FACING: f32 = -0.25;
// Marks a word as the blend band's next mip: the CPU gives it a slot only when no page a pixel reads loses one.
const OPTIONAL_WORD: u32 = 0x80000000u;

// `need`: 0 for a page a pixel reads, OPTIONAL_WORD for a blend band's next mip; each has its own half of the marks.
fn mark_word(word: u32, need: u32) {
    let half = arrayLength(&marks) / 2u;
    if (word >> 5u) >= half {
        return;
    }
    let index = (word >> 5u) + select(0u, half, need != 0u);
    let bit = 1u << (word & 31u);
    if (atomicLoad(&marks[index]) & bit) != 0u {
        return;
    }
    if (atomicOr(&marks[index], bit) & bit) != 0u {
        return;
    }
    let at = atomicAdd(&requests.count, 1u);
    if at < MOST_REQUESTS {
        requests.words[at] = word | need;
    }
}

// The pages a point at `uv` on an owner's face reads, `along` its axis, for edges up to `size` wide, none coarser than
// `most`: each mip asked for once, and none of the mips in `skipped`. A `faint` lamp's shadow reads the search's mip alone.
fn mark_owner(pages: vec2<u32>, face: u32, uv: vec2<f32>, along: f32, footprint: f32, size: f32, pool: PoolParams, sparse: bool, most: u32, skipped: u32, faint: bool) {
    let sharp = capped_pick(page_pick(along, pages.y, footprint, 0.0, pool.band), most);
    let widest = capped_pick(page_pick(along, pages.y, footprint, size, pool.band), most);
    // The search reads its pick's mip alone, never a blend partner.
    let search = capped_pick(page_pick(along, pages.y, footprint, SEARCH_SHARE * size, 0.0), most).mip;
    var needed = (1u << sharp.mip) | (1u << search) | (1u << widest.mip);
    // The filter reads a mip between these only where an edge's width falls there. A page there spans over a hundred
    // pixels, so one pixel in each 2x2 block asks for it.
    needed |= select(0u, (1u << widest.mip) - (1u << sharp.mip), sparse);
    if faint {
        needed = 1u << search;
    }
    let band = select(select(0u, 2u << sharp.mip, sharp.blend > 0.0) | select(0u, 2u << widest.mip, widest.blend > 0.0), 0u, faint);
    var left = (needed | band) & ~skipped;
    while left != 0u {
        let mip = countTrailingZeros(left);
        let word = page_word(pages.x, pages.y, face, mip, page_of(mip_coord(uv, pages.y, mip), pages.y, mip));
        mark_word(word, select(OPTIONAL_WORD, 0u, ((needed >> mip) & 1u) != 0u));
        left &= left - 1u;
    }
}
