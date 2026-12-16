use std::cmp::Reverse;
use std::mem;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{Buffer, BufferId};
use bevy::render::renderer::RenderQueue;
use bevy::render::storage::GpuShaderBuffer;
use rustc_hash::{FxHashMap, FxHashSet};

use super::LampAtlas;
use super::atlas::PlainTilesDrawn;
use super::page_marks::PageRequests;
use super::pages::{OPTIONAL_WORD, PageDraw, PageDraws, PageKey, PageLayout, overlay_slots};

pub(super) const MOST_DRAWS_A_FRAME: usize = 96;

#[derive(Clone, Copy)]
struct Held {
    word: u32,
    last_used: u64,
    floor: bool,
    /// Read this list only for the blend band's second mip: a page a pixel needs may take its slot.
    optional: bool,
}

/// Why the marking asked for a page: the pixel's own mip, or the next mip its blend band fades toward.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Need {
    Required,
    Optional,
}

/// A blend-band page takes a slot only from a page unread for this many request lists.
const OPTIONAL_GRACE: u64 = 8;

pub(super) struct PoolFrame {
    pub(super) draws: Vec<PageDraw>,
    pub(super) writes: Vec<(u32, u32)>,
    pub(super) fresh: u32,
    pub(super) evicted: u32,
}

/// The pool's work since the F10 panel last took it: most of a request list's counts, sums of a frame's slot work.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct PoolTally {
    pub lists: u32,
    pub asked: u32,
    pub band: u32,
    pub wanted: u32,
    pub fresh: u32,
    pub waiting: u32,
    pub drawn: u32,
    pub redrawn: u32,
    pub evicted: u32,
    pub resident: u32,
    pub slots: u32,
    pub overlays: u32,
    pub overlay_room: u32,
    pub oldest: Duration,
    /// From the list with the most pages: the lamps asking for the most, as (lamp, pages, radius).
    pub top: [(u32, u32, f32); TOP_LAMPS],
}

const TOP_LAMPS: usize = 3;

fn top_lamps(layout: &PageLayout, requested: &[u32], radius: impl Fn(u32) -> f32) -> [(u32, u32, f32); TOP_LAMPS] {
    let mut by_lamp: FxHashMap<u32, u32> = FxHashMap::default();
    for key in requested.iter().filter_map(|&word| layout.key(word)) {
        *by_lamp.entry(key.lamp).or_default() += 1;
    }
    let mut most: Vec<(u32, u32)> = by_lamp.into_iter().collect();
    most.sort_unstable_by_key(|&(lamp, pages)| (Reverse(pages), lamp));
    let mut top = [(0, 0, 0.0); TOP_LAMPS];
    for (at, &(lamp, pages)) in top.iter_mut().zip(&most) {
        *at = (lamp, pages, radius(lamp));
    }
    top
}

/// Shared by the render world, which counts, and the main world, which shows the counts on the F10 panel.
#[derive(Resource, Clone, Default)]
pub struct PoolCounts(Arc<Mutex<PoolTally>>);

impl PoolCounts {
    pub fn take(&self) -> PoolTally {
        mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(super) fn add(&self, count: impl FnOnce(&mut PoolTally)) {
        count(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

pub(super) struct PagePool {
    layout: Arc<PageLayout>,
    slots: Vec<Option<Held>>,
    free: Vec<u32>,
    words: FxHashMap<u32, u32>,
    frame: u64,
    read: Vec<u32>,
    stale: Vec<(PageKey, u32)>,
    /// The coarser pages of required pages left waiting, asked for with the next list so a wait reads one mip up.
    parents: Vec<u32>,
    written: Vec<u32>,
}

impl PagePool {
    pub(super) fn new(layout: Arc<PageLayout>, slots: u32) -> Self {
        Self { layout, slots: vec![None; slots as usize], free: (0..slots).rev().collect(), words: FxHashMap::default(), frame: 0, read: Vec::new(), stale: Vec::new(), parents: Vec::new(), written: Vec::new() }
    }

    #[cfg(test)]
    pub(super) fn resident(&self) -> usize {
        self.words.len()
    }

    pub(super) fn layout(&self) -> &PageLayout {
        &self.layout
    }

    /// The page's slot and whether the lookups read it: asked for in the newest request list, or the resident page
    /// they fall back to for one asked for and not yet given a slot.
    pub(super) fn held(&self, word: u32) -> Option<(u32, bool)> {
        let slot = *self.words.get(&word)?;
        Some((slot, self.read.binary_search(&word).is_ok()))
    }

    pub(super) fn read_words(&self) -> &[u32] {
        &self.read
    }

    /// Queues the resident pages `touched` picks to be drawn again in their own slots, for casters that changed after
    /// them: a late caster's lamp, a prop that came to rest or woke.
    pub(super) fn redraw_where(&mut self, touched: impl Fn(PageKey) -> bool) {
        let stale = self.words.keys().filter_map(|&word| Some((self.layout.key(word)?, word))).filter(|&(key, _)| touched(key));
        self.stale.extend(stale);
        self.stale.sort_unstable_by_key(|&(key, word)| (self.layout.past_floor(key), word));
        self.stale.dedup();
    }

    /// Touches the page the lookups read for this page: its own if resident, else its nearest resident coarser one.
    fn read_through(&mut self, key: PageKey, need: Need) -> Option<u32> {
        let mut at = Some(key);
        while let Some(key) = at {
            let word = self.layout.word(key)?;
            if let Some(&slot) = self.words.get(&word) {
                if let Some(held) = &mut self.slots[slot as usize] {
                    held.optional = need == Need::Optional && (held.last_used < self.frame || held.optional);
                    held.last_used = self.frame;
                }
                return Some(word);
            }
            at = self.layout.coarser(key);
        }
        None
    }

    /// `requested`: the pages pixels read; `optional`: the blend band's next mips, given slots only when no page a pixel
    /// reads loses one.
    pub(super) fn frame(&mut self, requested: &[u32], optional: &[u32]) -> PoolFrame {
        self.frame += 1;
        let mut requested: Vec<u32> = requested.iter().chain(&mem::take(&mut self.parents)).copied().collect();
        requested.sort_unstable();
        requested.dedup();
        let mut optional: Vec<u32> = optional.iter().copied().filter(|word| requested.binary_search(word).is_err()).collect();
        optional.sort_unstable();
        optional.dedup();
        let mut fresh = Vec::new();
        let mut reads = Vec::with_capacity(optional.len() + requested.len());
        let asked = optional.iter().map(|&word| (word, Need::Optional)).chain(requested.iter().map(|&word| (word, Need::Required)));
        for (word, need) in asked {
            let Some(key) = self.layout.key(word) else { continue };
            if !self.words.contains_key(&word) {
                fresh.push((need, self.layout.past_floor(key), word, key));
            }
            reads.push((need, key, self.read_through(key, need)));
        }
        fresh.sort_unstable_by_key(|&(need, past_floor, word, _)| (need, past_floor, word));

        let mut out = PoolFrame { draws: Vec::new(), writes: Vec::new(), fresh: fresh.len() as u32, evicted: 0 };
        self.stale.retain(|(_, word)| self.words.contains_key(word));
        let redrawn = self.stale.len().min(MOST_DRAWS_A_FRAME);
        for (key, word) in self.stale.drain(..redrawn) {
            if let (Some(&slot), Some(pages)) = (self.words.get(&word), self.layout.lamp(key.lamp)) {
                out.draws.push(PageDraw { slot, key, levels: pages.levels });
            }
        }
        let budget = MOST_DRAWS_A_FRAME - redrawn;
        let mut victims = None;
        let mut given = 0;
        let mut full = false;
        let mut given_faces: FxHashSet<(u32, u8)> = FxHashSet::default();
        for &(need, _, word, key) in &fresh {
            if given == budget {
                break;
            }
            let Some(pages) = self.layout.lamp(key.lamp) else { continue };
            let slot = match self.free.pop() {
                Some(slot) => slot,
                None => {
                    let victims = victims.get_or_insert_with(|| self.victims());
                    let Some(&(slot, unread_since)) = victims.last() else {
                        full = true;
                        break;
                    };
                    if need == Need::Optional && unread_since.is_none_or(|last| last + OPTIONAL_GRACE > self.frame) {
                        full = true;
                        break;
                    }
                    victims.pop();
                    if let Some(old) = self.slots[slot as usize].take() {
                        self.words.remove(&old.word);
                        out.writes.push((old.word, 0));
                        out.evicted += 1;
                    }
                    slot
                }
            };
            given += 1;
            given_faces.insert((key.lamp, key.face));
            self.slots[slot as usize] = Some(Held { word, last_used: self.frame, floor: key.mip == pages.floor, optional: need == Need::Optional });
            self.words.insert(word, slot);
            out.writes.push((word, slot + 1));
            out.draws.push(PageDraw { slot, key, levels: pages.levels });
        }
        // A page that waits only for the draw budget gets its slot with the next list; one the pool has no room for
        // asks for its coarser page, so its pixels read one mip up instead of the face's floor.
        self.parents = fresh
            .iter()
            .filter(|_| full)
            .filter(|&&(need, _, word, _)| need == Need::Required && !self.words.contains_key(&word))
            .filter_map(|&(_, _, _, key)| self.layout.word(self.layout.coarser(key)?))
            .collect();
        // A read changes only on a face that was given a page, or when the page it fell back to was evicted; touching
        // the same page again changes nothing.
        self.read.clear();
        for (need, key, first) in reads {
            let changed = given_faces.contains(&(key.lamp, key.face)) || first.is_some_and(|word| !self.words.contains_key(&word));
            if let Some(word) = if changed { self.read_through(key, need) } else { first } {
                self.read.push(word);
            }
        }
        self.read.sort_unstable();
        self.read.dedup();
        self.written = out.writes.iter().map(|&(word, _)| word).collect();
        self.written.sort_unstable();
        out
    }

    /// The words the last list wrote, and that list's number.
    pub(super) fn written(&self) -> (&[u32], u64) {
        (&self.written, self.frame)
    }

    /// Slots in reverse eviction order, each with the list it was last read in when that was before this one: pages
    /// unread this list oldest first, a face's floor pages after them, then pages read only for a blend band.
    fn victims(&self) -> Vec<(u32, Option<u64>)> {
        let mut held: Vec<_> = (0u32..)
            .zip(&self.slots)
            .filter_map(|(slot, held)| {
                let held = (*held)?;
                let unread = held.last_used < self.frame;
                (unread || held.optional).then_some(Reverse((!unread, held.floor, held.last_used, slot)))
            })
            .collect();
        held.sort_unstable();
        held.into_iter().map(|Reverse((read, _, last_used, slot))| (slot, (!read).then_some(last_used))).collect()
    }

    pub(super) fn forget(&mut self) -> Vec<(u32, u32)> {
        self.words.clear();
        self.read.clear();
        self.stale.clear();
        self.free = (0..self.slots.len() as u32).rev().collect();
        self.slots.iter_mut().filter_map(|held| held.take().map(|held| (held.word, 0))).collect()
    }
}

#[derive(Resource, Default)]
pub(super) struct PoolState {
    pub(super) pool: Option<PagePool>,
    key: Option<(usize, u32, BufferId)>,
}

impl PoolState {
    /// The pool, if its table lives in this lists buffer for this layout; any other buffer has other words.
    pub(super) fn serving(&self, layout: Option<&Arc<PageLayout>>, lists: BufferId) -> Option<&PagePool> {
        let key = self.key?;
        (layout.is_some_and(|layout| Arc::as_ptr(layout).addr() == key.0) && key.2 == lists).then_some(self.pool.as_ref()?)
    }
}

/// Writes table words with one buffer write a run of consecutive words: each write is a staging copy of its own.
pub(super) fn write_words(queue: &RenderQueue, lists: &Buffer, writes: &mut [(u32, u32)]) {
    for (word, bytes) in word_runs(writes) {
        queue.write_buffer(lists, u64::from(word) * 4, &bytes);
    }
}

fn word_runs(writes: &mut [(u32, u32)]) -> Vec<(u32, Vec<u8>)> {
    writes.sort_by_key(|&(word, _)| word);
    writes.chunk_by(|a, b| b.0 == a.0 + 1).map(|run| (run[0].0, run.iter().flat_map(|&(_, value)| value.to_le_bytes()).collect())).collect()
}

/// Feeds the marked pages to the allocator and its table writes to the lists buffer; the page draws follow.
pub(super) fn run_page_pool(
    atlas: Res<LampAtlas>,
    mut plain: ResMut<PlainTilesDrawn>,
    storage: Res<RenderAssets<GpuShaderBuffer>>,
    queue: Res<RenderQueue>,
    (mut requests, counts): (ResMut<PageRequests>, Res<PoolCounts>),
    mut draws: ResMut<PageDraws>,
    mut state: ResMut<PoolState>,
) {
    draws.draws.clear();
    let late = mem::take(&mut plain.2);
    let lists = atlas.book.as_ref().and_then(|book| storage.get(&book.lists));
    let (Some(layout), Some(bake), Some(lists)) = (atlas.pages.clone().filter(|_| atlas.pool_on()), atlas.bake.as_ref(), lists) else {
        *state = PoolState::default();
        draws.pool_side = 0;
        return;
    };
    if plain.0 != Some(Arc::as_ptr(bake).addr()) {
        return;
    }
    let key = (Arc::as_ptr(&layout).addr(), atlas.pool_side, lists.buffer.id());
    if state.key != Some(key) || draws.dropped {
        let same_lists = state.key.is_some_and(|held| held.2 == key.2);
        if let Some(pool) = state.pool.as_mut().filter(|_| same_lists) {
            write_words(&queue, &lists.buffer, &mut pool.forget());
        }
        let slots = atlas.pool_slots();
        *state = PoolState { pool: Some(PagePool::new(layout, slots - overlay_slots(slots))), key: Some(key) };
        draws.dropped = false;
    }
    draws.pool_side = atlas.pool_side;
    let Some(pool) = state.pool.as_mut() else { return };
    if !late.is_empty() {
        pool.redraw_where(|key| late.contains(&key.lamp));
    }
    if !requests.fresh {
        return;
    }
    requests.fresh = false;
    let (optional, required): (Vec<u32>, Vec<u32>) = requests.words.iter().partition(|&&word| word & OPTIONAL_WORD != 0);
    let optional: Vec<u32> = optional.into_iter().map(|word| word & !OPTIONAL_WORD).collect();
    let requested = pool.layout().with_floors(&required);
    let mut frame = pool.frame(&requested, &optional);
    write_words(&queue, &lists.buffer, &mut frame.writes);
    let redrawn = frame.draws.len() as u32 - (frame.writes.len() as u32 - frame.evicted);
    counts.add(|tally| {
        tally.lists += 1;
        tally.asked = tally.asked.max(required.len() as u32);
        tally.band = tally.band.max(optional.len() as u32);
        if requested.len() as u32 > tally.wanted {
            tally.top = top_lamps(pool.layout(), &requested, |lamp| bake.casters(lamp).map_or(0.0, |casters| casters.radius));
        }
        tally.wanted = tally.wanted.max(requested.len() as u32);
        tally.fresh = tally.fresh.max(frame.fresh);
        tally.waiting = tally.waiting.max(frame.fresh - (frame.writes.len() as u32 - frame.evicted));
        tally.drawn += frame.draws.len() as u32 - redrawn;
        tally.redrawn += redrawn;
        tally.evicted += frame.evicted;
        (tally.resident, tally.slots) = (pool.words.len() as u32, pool.slots.len() as u32);
        tally.oldest = tally.oldest.max(requests.age);
    });
    draws.draws = frame.draws;
}

#[cfg(test)]
mod tests {
    use super::super::pages::pages_across;
    use super::*;

    fn layout() -> Arc<PageLayout> {
        Arc::new(PageLayout::new(0, [Some((600.0, 0)), Some((40.0, 0))]))
    }

    fn word(layout: &PageLayout, lamp: u32, mip: u8, page: u16) -> u32 {
        let across = pages_across(layout.lamps[lamp as usize].unwrap().levels, mip) as u16;
        layout.word(PageKey { lamp, face: 0, mip, x: page % across, y: page / across }).unwrap()
    }

    fn evicted(frame: &PoolFrame) -> Vec<u32> {
        frame.writes.iter().filter(|&&(_, value)| value == 0).map(|&(word, _)| word).collect()
    }

    #[test]
    fn a_resident_request_draws_nothing() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 8);
        let a = word(&layout, 1, 0, 0);
        assert_eq!(pool.frame(&[a, a], &[]).draws.len(), 1);
        let again = pool.frame(&[a], &[]);
        assert!(again.draws.is_empty() && again.writes.is_empty());
        assert_eq!(pool.resident(), 1);
    }

    #[test]
    fn coarse_pages_are_given_first_under_the_budget_and_the_rest_wait() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 4096);
        let mut requested: Vec<u32> = (0..100).map(|x| word(&layout, 0, 0, x)).collect();
        requested.push(word(&layout, 0, 1, 0));
        requested.push(word(&layout, 0, 6, 0));
        let first = pool.frame(&requested, &[]);
        assert_eq!(first.draws.len(), MOST_DRAWS_A_FRAME);
        assert_eq!(first.draws[0].key.mip, 6);
        assert_eq!(first.draws[0].levels, 7);
        assert_eq!(first.draws[1].key.mip, 1);
        assert!(first.draws[2..].iter().all(|draw| draw.key.mip == 0));
        assert_eq!(pool.frame(&requested, &[]).draws.len(), requested.len() - MOST_DRAWS_A_FRAME);
        assert!(pool.frame(&requested, &[]).draws.is_empty());
    }

    #[test]
    fn lru_eviction_takes_the_oldest() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        let slot_a = pool.frame(&[a], &[]).draws[0].slot;
        pool.frame(&[b], &[]);
        let third = pool.frame(&[c], &[]);
        assert_eq!(evicted(&third), [a]);
        assert_eq!((third.fresh, third.evicted), (1, 1));
        assert_eq!(third.draws[0].slot, slot_a);
        assert!(third.writes.contains(&(c, slot_a + 1)));
        assert_eq!(pool.resident(), 2);
    }

    #[test]
    fn a_page_touched_this_frame_is_never_evicted() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a], &[]);
        pool.frame(&[b], &[]);
        assert_eq!(evicted(&pool.frame(&[a, c], &[])), [b]);
    }

    #[test]
    fn a_full_pool_of_touched_pages_makes_new_requests_wait() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a, b], &[]);
        let full = pool.frame(&[a, b, c], &[]);
        assert!(full.draws.is_empty() && full.writes.is_empty());
        assert_eq!((full.fresh, full.evicted), (1, 0), "one page left waiting");
        let parent = layout.word(layout.coarser(layout.key(c).unwrap()).unwrap()).unwrap();
        let next = pool.frame(&[c], &[]);
        assert_eq!(next.draws.iter().map(|draw| layout.word(draw.key).unwrap()).collect::<Vec<_>>(), [parent, c], "the wait brings the parent first");
    }

    #[test]
    fn a_faces_coarsest_page_goes_last() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let coarse = word(&layout, 1, 2, 0);
        let [a, b] = [0, 1].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[coarse], &[]);
        pool.frame(&[a], &[]);
        assert_eq!(evicted(&pool.frame(&[b], &[])), [a]);

        let mut alone = PagePool::new(layout, 1);
        alone.frame(&[coarse], &[]);
        let waits = alone.frame(&[a], &[]);
        assert!(waits.draws.is_empty() && waits.writes.is_empty(), "a's lookups read the coarse page until a fits");
    }

    #[test]
    fn a_page_read_only_as_a_fallback_is_never_evicted() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let coarse = word(&layout, 1, 2, 0);
        let mid = word(&layout, 1, 1, 0);
        let [fine, other] = [0, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[coarse], &[]);
        pool.frame(&[mid], &[]);
        let full = pool.frame(&[coarse, fine, other], &[]);
        assert!(full.draws.is_empty() && full.writes.is_empty());
        assert_eq!(pool.read_words(), [coarse.min(mid), coarse.max(mid)]);
    }

    #[test]
    fn a_requested_page_brings_its_faces_floor_page_and_the_floor_is_drawn_first() {
        let layout = layout();
        let fine = word(&layout, 0, 0, 0);
        let requested = layout.with_floors(&[fine]);
        assert_eq!(requested, [fine, word(&layout, 0, 6, 0)]);
        let first = PagePool::new(layout, 8).frame(&requested, &[]);
        assert_eq!(first.draws.iter().map(|draw| draw.key.mip).collect::<Vec<_>>(), [6, 0]);
    }

    #[test]
    fn a_small_lamps_floor_page_goes_before_a_large_lamps_finer_pages() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 8);
        let big_mid = word(&layout, 0, 5, 0);
        let small_floor = word(&layout, 1, 2, 0);
        let first = pool.frame(&[big_mid, small_floor], &[]);
        assert_eq!(first.draws.iter().map(|draw| draw.key.lamp).collect::<Vec<_>>(), [1, 0]);
    }

    #[test]
    fn a_late_casters_lamp_redraws_its_resident_pages_in_place_first_with_no_table_write() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 8);
        let [a, b] = [0, 1].map(|x| word(&layout, 1, 0, x));
        let coarse = word(&layout, 1, 2, 0);
        let other = word(&layout, 0, 0, 0);
        let given = pool.frame(&[a, coarse, other], &[]);
        let slot_of = |word: u32| given.writes.iter().find(|&&(at, _)| at == word).map(|&(_, value)| value - 1);
        pool.redraw_where(|key| key.lamp == 1);
        let next = pool.frame(&[a, b], &[]);
        assert_eq!(next.draws.iter().map(|draw| draw.slot).collect::<Vec<_>>()[..2], [slot_of(coarse).unwrap(), slot_of(a).unwrap()]);
        assert_eq!(next.draws.len(), 3);
        assert_eq!(next.writes.len(), 1, "only b's new slot");
        assert!(pool.frame(&[a, b], &[]).draws.is_empty());
    }

    #[test]
    fn every_resident_word_maps_to_its_own_slot_and_the_writes_agree() {
        let layout = layout();
        let pages = layout.lamps[1].unwrap();
        let words = layout.table_end - pages.first;
        let mut pool = PagePool::new(layout.clone(), 16);
        let mut table = FxHashMap::default();
        for frame in 0..40u32 {
            let requested: Vec<u32> = (0..10).map(|n| pages.first + (frame * 7 + n * 13) % words).collect();
            let out = pool.frame(&requested, &[]);
            for &(word, value) in &out.writes {
                table.insert(word, value);
            }
            let resident: Vec<u32> = table.values().copied().filter(|&value| value != 0).collect();
            assert_eq!(resident.len(), pool.resident());
            let mut slots = resident.clone();
            slots.sort_unstable();
            slots.dedup();
            assert_eq!(slots.len(), resident.len());
            assert!(slots.iter().all(|&value| value <= 16));
            for draw in &out.draws {
                assert_eq!(table[&layout.word(draw.key).unwrap()], draw.slot + 1);
            }
        }
    }

    #[test]
    fn a_page_asked_for_without_a_slot_is_read_through_its_nearest_resident_coarser_page() {
        let layout = layout();
        let pages = layout.lamps[0].unwrap();
        let coarse = layout.word(PageKey { lamp: 0, face: 1, mip: pages.levels - 1, x: 0, y: 0 }).unwrap();
        let fine = layout.word(PageKey { lamp: 0, face: 1, mip: 0, x: 3, y: 2 }).unwrap();
        let mut pool = PagePool::new(layout, 1);
        pool.frame(&[coarse], &[]);
        pool.frame(&[coarse, fine], &[]);
        assert_eq!(pool.held(fine), None);
        assert_eq!(pool.held(coarse).map(|(_, read)| read), Some(true));
        assert_eq!(pool.read_words(), [coarse]);
    }

    #[test]
    fn a_blend_band_page_takes_a_free_slot_or_one_long_unread_never_a_page_just_read() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        assert_eq!(pool.frame(&[a], &[b]).draws.len(), 2, "free slots take band pages");
        let waits = pool.frame(&[a], &[c]);
        assert!(waits.draws.is_empty(), "b was read one list ago");
        for _ in 0..OPTIONAL_GRACE {
            pool.frame(&[a], &[]);
        }
        assert_eq!(evicted(&pool.frame(&[a], &[c])), [b]);
    }

    #[test]
    fn a_page_a_pixel_reads_takes_the_slot_of_a_page_read_only_for_a_blend_band() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a], &[b]);
        let next = pool.frame(&[a, c], &[b]);
        assert_eq!(evicted(&next), [b]);
        assert_eq!(next.draws.len(), 1);
    }

    #[test]
    fn a_page_asked_both_ways_is_required() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a, b], &[b]);
        assert!(pool.frame(&[a, b, c], &[]).draws.is_empty(), "b was read as required, so c waits");
    }

    #[test]
    fn the_top_lamps_are_the_ones_asking_for_the_most_pages() {
        let layout = layout();
        let mut requested: Vec<u32> = (0..5).map(|x| word(&layout, 0, 0, x)).collect();
        requested.push(word(&layout, 1, 0, 0));
        let top = top_lamps(&layout, &requested, |lamp| [600.0, 40.0][lamp as usize]);
        assert_eq!(top, [(0, 5, 600.0), (1, 1, 40.0), (0, 0, 0.0)]);
    }

    #[test]
    fn consecutive_words_go_in_one_write() {
        let runs = word_runs(&mut [(7, 3), (5, 1), (6, 2), (9, 4)]);
        assert_eq!(runs, [(5, [1u32, 2, 3].iter().flat_map(|value| value.to_le_bytes()).collect()), (9, 4u32.to_le_bytes().to_vec())]);
    }

    #[test]
    fn the_pool_lists_the_words_its_last_list_wrote() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 1);
        let [a, b] = [0, 1].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a], &[]);
        assert_eq!(pool.written().0, [a]);
        pool.frame(&[b], &[]);
        let mut both = [a, b];
        both.sort_unstable();
        assert_eq!(pool.written().0, both, "a evicted, b given its slot");
        pool.frame(&[b], &[]);
        assert!(pool.written().0.is_empty());
    }

    #[test]
    fn the_counts_keep_the_most_of_a_second_and_taking_them_starts_again() {
        let counts = PoolCounts::default();
        counts.add(|tally| (tally.lists, tally.asked) = (1, 900));
        counts.add(|tally| (tally.lists, tally.asked) = (tally.lists + 1, tally.asked.max(400)));
        assert_eq!((counts.take().lists, counts.take()), (2, PoolTally::default()));
    }

    #[test]
    fn unknown_words_are_ignored() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 4);
        let out = pool.frame(&[layout.table_end, layout.table_end + 5, u32::MAX], &[]);
        assert!(out.draws.is_empty() && out.writes.is_empty());
        assert_eq!(pool.resident(), 0);
    }

    #[test]
    fn forget_zeroes_all_and_frees_the_slots() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c, d] = [0, 1, 2, 3].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a, b], &[]);
        let mut zeroes = pool.forget();
        zeroes.sort_unstable();
        assert_eq!(zeroes, [(a, 0), (b, 0)]);
        assert_eq!(pool.resident(), 0);
        let next = pool.frame(&[c, d], &[]);
        assert_eq!(next.draws.len(), 2);
        assert!(evicted(&next).is_empty());
    }
}
