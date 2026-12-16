use std::cmp::Reverse;
use std::mem;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{BufferId, PipelineCache};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::storage::GpuShaderBuffer;
use rustc_hash::FxHashMap;

use super::LampAtlas;
use super::atlas::PlainTilesDrawn;
use super::page_marks::{PageRequests, TableScatter};
use super::pages::{FACES, LampPages, OPTIONAL_WORD, PageDraw, PageDraws, PageKey, PageLayout, WORD_PRESENT, WORD_SLOT, face_words, table_word};
use crate::gpu::stage_encoder::{Prepared, StageEncoder};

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

#[derive(Default)]
pub(super) struct PoolFrame {
    pub(super) draws: Vec<PageDraw>,
    /// Each table word the frame changed, once, with its new value.
    pub(super) changes: Vec<(u32, u32)>,
    pub(super) evicted: Vec<u32>,
    pub(super) fresh: u32,
    pub(super) given: u32,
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
    /// Owners whose faces' coarsest pages hold slots for good, of the owners with pages.
    pub pinned: u32,
    pub owners: u32,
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
    /// Indexed from the layout's `table_start`.
    table: Vec<u32>,
    frame: u64,
    read: Vec<u32>,
    stale: Vec<(PageKey, u32)>,
    /// The coarser pages of required pages left waiting, asked for with the next list so a wait reads one mip up.
    parents: Vec<u32>,
    /// The first slots, which hold the owner faces' coarsest pages for good.
    pinned: u32,
}

impl PagePool {
    pub(super) fn new(layout: Arc<PageLayout>, slots: u32) -> Self {
        let table = vec![0; (layout.table_end - layout.table_start) as usize];
        Self { layout, slots: vec![None; slots as usize], free: (0..slots).rev().collect(), table, frame: 0, read: Vec::new(), stale: Vec::new(), parents: Vec::new(), pinned: 0 }
    }

    /// On a new pool: gives every owner face's coarsest page a slot it keeps, all drawn in this one frame, so a lookup
    /// on any face of theirs always finds a page. When not every owner fits, a frame's draws stay free for the rest.
    pub(super) fn pin(&mut self) -> Vec<PageDraw> {
        let layout = self.layout.clone();
        let owners = (0u32..).zip(&layout.lamps).filter_map(|(lamp, pages)| Some((lamp, (*pages)?)));
        let room = if owners.clone().count() * FACES as usize <= self.free.len() { self.free.len() } else { self.free.len().saturating_sub(MOST_DRAWS_A_FRAME) };
        let coarsest = owners.take(room / FACES as usize).flat_map(|(lamp, pages)| (0..FACES as u8).map(move |face| (PageKey { lamp, face, mip: pages.levels - 1, x: 0, y: 0 }, pages)));
        let mut draws = Vec::new();
        for (key, pages) in coarsest {
            let (Some(word), Some(slot)) = (layout.word(key), self.free.pop()) else { break };
            draws.push(self.give(slot, word, key, pages, Need::Required));
            // A face's coarsest page is its last word; with nothing finer resident, every word of the face reads it.
            let last = (word - layout.table_start) as usize;
            self.table[last + 1 - face_words(pages.levels) as usize..=last].fill(table_word(slot, key.mip));
        }
        self.pinned = draws.len() as u32;
        draws
    }

    fn give(&mut self, slot: u32, word: u32, key: PageKey, pages: LampPages, need: Need) -> PageDraw {
        self.slots[slot as usize] = Some(Held { word, last_used: self.frame, floor: key.mip == pages.floor, optional: need == Need::Optional });
        PageDraw { slot, key, levels: pages.levels }
    }

    /// Writes `value` to `key`'s word and every word under it that reads through it, down to the resident pages, which
    /// keep their own.
    fn resolve(&mut self, key: PageKey, value: u32, changed: &mut Vec<u32>) {
        let Some(word) = self.layout.word(key) else { return };
        let at = &mut self.table[(word - self.layout.table_start) as usize];
        if *at != value {
            *at = value;
            changed.push(word);
        }
        if key.mip == 0 {
            return;
        }
        for corner in 0..4 {
            let child = PageKey { mip: key.mip - 1, x: 2 * key.x + (corner & 1), y: 2 * key.y + (corner >> 1), ..key };
            if self.layout.word(child).is_some_and(|child| self.slot_of(child).is_none()) {
                self.resolve(child, value, changed);
            }
        }
    }

    /// The word's table value, 0 outside the table.
    fn value(&self, word: u32) -> u32 {
        word.checked_sub(self.layout.table_start).and_then(|at| self.table.get(at as usize)).copied().unwrap_or(0)
    }

    fn read_slot(&self, word: u32) -> Option<u32> {
        let value = self.value(word);
        (value & WORD_PRESENT != 0).then_some(value & WORD_SLOT)
    }

    fn slot_of(&self, word: u32) -> Option<u32> {
        self.read_slot(word).filter(|&slot| self.slots[slot as usize].is_some_and(|held| held.word == word))
    }

    pub(super) fn resident(&self) -> usize {
        self.slots.len() - self.free.len()
    }

    pub(super) fn layout(&self) -> &PageLayout {
        &self.layout
    }

    pub(super) fn table(&self) -> &[u32] {
        &self.table
    }

    /// The page's slot and whether the lookups read it: asked for in the newest request list, or the resident page
    /// they fall back to for one asked for and not yet given a slot.
    pub(super) fn held(&self, word: u32) -> Option<(u32, bool)> {
        Some((self.slot_of(word)?, self.read.binary_search(&word).is_ok()))
    }

    pub(super) fn read_words(&self) -> &[u32] {
        &self.read
    }

    /// Queues the resident pages `touched` picks to be drawn again in their own slots, for casters that changed after
    /// them: a late caster's lamp, a prop that came to rest or woke.
    pub(super) fn redraw_where(&mut self, touched: impl Fn(PageKey) -> bool) {
        let stale = self.slots.iter().flatten().filter_map(|held| Some((self.layout.key(held.word)?, held.word))).filter(|&(key, _)| touched(key));
        self.stale.extend(stale);
        self.stale.sort_unstable_by_key(|&(key, word)| (self.layout.past_floor(key), word));
        self.stale.dedup();
    }

    /// Touches the page the lookups read for this word.
    fn read_through(&mut self, word: u32, need: Need) -> Option<u32> {
        let slot = self.read_slot(word)?;
        let held = self.slots[slot as usize].as_mut()?;
        held.optional = need == Need::Optional && (held.last_used < self.frame || held.optional);
        held.last_used = self.frame;
        Some(held.word)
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
        let asked = || optional.iter().map(|&word| (word, Need::Optional)).chain(requested.iter().map(|&word| (word, Need::Required)));
        for (word, need) in asked() {
            let Some(key) = self.layout.key(word) else { continue };
            if self.slot_of(word).is_none() {
                fresh.push((need, self.layout.past_floor(key), word, key));
            }
            self.read_through(word, need);
        }
        fresh.sort_unstable_by_key(|&(need, past_floor, word, _)| (need, past_floor, word));

        let mut out = PoolFrame { fresh: fresh.len() as u32, ..PoolFrame::default() };
        let mut stale = mem::take(&mut self.stale);
        stale.retain(|&(_, word)| self.slot_of(word).is_some());
        let redrawn = stale.len().min(MOST_DRAWS_A_FRAME);
        let budget = MOST_DRAWS_A_FRAME - redrawn;
        let mut changed = Vec::new();
        let mut victims = None;
        let mut full = false;
        for &(need, _, word, key) in &fresh {
            if out.given as usize == budget {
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
                    if let Some(old) = self.slots[slot as usize].take()
                        && let Some(old_key) = self.layout.key(old.word)
                    {
                        let coarser = self.layout.coarser(old_key).and_then(|up| self.layout.word(up)).map_or(0, |up| self.value(up));
                        self.resolve(old_key, coarser, &mut changed);
                        out.evicted.push(old.word);
                    }
                    slot
                }
            };
            out.given += 1;
            out.draws.push(self.give(slot, word, key, pages, need));
            self.resolve(key, table_word(slot, key.mip), &mut changed);
        }
        // After the gives, so a stale page whose slot one of them took is not drawn over it.
        for (key, word) in stale.drain(..redrawn) {
            if let (Some(slot), Some(pages)) = (self.slot_of(word), self.layout.lamp(key.lamp)) {
                out.draws.push(PageDraw { slot, key, levels: pages.levels });
            }
        }
        self.stale = stale;
        // A page that waits only for the draw budget gets its slot with the next list; one the pool has no room for
        // asks for its coarser page, so its pixels read one mip up instead of the face's floor.
        self.parents = fresh
            .iter()
            .filter(|_| full)
            .filter(|&&(need, _, word, _)| need == Need::Required && self.slot_of(word).is_none())
            .filter_map(|&(_, _, _, key)| self.layout.word(self.layout.coarser(key)?))
            .collect();
        self.read.clear();
        for (word, need) in asked() {
            if let Some(page) = self.read_through(word, need) {
                self.read.push(page);
            }
        }
        self.read.sort_unstable();
        self.read.dedup();
        changed.sort_unstable();
        changed.dedup();
        out.changes = changed.into_iter().map(|word| (word, self.value(word))).collect();
        out
    }

    /// Slots in reverse eviction order, each with the list it was last read in when that was before this one: pages
    /// unread this list oldest first, a face's floor pages after them, then pages read only for a blend band. Never a
    /// pinned slot.
    fn victims(&self) -> Vec<(u32, Option<u64>)> {
        let mut held: Vec<_> = (0u32..)
            .zip(&self.slots)
            .skip(self.pinned as usize)
            .filter_map(|(slot, held)| {
                let held = (*held)?;
                let unread = held.last_used < self.frame;
                (unread || held.optional).then_some(Reverse((!unread, held.floor, held.last_used, slot)))
            })
            .collect();
        held.sort_unstable();
        held.into_iter().map(|Reverse((read, _, last_used, slot))| (slot, (!read).then_some(last_used))).collect()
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

/// Feeds the marked pages to the allocator and scatters its table changes into the lists buffer; the page draws follow.
pub(super) fn run_page_pool(
    atlas: Res<LampAtlas>,
    mut plain: ResMut<PlainTilesDrawn>,
    (storage, cache): (Res<RenderAssets<GpuShaderBuffer>>, Res<PipelineCache>),
    (device, queue, mut scatter, mut stage): (Res<RenderDevice>, Res<RenderQueue>, ResMut<TableScatter>, ResMut<StageEncoder<Prepared>>),
    (mut requests, counts): (ResMut<PageRequests>, Res<PoolCounts>),
    mut draws: ResMut<PageDraws>,
    mut state: ResMut<PoolState>,
) {
    draws.draws.clear();
    let late = mem::take(&mut plain.2);
    let lists = atlas.book.as_ref().and_then(|book| storage.get(&book.lists)).filter(|_| scatter.ready(&cache));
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
        let mut pool = PagePool::new(layout, atlas.static_slots());
        draws.draws = pool.pin();
        // The whole table in one write, which clears an older pool's words too.
        queue.write_buffer(&lists.buffer, u64::from(pool.layout().table_start) * 4, bytemuck::cast_slice(pool.table()));
        *state = PoolState { pool: Some(pool), key: Some(key) };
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
    let frame = pool.frame(&requested, &optional);
    scatter.scatter(&frame.changes, &lists.buffer, &cache, &device, &queue, &mut stage);
    counts.add(|tally| {
        tally.lists += 1;
        tally.asked = tally.asked.max(required.len() as u32);
        tally.band = tally.band.max(optional.len() as u32);
        if requested.len() as u32 > tally.wanted {
            tally.top = top_lamps(pool.layout(), &requested, |lamp| bake.casters(lamp).map_or(0.0, |casters| casters.radius));
        }
        tally.wanted = tally.wanted.max(requested.len() as u32);
        tally.fresh = tally.fresh.max(frame.fresh);
        tally.waiting = tally.waiting.max(frame.fresh - frame.given);
        tally.drawn += frame.given;
        tally.redrawn += frame.draws.len() as u32 - frame.given;
        tally.evicted += frame.evicted.len() as u32;
        (tally.resident, tally.slots) = (pool.resident() as u32, pool.slots.len() as u32);
        (tally.pinned, tally.owners) = (pool.pinned / FACES, pool.layout().lamps.iter().flatten().count() as u32);
        tally.oldest = tally.oldest.max(requests.age);
    });
    draws.draws.extend(frame.draws);
}

#[cfg(test)]
mod tests {
    use super::super::pages::pages_across;
    use super::*;

    fn layout() -> Arc<PageLayout> {
        Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(600.0), Some(40.0)]).unwrap())
    }

    fn word(layout: &PageLayout, lamp: u32, mip: u8, page: u16) -> u32 {
        let across = pages_across(layout.lamps[lamp as usize].unwrap().levels, mip) as u16;
        layout.word(PageKey { lamp, face: 0, mip, x: page % across, y: page / across }).unwrap()
    }

    #[test]
    fn a_resident_request_draws_nothing() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 8);
        let a = word(&layout, 1, 0, 0);
        assert_eq!(pool.frame(&[a, a], &[]).draws.len(), 1);
        let again = pool.frame(&[a], &[]);
        assert!(again.draws.is_empty() && again.changes.is_empty());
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
        assert_eq!(third.evicted, [a]);
        assert_eq!(third.fresh, 1);
        assert_eq!(third.draws[0].slot, slot_a);
        assert!(third.changes.contains(&(c, table_word(slot_a, 0))));
        assert_eq!(pool.resident(), 2);
    }

    #[test]
    fn a_page_touched_this_frame_is_never_evicted() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a], &[]);
        pool.frame(&[b], &[]);
        assert_eq!(pool.frame(&[a, c], &[]).evicted, [b]);
    }

    #[test]
    fn a_full_pool_of_touched_pages_makes_new_requests_wait() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a, b], &[]);
        let full = pool.frame(&[a, b, c], &[]);
        assert!(full.draws.is_empty() && full.changes.is_empty() && full.evicted.is_empty());
        assert_eq!(full.fresh, 1, "one page left waiting");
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
        assert_eq!(pool.frame(&[b], &[]).evicted, [a]);

        let mut alone = PagePool::new(layout, 1);
        alone.frame(&[coarse], &[]);
        let waits = alone.frame(&[a], &[]);
        assert!(waits.draws.is_empty() && waits.changes.is_empty(), "a's lookups read the coarse page until a fits");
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
        assert!(full.draws.is_empty() && full.changes.is_empty());
        assert_eq!(pool.read_words(), [coarse.min(mid), coarse.max(mid)]);
    }

    #[test]
    fn pinned_pages_are_drawn_first_and_never_evicted() {
        let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(40.0); 20]).unwrap());
        let mut pool = PagePool::new(layout.clone(), 128);
        let pins = pool.pin();
        assert!(pins.len() == 20 * FACES as usize && pins.len() > MOST_DRAWS_A_FRAME, "every owner face at once, past the draw budget");
        let pinned: Vec<u32> = pins.iter().map(|draw| layout.word(draw.key).unwrap()).collect();
        for (draw, &word) in pins.iter().zip(&pinned) {
            assert_eq!(draw.key.mip, draw.levels - 1);
            assert_eq!(pool.held(word).map(|(slot, _)| slot), Some(draw.slot), "held in the frame it is drawn");
        }
        assert!(pool.frame(&pinned, &[]).draws.is_empty(), "a list asking for them finds them drawn");
        let mut evictions = 0;
        for lamp in 0..20 {
            let fine: Vec<u32> = (0..16).map(|page| layout.word(PageKey { lamp, face: 1, mip: 0, x: page % 4, y: page / 4 }).unwrap()).collect();
            let out = pool.frame(&fine, &[]);
            evictions += out.evicted.len();
            assert!(out.evicted.iter().all(|word| !pinned.contains(word)));
        }
        assert!(evictions > 0 && pinned.iter().all(|&word| pool.held(word).is_some()));
        let crowded = 3 * FACES + MOST_DRAWS_A_FRAME as u32 + 1;
        assert_eq!(PagePool::new(layout, crowded).pin().len(), 3 * FACES as usize, "when not every owner fits: whole owners, and a frame's draws stay free");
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
        pool.frame(&[a, coarse, other], &[]);
        let slot_of = |word: u32| pool.held(word).unwrap().0;
        let slots = [slot_of(coarse), slot_of(a)];
        pool.redraw_where(|key| key.lamp == 1);
        let next = pool.frame(&[a, b], &[]);
        assert_eq!(next.draws.iter().map(|draw| draw.slot).collect::<Vec<_>>()[1..], slots);
        assert_eq!(next.draws.len(), 3);
        assert_eq!(next.changes.len(), 1, "only b's new slot");
        assert!(pool.frame(&[a, b], &[]).draws.is_empty());
    }

    #[test]
    fn a_stale_pages_slot_given_away_in_the_same_list_gets_no_redraw() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a], &[]);
        pool.frame(&[b], &[]);
        pool.redraw_where(|key| key.lamp == 1);
        let next = pool.frame(&[b, c], &[]);
        assert_eq!(next.evicted, [a]);
        let drawn: Vec<u32> = next.draws.iter().map(|draw| layout.word(draw.key).unwrap()).collect();
        assert_eq!(drawn, [c, b], "a's redraw would land under c");
    }

    #[test]
    fn every_table_word_names_its_nearest_resident_page_and_the_changes_alone_carry_it() {
        let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(300.0), Some(40.0), Some(120.0)]).unwrap());
        let (start, words) = (layout.table_start, layout.table_end - layout.table_start);
        let mut seed = 0x9e37_79b9_u32;
        let mut random = move |below: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % below
        };
        for slots in [12, 40] {
            let mut pool = PagePool::new(layout.clone(), slots);
            assert_eq!(pool.pin().is_empty(), slots < 3 * FACES, "pinned only when every owner fits");
            let mut gpu = pool.table().to_vec();
            let mut evictions = 0;
            for frame in 0..60 {
                let asked: Vec<u32> = (0..random(30)).map(|_| start + random(words)).collect();
                let band: Vec<u32> = (0..random(6)).map(|_| start + random(words)).collect();
                if frame % 7 == 0 {
                    pool.redraw_where(|key| key.lamp == frame % 3);
                }
                let out = pool.frame(&asked, &band);
                evictions += out.evicted.len();
                for (word, value) in out.changes {
                    gpu[(word - start) as usize] = value;
                }
                assert_eq!(gpu, pool.table(), "{slots} slots, frame {frame}");
                let resident: FxHashMap<u32, u32> = (0u32..).zip(&pool.slots).filter_map(|(slot, held)| Some((held.as_ref()?.word, slot))).collect();
                for word in layout.table_start..layout.table_end {
                    let mut walked = 0;
                    let mut at = layout.key(word);
                    while let Some(key) = at {
                        if let Some(&slot) = resident.get(&layout.word(key).unwrap()) {
                            walked = table_word(slot, key.mip);
                            break;
                        }
                        at = layout.coarser(key);
                    }
                    assert_eq!(pool.table()[(word - start) as usize], walked, "{slots} slots, frame {frame}, word {word}");
                }
            }
            assert!(evictions > 50, "{slots} slots: {evictions} evictions");
        }
    }

    #[test]
    fn a_frames_evictions_and_gives_go_up_as_one_list_with_each_word_once() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let (coarse, mid, fine) = (word(&layout, 1, 2, 0), word(&layout, 1, 1, 0), word(&layout, 1, 0, 0));
        pool.frame(&[coarse], &[]);
        pool.frame(&[fine], &[]);
        let out = pool.frame(&[mid], &[]);
        assert_eq!(out.evicted, [fine]);
        assert!(out.changes.windows(2).all(|pair| pair[0].0 < pair[1].0), "each word once");
        assert_eq!(out.changes.len(), 5, "mid and the four pages under it, the evicted one among them");
        assert!(out.changes.iter().all(|&(_, value)| value == table_word(out.draws[0].slot, 1)));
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
        assert_eq!(pool.frame(&[a], &[c]).evicted, [b]);
    }

    #[test]
    fn a_page_a_pixel_reads_takes_the_slot_of_a_page_read_only_for_a_blend_band() {
        let layout = layout();
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a], &[b]);
        let next = pool.frame(&[a, c], &[b]);
        assert_eq!(next.evicted, [b]);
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
        assert!(out.draws.is_empty() && out.changes.is_empty());
        assert_eq!(pool.resident(), 0);
    }
}
