use std::ops::Range;

use bevy::ecs::prelude::Resource;

use super::atlas::{GUARD_TEXELS, face_texels};

/// Mirrors `lamp_pages.wesl`.
pub(super) const PAGE_TEXELS: u32 = 128;
pub(super) const PAGE_APRON: u32 = 1;
pub(super) const PAGE_CONTENT: u32 = PAGE_TEXELS - 2 * PAGE_APRON;
pub(super) const MOST_LEVELS: u8 = 7;
const FINEST_UNITS: f32 = 0.25;
pub(super) const FACES: u32 = 6;
/// A marked word with this bit set is the blend band's next mip, asked for only if room allows.
pub(super) const OPTIONAL_WORD: u32 = 1 << 31;
/// A table word names the page the lookups read for its own page, the page itself or its nearest coarser one held:
/// this bit when one is held, then that page's mip and its static slot.
pub(super) const WORD_PRESENT: u32 = 1 << 17;
const WORD_MIP_SHIFT: u32 = 14;
pub(super) const WORD_SLOT: u32 = (1 << WORD_MIP_SHIFT) - 1;

pub(super) fn table_word(slot: u32, mip: u8) -> u32 {
    WORD_PRESENT | u32::from(mip) << WORD_MIP_SHIFT | slot
}

/// Whether a page pick led by the pixel's footprint blends toward the next mip, for a pool whose finest texel spans
/// `texel_pixels` pixels. A mip change moves a shadow's edge by half a texel at most, which shows only where a texel
/// is wider than a pixel; elsewhere the second filter and its pages would buy nothing.
pub(super) fn pixel_band(texel_pixels: f32) -> bool {
    texel_pixels > 1.0
}

/// The tallest atlas a pool grows into.
pub(super) const MOST_POOL_HEIGHT: u32 = 16384;
/// The widest: twice the quality's atlas side; 512 MB of R16F at the most.
pub(super) const MOST_POOL_WIDTH: u32 = 16384;
/// A face a few guard texels wider than a whole number of pages must not double its floor's pages.
const FLOOR_SLACK: f32 = 0.05;

/// How many mips a lamp of this radius keeps: its finest page texel is about a quarter unit at its reach.
pub(super) fn lamp_levels(radius: f32) -> u8 {
    let wanted = (2.0 * radius / (PAGE_CONTENT as f32 * FINEST_UNITS)).max(1.0).log2().ceil();
    (wanted.clamp(0.0, f32::from(MOST_LEVELS - 1)) as u8) + 1
}

/// The coarsest mip whose pages are no blurrier than a lamp face of `face_content` texels.
pub(super) fn floor_mip(levels: u8, face_content: u32) -> u8 {
    let steps = (face_content as f32 / PAGE_CONTENT as f32).log2() - FLOOR_SLACK;
    levels - 1 - steps.ceil().clamp(0.0, f32::from(levels - 1)) as u8
}

pub(super) fn pages_across(levels: u8, mip: u8) -> u32 {
    1 << (levels - 1 - mip)
}

pub(super) fn face_words(levels: u8) -> u32 {
    ((1 << (2 * u32::from(levels))) - 1) / 3
}

fn mip_start(levels: u8, mip: u8) -> u32 {
    ((1 << (2 * u32::from(levels))) - (1 << (2 * u32::from(levels - mip)))) / 3
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct PageKey {
    pub(super) lamp: u32,
    pub(super) face: u8,
    pub(super) mip: u8,
    pub(super) x: u16,
    pub(super) y: u16,
}

/// An owner's pages: a lamp's six cube faces, or one orthographic square of the sun's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PageMap {
    Cube,
    Square,
}

impl PageMap {
    pub(super) fn faces(self) -> u32 {
        match self {
            Self::Cube => FACES,
            Self::Square => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LampPages {
    pub(super) first: u32,
    pub(super) levels: u8,
    pub(super) floor: u8,
    pub(super) map: PageMap,
}

/// The sun's level squares, then the top-down sky square, each a square owner after the lamps.
pub(super) const SUN_SQUARES: usize = 5;
/// A square's page table holds mips from 32 pages across down to one. Its lookups read no mip coarser than its floor,
/// 8 pages across, whose whole pages it moves by over the ground.
pub(super) const SQUARE_LEVELS: u8 = 6;
pub(super) const SQUARE_FLOOR: u8 = 2;

/// Where each shadow owner's page table sits in the lamp lists buffer, the lamps', then from `first_square` the sun
/// squares'; `first` words are lists words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PageLayout {
    pub(super) lamps: Vec<Option<LampPages>>,
    starts: Vec<(u32, u32)>,
    pub(super) table_start: u32,
    pub(super) table_end: u32,
    first_square: u32,
}

impl PageLayout {
    /// Each lamp's shadow reach, `None` for a lamp without pages, then `squares` sun squares. Tables too long for
    /// `room` keep fewer lamp mips, so the widest lamps lose their finest first; `None` when even one mip each does not
    /// fit. Each lamp's floor matches its face at `unit` texels a face unit.
    pub(super) fn new(room: Range<u32>, unit: u32, reaches: &[Option<f32>], squares: usize) -> Option<Self> {
        let square_words = squares * face_words(SQUARE_LEVELS) as usize;
        let words = |most: u8| square_words + reaches.iter().flatten().map(|&reach| (FACES * face_words(lamp_levels(reach).min(most))) as usize).sum::<usize>();
        let most = (1..=MOST_LEVELS).rev().find(|&most| words(most) <= room.len())?;
        let mut next = room.start;
        let mut owner = |levels: u8, floor: u8, map: PageMap| {
            let first = next;
            next += map.faces() * face_words(levels);
            LampPages { first, levels, floor, map }
        };
        let mut lamps: Vec<_> = reaches
            .iter()
            .map(|&reach| {
                let levels = lamp_levels(reach?).min(most);
                Some(owner(levels, floor_mip(levels, face_texels(unit, reach?).saturating_sub(2 * GUARD_TEXELS as u32)), PageMap::Cube))
            })
            .collect();
        let first_square = lamps.len() as u32;
        lamps.extend((0..squares).map(|_| Some(owner(SQUARE_LEVELS, SQUARE_FLOOR, PageMap::Square))));
        let starts = lamps.iter().enumerate().filter_map(|(lamp, pages)| Some((pages.as_ref()?.first, lamp as u32))).collect();
        Some(Self { lamps, starts, table_start: room.start, table_end: next, first_square })
    }

    /// The sun square an owner is, counted from the first.
    pub(super) fn square(&self, owner: u32) -> Option<usize> {
        (self.first_square..self.lamps.len() as u32).contains(&owner).then(|| (owner - self.first_square) as usize)
    }

    pub(super) fn square_owner(&self, square: usize) -> u32 {
        self.first_square + square as u32
    }

    /// The owner's table words, every face's; empty for an owner without pages.
    pub(super) fn owner_words(&self, owner: u32) -> Range<u32> {
        self.lamp(owner).map_or(0..0, |pages| pages.first..pages.first + pages.map.faces() * face_words(pages.levels))
    }

    pub(super) fn word(&self, key: PageKey) -> Option<u32> {
        let pages = self.lamps.get(key.lamp as usize).copied().flatten()?;
        let across = pages_across(pages.levels, key.mip);
        (key.mip < pages.levels && u32::from(key.face) < pages.map.faces() && u32::from(key.x) < across && u32::from(key.y) < across)
            .then(|| pages.first + u32::from(key.face) * face_words(pages.levels) + mip_start(pages.levels, key.mip) + u32::from(key.y) * across + u32::from(key.x))
    }

    pub(super) fn key(&self, word: u32) -> Option<PageKey> {
        if !(self.table_start..self.table_end).contains(&word) {
            return None;
        }
        let (_, lamp) = self.starts[self.starts.partition_point(|&(first, _)| first <= word).checked_sub(1)?];
        let pages = self.lamps[lamp as usize]?;
        let local = word - pages.first;
        let per_face = face_words(pages.levels);
        let face = local / per_face;
        let mut rest = local % per_face;
        let mut mip = 0;
        while rest >= pages_across(pages.levels, mip).pow(2) {
            rest -= pages_across(pages.levels, mip).pow(2);
            mip += 1;
        }
        let across = pages_across(pages.levels, mip);
        (face < pages.map.faces()).then_some(PageKey { lamp, face: face as u8, mip, x: (rest % across) as u16, y: (rest / across) as u16 })
    }

    pub(super) fn coarser(&self, key: PageKey) -> Option<PageKey> {
        let pages = self.lamps.get(key.lamp as usize).copied().flatten()?;
        (key.mip + 1 < pages.levels).then_some(PageKey { mip: key.mip + 1, x: key.x / 2, y: key.y / 2, ..key })
    }

    pub(super) fn lamp(&self, lamp: u32) -> Option<LampPages> {
        self.lamps.get(lamp as usize).copied().flatten()
    }

    /// The floor page under this page, for a page at the floor or finer.
    pub(super) fn floor(&self, key: PageKey) -> Option<PageKey> {
        let up = self.lamp(key.lamp)?.floor.checked_sub(key.mip)?;
        Some(PageKey { mip: key.mip + up, x: key.x >> up, y: key.y >> up, ..key })
    }

    /// Mips finer than the lamp's floor, negative for coarser pages: the order pages are drawn in.
    pub(super) fn past_floor(&self, key: PageKey) -> i16 {
        self.lamp(key.lamp).map_or(0, |pages| i16::from(pages.floor) - i16::from(key.mip))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PageDraw {
    pub(super) slot: u32,
    pub(super) key: PageKey,
    pub(super) levels: u8,
}

/// The pool's last quarter holds the movers' overlay pages, drawn again each frame.
pub(super) fn overlay_slots(slots: u32) -> u32 {
    slots / 4
}

/// The slots the allocator handed out this frame, for the page draws; the pool's geometry with them.
#[derive(Resource, Default)]
pub(super) struct PageDraws {
    pub(super) draws: Vec<PageDraw>,
    pub(super) pool_side: u32,
    /// Set by the page draws while they cannot draw the list, which waits for them.
    pub(super) dropped: bool,
}

impl PageDraws {
    /// The slot's corner in the pool, texels from the pool's top left.
    pub(super) fn corner(&self, slot: u32) -> (u32, u32) {
        let across = (self.pool_side / PAGE_TEXELS).max(1);
        ((slot % across) * PAGE_TEXELS, (slot / across) * PAGE_TEXELS)
    }
}

/// The page's crop of its face's view, apron included: `clip.xy = (clip.xy - centre * w) * scale`, y up.
pub(super) fn page_crop(levels: u8, key: PageKey) -> [f32; 3] {
    let across = pages_across(levels, key.mip) as f32;
    let apron = PAGE_APRON as f32 / PAGE_CONTENT as f32;
    let half = (1.0 + 2.0 * apron) / across;
    let centre = |page: u16| -1.0 + (2.0 * f32::from(page) + 1.0) / across;
    [1.0 / half, centre(key.x), -centre(key.y)]
}

#[cfg(test)]
const SHADER: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_pages.wesl"));

/// `page_pick` of `lamp_pages.wesl`: the mip and the blend toward the next.
#[cfg(test)]
pub(super) fn page_pick(along: f32, levels: u8, footprint: f32, width: f32, pixel_band: bool) -> (u8, f32) {
    use crate::gpu::shaders::shader_const;
    let band = shader_const(SHADER, "PAGE_BAND") as f32;
    let filter_texels = shader_const(SHADER, "FILTER_TEXELS") as f32;
    let finest = 2.0 * along / (PAGE_CONTENT as f32 * pages_across(levels, 0) as f32);
    let (by_pixel, by_filter) = ((footprint.max(1e-6) / finest).log2(), (width.max(1e-6) / (filter_texels * finest)).log2());
    let m = by_pixel.max(by_filter).clamp(0.0, f32::from(levels - 1));
    let mip = (m.floor() as u8).min(levels - 1);
    let banded = (pixel_band || by_filter > by_pixel) && mip + 1 < levels;
    (mip, if banded { ((m.fract() - (1.0 - band)) / band).clamp(0.0, 1.0) } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_shader_reads_the_same_page_sizes() {
        assert_eq!(shader_const(SHADER, "PAGE_TEXELS"), f64::from(PAGE_TEXELS));
        assert_eq!(shader_const(SHADER, "PAGE_CONTENT"), f64::from(PAGE_CONTENT));
        assert_eq!(shader_const(SHADER, "PAGE_APRON"), f64::from(PAGE_APRON));
    }

    #[test]
    fn the_pick_follows_the_eye_distance_with_a_texel_no_wider_than_the_pixel() {
        let levels = lamp_levels(600.0);
        assert_eq!(levels, 7);
        let ultra = 2.0 * (58.7f32.to_radians() * 0.5).tan() / 1440.0 * 0.75;
        let along = 300.0;
        let texel = |mip: u8| 2.0 * along / (PAGE_CONTENT as f32 * pages_across(levels, mip) as f32);
        for (eye, mip) in [(200.0, 0), (1000.0, 2), (3000.0, 4)] {
            let footprint = eye * ultra;
            let (picked, _) = page_pick(along, levels, footprint, 0.0, true);
            assert_eq!(picked, mip, "eye {eye}");
            assert!(texel(picked) <= footprint && footprint < 2.0 * texel(picked), "eye {eye}: texel {} footprint {footprint}", texel(picked));
        }
        assert!(page_pick(along, levels, 1000.0 * ultra, 0.0, true).1 > 0.5, "1000 units out sits near mip 3 and blends toward it");
    }

    #[test]
    fn mips_blend_where_a_texel_is_wider_than_a_pixel_or_the_filter_leads_the_pick() {
        assert_eq!([0.75, 1.0, 1.5, 2.0].map(pixel_band), [false, false, true, true]);
        let levels = lamp_levels(600.0);
        let ultra = 2.0 * (58.7f32.to_radians() * 0.5).tan() / 1440.0 * 0.75;
        let near_next = 1000.0 * ultra;
        assert_eq!(page_pick(300.0, levels, near_next, 0.0, false), (2, 0.0), "sharp, a texel under a pixel: one mip alone");
        assert_eq!(page_pick(300.0, levels, near_next, 0.0, true).0, 2);
        let (mip, blend) = page_pick(300.0, levels, 20.0 * ultra, 2.2, false);
        assert!(mip == 3 && blend > 0.5, "a soft filter's own mip change still blends: {mip} {blend}");
        assert!(SHADER.contains("pixel_band > 0.0 || by_filter > by_pixel"), "the shader blends by the same rule");
    }

    #[test]
    fn a_wide_lamp_far_off_reads_its_finest_mip_near_the_eye() {
        let ultra = 2.0 * (58.7f32.to_radians() * 0.5).tan() / 1440.0 * 0.75;
        let levels = lamp_levels(25.0 * 321.0);
        assert_eq!(levels, MOST_LEVELS);
        for eye in [500.0, 1000.0, 3000.0] {
            assert_eq!(page_pick(4000.0, levels, eye * ultra, 0.0, false).0, 0, "eye {eye}");
        }
    }

    /// `page_texel` of `lamp_tiles.wesl` decoding a table word: the held page's mip and its slot's corner in the pool.
    fn shader_decode(word: u32, pool_side: u32, [present, shift, mip_bits, slot_bits]: [u32; 4]) -> Option<(u8, (u32, u32))> {
        let across = pool_side / PAGE_TEXELS;
        let slot = word & slot_bits;
        (word & present != 0).then_some((((word >> shift) & mip_bits) as u8, ((slot & (across - 1)) * PAGE_TEXELS, (slot >> across.trailing_zeros()) * PAGE_TEXELS)))
    }

    #[test]
    fn a_table_word_decodes_in_the_shader_to_the_mip_and_corner_its_page_was_drawn_at() {
        let tiles = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_tiles.wesl"));
        assert!(tiles.contains("slots & vec2(across - 1u)") && tiles.contains("slots >> vec2(countTrailingZeros(across))"), "the shader decodes by the same rule");
        let bits = ["WORD_PRESENT", "WORD_MIP_SHIFT", "WORD_MIP", "WORD_SLOT"].map(|name| shader_const(SHADER, name) as u32);
        for pool_side in [MOST_POOL_WIDTH / 2, MOST_POOL_WIDTH] {
            assert!((pool_side / PAGE_TEXELS).is_power_of_two());
            let draws = PageDraws { pool_side, ..PageDraws::default() };
            let slots = pool_side / PAGE_TEXELS * (MOST_POOL_HEIGHT / PAGE_TEXELS);
            for slot in 0..slots - overlay_slots(slots) {
                for mip in 0..MOST_LEVELS {
                    assert_eq!(shader_decode(table_word(slot, mip), pool_side, bits), Some((mip, draws.corner(slot))), "slot {slot} mip {mip}");
                }
            }
        }
        assert_eq!(shader_decode(0, MOST_POOL_WIDTH, bits), None);
    }

    #[test]
    fn a_larger_lamp_keeps_more_mips_up_to_the_most() {
        assert_eq!(lamp_levels(10.0), 1);
        assert!(lamp_levels(300.0) < lamp_levels(1200.0));
        assert_eq!(lamp_levels(1e6), MOST_LEVELS);
    }

    #[test]
    fn the_floor_is_the_coarsest_mip_no_blurrier_than_the_face() {
        assert_eq!(floor_mip(7, 0), 6);
        assert_eq!(floor_mip(7, 128 - 6), 6);
        assert_eq!(floor_mip(7, 256 - 6), 5);
        assert_eq!(floor_mip(7, 512 - 6), 4, "three guard texels a side past four pages stay four pages");
        assert_eq!(floor_mip(7, 1024 - 6), 3);
        assert_eq!(floor_mip(7, 333), 4, "2.6 pages of content take four, never two");
        assert_eq!(floor_mip(2, 1024 - 6), 0);
    }

    #[test]
    fn floor_matches_the_unshrunk_plain_face() {
        for (reach, face) in [(100.0, 64), (600.0, 128), (3000.0, 256)] {
            let pages = PageLayout::new(0..u32::MAX, 32, &[Some(reach)], 0).unwrap().lamps[0].unwrap();
            assert_eq!(pages.floor, floor_mip(pages.levels, face - 2 * GUARD_TEXELS as u32), "reach {reach}");
        }
    }

    #[test]
    fn a_table_past_the_limit_loses_levels_not_the_pool() {
        let reaches = [Some(5000.0), None, Some(300.0), Some(40.0)];
        let levels = |layout: &PageLayout| layout.lamps.iter().map(|pages| pages.map(|pages| pages.levels)).collect::<Vec<_>>();
        assert_eq!(levels(&PageLayout::new(100..u32::MAX, 0, &reaches, 0).unwrap()), [Some(7), None, Some(6), Some(3)]);
        let capped = PageLayout::new(100..20_100, 0, &reaches, 0).unwrap();
        assert_eq!(levels(&capped), [Some(6), None, Some(6), Some(3)], "only the widest lamp loses its finest mip");
        assert!(capped.table_end <= 20_100);
        assert_eq!(levels(&PageLayout::new(100..300, 0, &reaches, 0).unwrap()), [Some(2), None, Some(2), Some(2)]);
        assert_eq!(PageLayout::new(100..110, 0, &reaches, 0), None, "no room for one mip each");
    }

    #[test]
    fn a_page_at_or_finer_than_the_floor_brings_the_floor_page_under_it() {
        let layout = PageLayout::new(0..u32::MAX, 128, &[Some(600.0)], 0).unwrap();
        assert_eq!(layout.lamps[0].map(|pages| (pages.levels, pages.floor)), Some((7, 4)));
        let fine = PageKey { lamp: 0, face: 3, mip: 0, x: 37, y: 50 };
        let floor = PageKey { mip: 4, x: 2, y: 3, ..fine };
        let coarse = PageKey { mip: 5, x: 1, y: 1, ..fine };
        assert_eq!(layout.floor(fine), Some(floor));
        assert_eq!(layout.floor(floor), Some(floor));
        assert_eq!(layout.floor(coarse), None);
        assert_eq!((layout.past_floor(coarse), layout.past_floor(floor), layout.past_floor(fine)), (-1, 0, 4));
    }

    #[test]
    fn every_page_has_its_own_word_and_the_word_gives_the_page_back() {
        let layout = PageLayout::new(100..u32::MAX, 0, &[Some(600.0), None, Some(40.0), Some(5000.0)], 2).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for (lamp, pages) in layout.lamps.iter().enumerate() {
            let Some(pages) = pages else { continue };
            for face in 0..pages.map.faces() as u8 {
                for mip in 0..pages.levels {
                    let across = pages_across(pages.levels, mip) as u16;
                    for y in 0..across {
                        for x in 0..across {
                            let key = PageKey { lamp: lamp as u32, face, mip, x, y };
                            let word = layout.word(key).unwrap();
                            assert!(seen.insert(word));
                            assert_eq!(layout.key(word), Some(key));
                        }
                    }
                }
            }
        }
        assert_eq!(seen.len() as u32, layout.table_end - layout.table_start);
        assert_eq!(*seen.first().unwrap(), 100);
        assert_eq!(layout.word(PageKey { lamp: 1, face: 0, mip: 0, x: 0, y: 0 }), None);
        assert_eq!([3, 4, 5, 6].map(|owner| layout.square(owner)), [None, Some(0), Some(1), None]);
        assert_eq!(layout.lamps[5].map(|pages| (pages.levels, pages.floor, pages.map)), Some((SQUARE_LEVELS, SQUARE_FLOOR, PageMap::Square)));
        assert_eq!(layout.word(PageKey { lamp: 5, face: 1, mip: 0, x: 0, y: 0 }), None, "a square has one face");
        assert_eq!(layout.key(99), None);
    }

    #[test]
    fn a_page_crop_covers_its_page_and_apron_and_the_pages_tile_the_face() {
        let levels = 3;
        let key = |x, y| PageKey { lamp: 0, face: 0, mip: 0, x, y };
        let [scale, cx, cy] = page_crop(levels, key(0, 0));
        assert!((cx - -0.75).abs() < 1e-6 && (cy - 0.75).abs() < 1e-6);
        let content_half = 0.25 * scale;
        assert!(((1.0 - content_half) * 64.0 - 1.0).abs() < 1e-3, "one apron texel of the slot's 64 half texels");
        let [_, last_x, last_y] = page_crop(levels, key(3, 3));
        assert!((last_x - 0.75).abs() < 1e-6 && (last_y - -0.75).abs() < 1e-6);
    }

    /// `window_verdict` of `lamp_tiles.wesl` over one slot: Some(false) dark, Some(true) lit.
    fn window_verdict(bounds: &[[f32; 2]], texels: [f32; 4], centre: [f32; 2], depth: f32, rate: [f32; 2], loose: f32) -> Option<bool> {
        let tiles = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_tiles.wesl"));
        let [widest, slack] = ["MOST_BLOCKS_ACROSS", "VERDICT_SLACK"].map(|name| shader_const(tiles, name) as f32);
        let block = shader_const(SHADER, "BOUNDS_TEXELS") as f32;
        let across = (PAGE_TEXELS as f32 / block) as usize;
        let first = [0, 1].map(|axis| (texels[axis] / block).floor());
        let last = [2, 3].map(|axis| (texels[axis] / block).floor());
        if (0..2).any(|axis| texels[axis + 2] < texels[axis] || last[axis] - first[axis] >= widest) {
            return None;
        }
        let (mut dark, mut lit) = (true, true);
        for y in first[1] as usize..=last[1] as usize {
            for x in first[0] as usize..=last[0] as usize {
                let corner = [x as f32 * block, y as f32 * block];
                let from = [0, 1].map(|axis| corner[axis].max(texels[axis]));
                let to = [0, 1].map(|axis| (corner[axis] + block - 1.0).min(texels[axis + 2]));
                let plane = depth + (0..2).map(|axis| rate[axis] * (0.5 * (from[axis] + to[axis]) - centre[axis])).sum::<f32>();
                let spread = (0..2).map(|axis| rate[axis].abs() * 0.5 * (to[axis] - from[axis])).sum::<f32>() + loose + slack;
                let [least, most] = bounds[y * across + x];
                dark &= most < plane - spread;
                lit &= least >= plane + spread;
            }
        }
        if dark { Some(false) } else if lit { Some(true) } else { None }
    }

    #[test]
    fn a_verdict_from_the_page_bounds_matches_every_bilinear_tap_over_its_window() {
        let side = PAGE_TEXELS as usize;
        let block = shader_const(SHADER, "BOUNDS_TEXELS") as usize;
        let across = side / block;
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut settled = [0; 2];
        for _ in 0..300 {
            let tilt = [random() * 0.01 - 0.005, random() * 0.01 - 0.005];
            let plane = |x: f32, y: f32| 0.5 + tilt[0] * x + tilt[1] * y;
            let kinds: Vec<f32> = (0..across * across).map(|_| (random() * 3.0).floor() - 1.0).collect();
            let slot: Vec<f32> = (0..side * side)
                .map(|at| {
                    let (x, y) = (at % side, at / side);
                    let kind = kinds[(y / block) * across + x / block];
                    plane(x as f32, y as f32) + 0.2 * kind + (random() - 0.5) * if kind.abs() < 0.5 { 0.4 } else { 0.1 }
                })
                .collect();
            let bounds: Vec<[f32; 2]> = (0..across * across)
                .map(|at| {
                    let texels = (0..block * block).map(|texel| slot[(at / across * block + texel / block) * side + at % across * block + texel % block]);
                    texels.fold([f32::MAX, f32::MIN], |[least, most], depth| [least.min(depth), most.max(depth)])
                })
                .collect();
            let centre = [12.0 + random() * 104.0, 12.0 + random() * 104.0];
            let reach = random() * 4.0;
            let loose = random() * 0.02;
            let depth = plane(centre[0], centre[1]);
            let texels = [(centre[0] - reach).floor(), (centre[1] - reach).floor(), (centre[0] + reach).floor() + 1.0, (centre[1] + reach).floor() + 1.0];
            let Some(lit) = window_verdict(&bounds, texels, centre, depth, tilt, loose) else { continue };
            settled[usize::from(lit)] += 1;
            for step in 0..=80 {
                let by = [(step % 9) as f32 / 4.0 - 1.0, (step / 9) as f32 / 4.0 - 1.0].map(|share| share * reach);
                let spot = [centre[0] + by[0], centre[1] + by[1]];
                let base = spot.map(f32::floor);
                let blend = [spot[0] - base[0], spot[1] - base[1]];
                let light: f32 = (0..4)
                    .map(|corner| {
                        let texel = [base[0] + (corner % 2) as f32, base[1] + (corner / 2) as f32];
                        let weight = (if corner % 2 == 1 { blend[0] } else { 1.0 - blend[0] }) * (if corner / 2 == 1 { blend[1] } else { 1.0 - blend[1] });
                        let tested = depth + tilt[0] * (texel[0] - centre[0]) + tilt[1] * (texel[1] - centre[1]) + loose * (2.0 * random() - 1.0);
                        if slot[texel[1] as usize * side + texel[0] as usize] >= tested { weight } else { 0.0 }
                    })
                    .sum();
                let expected = if lit { 1.0 } else { 0.0 };
                assert!((light - expected).abs() < 1e-5, "verdict {lit} but a tap {by:?} from {centre:?} reads {light}");
            }
        }
        assert!(settled[0] > 0 && settled[1] > 0, "both verdicts are tried: {settled:?}");
    }

    #[test]
    fn every_soft_edge_tap_lies_inside_the_window_a_verdict_reads() {
        let common = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/shadow_common.wesl"));
        let tiles = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_tiles.wesl"));
        let disk = common.split_once("const SOFT_EDGE_DISK").and_then(|(_, rest)| rest.split_once(");")).expect("the soft edge disk").0;
        let farthest = disk
            .split("vec2(")
            .skip(1)
            .map(|tap| {
                let mut xy = tap.split([',', ')']).map(|value| value.trim().parse::<f32>().expect("a tap coordinate"));
                xy.next().expect("x").hypot(xy.next().expect("y"))
            })
            .fold(0.0, f32::max);
        assert!(farthest > 0.0 && farthest <= shader_const(tiles, "LAMP_SETTLE_SHARE") as f32, "{farthest}");
    }

    #[test]
    fn undrawn_bounds_read_as_the_widest_halves_and_settle_nothing() {
        let half = |bits: u32| {
            let size = (1.0 + (bits & 0x3ff) as f32 / 1024.0) * 2f32.powi(((bits >> 10) & 0x1f) as i32 - 15);
            if bits & 0x8000 == 0 { size } else { -size }
        };
        let undrawn = shader_const(SHADER, "UNDRAWN_BOUNDS") as u32;
        assert_eq!((half(undrawn & 0xffff), half(undrawn >> 16)), (-65504.0, 65504.0));
    }
}
