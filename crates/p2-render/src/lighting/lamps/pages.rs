use bevy::ecs::prelude::Resource;

/// Mirrors `lamp_pages.wesl`.
pub(super) const PAGE_TEXELS: u32 = 128;
pub(super) const PAGE_APRON: u32 = 1;
pub(super) const PAGE_CONTENT: u32 = PAGE_TEXELS - 2 * PAGE_APRON;
pub(super) const MOST_LEVELS: u8 = 7;
const FINEST_UNITS: f32 = 0.25;
pub(super) const FACES: u32 = 6;
/// A table word holds the static slot + 1 in its low bits and the movers' overlay slot + 1 above these.
pub(super) const TABLE_SLOT_BITS: u32 = 16;
/// A marked word with this bit set is the blend band's next mip, asked for only if room allows.
pub(super) const OPTIONAL_WORD: u32 = 1 << 31;
/// The tallest atlas a pool grows into.
pub(super) const MOST_POOL_HEIGHT: u32 = 16384;
/// The widest: the pool takes the atlas's full width, twice the plain faces' layout; 512 MB of R16F at the most.
pub(super) const MOST_POOL_WIDTH: u32 = 16384;
/// A plain face a few guard texels wider than a whole number of pages must not double its floor's pages.
const FLOOR_SLACK: f32 = 0.05;

/// How many mips a lamp of this radius keeps: its finest page texel is about a quarter unit at its reach.
pub(super) fn lamp_levels(radius: f32) -> u8 {
    let wanted = (2.0 * radius / (PAGE_CONTENT as f32 * FINEST_UNITS)).max(1.0).log2().ceil();
    (wanted.clamp(0.0, f32::from(MOST_LEVELS - 1)) as u8) + 1
}

/// The coarsest mip whose pages are no blurrier than the lamp's plain face of `plain_content` texels.
pub(super) fn floor_mip(levels: u8, plain_content: u32) -> u8 {
    let steps = (plain_content as f32 / PAGE_CONTENT as f32).log2() - FLOOR_SLACK;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LampPages {
    pub(super) first: u32,
    pub(super) levels: u8,
    pub(super) floor: u8,
}

/// Where each lamp's page table sits in the lamp lists buffer; `first` words are lists words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PageLayout {
    pub(super) lamps: Vec<Option<LampPages>>,
    starts: Vec<(u32, u32)>,
    pub(super) table_start: u32,
    pub(super) table_end: u32,
}

impl PageLayout {
    /// Each lamp's radius and plain face content in texels; lamps without pages (no static casters) get `None`.
    pub(super) fn new(table_start: u32, lamps: impl IntoIterator<Item = Option<(f32, u32)>>) -> Self {
        let mut next = table_start;
        let lamps: Vec<_> = lamps
            .into_iter()
            .map(|lamp| {
                let (radius, plain_content) = lamp?;
                let levels = lamp_levels(radius);
                let first = next;
                next += FACES * face_words(levels);
                Some(LampPages { first, levels, floor: floor_mip(levels, plain_content) })
            })
            .collect();
        let starts = lamps.iter().enumerate().filter_map(|(lamp, pages)| Some((pages.as_ref()?.first, lamp as u32))).collect();
        Self { lamps, starts, table_start, table_end: next }
    }

    pub(super) fn word(&self, key: PageKey) -> Option<u32> {
        let pages = self.lamps.get(key.lamp as usize).copied().flatten()?;
        let across = pages_across(pages.levels, key.mip);
        (key.mip < pages.levels && u32::from(key.face) < FACES && u32::from(key.x) < across && u32::from(key.y) < across)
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
        (face < FACES).then_some(PageKey { lamp, face: face as u8, mip, x: (rest % across) as u16, y: (rest / across) as u16 })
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

    /// The words and the floor page of each, which the lookups fall back to on every face they read.
    pub(super) fn with_floors(&self, words: &[u32]) -> Vec<u32> {
        let floors = words.iter().filter_map(|&word| self.word(self.floor(self.key(word)?)?));
        let mut all: Vec<u32> = words.iter().copied().chain(floors).collect();
        all.sort_unstable();
        all.dedup();
        all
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
    /// Set by the page draws when they could not draw a frame's list, so the pool forgets those pages.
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
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;

    const SHADER: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_pages.wesl"));

    #[test]
    fn the_shader_reads_the_same_page_sizes() {
        assert_eq!(shader_const(SHADER, "PAGE_TEXELS"), f64::from(PAGE_TEXELS));
        assert_eq!(shader_const(SHADER, "PAGE_CONTENT"), f64::from(PAGE_CONTENT));
        assert_eq!(shader_const(SHADER, "PAGE_APRON"), f64::from(PAGE_APRON));
        let tiles = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_tiles.wesl"));
        assert_eq!(shader_const(tiles, "TABLE_SLOT_BITS"), f64::from(TABLE_SLOT_BITS));
        const { assert!(MOST_POOL_WIDTH / PAGE_TEXELS * (MOST_POOL_HEIGHT / PAGE_TEXELS) < 1 << TABLE_SLOT_BITS, "every slot of the largest pool fits its bits") };
    }

    /// `page_pick` of `lamp_pages.wesl`: the mip and the blend toward the next.
    fn page_pick(along: f32, levels: u8, footprint: f32, width: f32) -> (u8, f32) {
        let band = shader_const(SHADER, "PAGE_BAND") as f32;
        let filter_texels = shader_const(SHADER, "FILTER_TEXELS") as f32;
        let finest = 2.0 * along / (PAGE_CONTENT as f32 * pages_across(levels, 0) as f32);
        let want = (footprint.max(1e-6) / finest).log2().max((width.max(1e-6) / (filter_texels * finest)).log2());
        let m = want.clamp(0.0, f32::from(levels - 1));
        let mip = (m.floor() as u8).min(levels - 1);
        let blend = if mip + 1 >= levels { 0.0 } else { ((m.fract() - (1.0 - band)) / band).clamp(0.0, 1.0) };
        (mip, blend)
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
            let (picked, _) = page_pick(along, levels, footprint, 0.0);
            assert_eq!(picked, mip, "eye {eye}");
            assert!(texel(picked) <= footprint && footprint < 2.0 * texel(picked), "eye {eye}: texel {} footprint {footprint}", texel(picked));
        }
        assert!(page_pick(along, levels, 1000.0 * ultra, 0.0).1 > 0.5, "1000 units out sits near mip 3 and blends toward it");
    }

    #[test]
    fn a_wide_lamp_far_off_reads_its_finest_mip_near_the_eye() {
        let ultra = 2.0 * (58.7f32.to_radians() * 0.5).tan() / 1440.0 * 0.75;
        let levels = lamp_levels(25.0 * 321.0);
        assert_eq!(levels, MOST_LEVELS);
        for eye in [500.0, 1000.0, 3000.0] {
            assert_eq!(page_pick(4000.0, levels, eye * ultra, 0.0).0, 0, "eye {eye}");
        }
    }

    #[test]
    fn a_larger_lamp_keeps_more_mips_up_to_the_most() {
        assert_eq!(lamp_levels(10.0), 1);
        assert!(lamp_levels(300.0) < lamp_levels(1200.0));
        assert_eq!(lamp_levels(1e6), MOST_LEVELS);
    }

    #[test]
    fn the_floor_is_the_coarsest_mip_no_blurrier_than_the_plain_face() {
        assert_eq!(floor_mip(7, 0), 6);
        assert_eq!(floor_mip(7, 128 - 6), 6);
        assert_eq!(floor_mip(7, 256 - 6), 5);
        assert_eq!(floor_mip(7, 512 - 6), 4, "three guard texels a side past four pages stay four pages");
        assert_eq!(floor_mip(7, 1024 - 6), 3);
        assert_eq!(floor_mip(7, 333), 4, "2.6 pages of content take four, never two");
        assert_eq!(floor_mip(2, 1024 - 6), 0);
    }

    #[test]
    fn a_page_at_or_finer_than_the_floor_brings_the_floor_page_under_it() {
        let layout = PageLayout::new(0, [Some((600.0, 512 - 6))]);
        assert_eq!(layout.lamps[0].map(|pages| (pages.levels, pages.floor)), Some((7, 4)));
        let fine = PageKey { lamp: 0, face: 3, mip: 0, x: 37, y: 50 };
        let floor = PageKey { mip: 4, x: 2, y: 3, ..fine };
        let coarse = PageKey { mip: 5, x: 1, y: 1, ..fine };
        assert_eq!(layout.floor(fine), Some(floor));
        assert_eq!(layout.floor(floor), Some(floor));
        assert_eq!(layout.floor(coarse), None);
        assert_eq!((layout.past_floor(coarse), layout.past_floor(floor), layout.past_floor(fine)), (-1, 0, 4));
        let [fine, floor, coarse] = [fine, floor, coarse].map(|key| layout.word(key).unwrap());
        let mut expected = [fine, coarse, u32::MAX, floor];
        expected.sort_unstable();
        assert_eq!(layout.with_floors(&[fine, coarse, fine, u32::MAX]), expected, "each page once, its floor too");
    }

    #[test]
    fn every_page_has_its_own_word_and_the_word_gives_the_page_back() {
        let layout = PageLayout::new(100, [Some((600.0, 0)), None, Some((40.0, 0)), Some((5000.0, 0))]);
        let mut seen = std::collections::BTreeSet::new();
        for (lamp, pages) in layout.lamps.iter().enumerate() {
            let Some(pages) = pages else { continue };
            for face in 0..FACES as u8 {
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
}
