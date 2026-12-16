use std::cmp::Reverse;
use std::mem;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bevy::ecs::prelude::{Query, Res, ResMut, Resource, With, Without};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{BufferId, PipelineCache};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::view::ExtractedView;
use rustc_hash::FxHashMap;

use super::LampAtlas;
use super::lamp_screen::{PageRequests, TableScatter};
use super::mover_pass::{ReadPages, StaticCastersReady};
use super::book::SquareRecord;
use super::pages::{FACES, LampPages, OPTIONAL_WORD, PageDraw, PageDraws, PageKey, PageLayout, SQUARE_FLOOR, SQUARE_LEVELS, SUN_SQUARES, WORD_PRESENT, WORD_SLOT, face_words, pages_across, table_word};
use super::shadow_mask::ScreenTexture;
use super::sun_squares::{Square, SquareMove, SunLight, place_squares, square_move};
use crate::world::view::ChildCamera;
use crate::world::world_pass::WorldCamera;
use crate::gpu::stage_encoder::{Prepared, StageEncoder};

pub(super) const MOST_DRAWS_A_FRAME: usize = 96;

#[derive(Clone, Copy)]
struct Held {
    word: u32,
    key: PageKey,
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
    /// Every page marked, those past the list's room too.
    pub marked: u32,
    pub run_words: u32,
    pub inline_tiles: u32,
    /// The lamp screen's most in one frame: lamps its pixels listed, lamps that lit them, and shadow lookups.
    pub walked: [u32; 3],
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

fn top_lamps(requested: impl Iterator<Item = PageKey>, radius: impl Fn(u32) -> f32) -> [(u32, u32, f32); TOP_LAMPS] {
    let mut by_lamp: FxHashMap<u32, u32> = FxHashMap::default();
    for key in requested {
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
    /// Each page the newest list asked for, once, floors and the waits' coarser pages included.
    asked: Vec<(u32, Need, PageKey)>,
    /// The asked pages without a slot, in the order they are given one: a square's floor pages first.
    fresh: Vec<(Need, bool, i16, u32, PageKey)>,
    /// In word order; `next_read` is the next list's, kept for its room.
    read: Vec<(u32, PageKey)>,
    next_read: Vec<(u32, PageKey)>,
    read_pages: ReadPages,
    stale: Vec<(PageKey, u32)>,
    /// The coarser pages of required pages left waiting, asked for with the next list so a wait reads one mip up.
    parents: Vec<(u32, Need, PageKey)>,
    /// The first slots, which hold the owner faces' coarsest pages for good.
    pinned: u32,
    /// Table words a square's move changed, for the next upload.
    moved: Vec<u32>,
    /// Each slot under the list its page was first read in, in list order: an entry goes stale once its slot's page is
    /// read in a later list or leaves.
    reads: Vec<(u64, u32)>,
}

impl PagePool {
    pub(super) fn new(layout: Arc<PageLayout>, slots: u32) -> Self {
        let table = vec![0; (layout.table_end - layout.table_start) as usize];
        Self {
            layout,
            slots: vec![None; slots as usize],
            free: (0..slots).rev().collect(),
            table,
            frame: 0,
            asked: Vec::new(),
            fresh: Vec::new(),
            read: Vec::new(),
            next_read: Vec::new(),
            read_pages: ReadPages::default(),
            stale: Vec::new(),
            parents: Vec::new(),
            pinned: 0,
            moved: Vec::new(),
            reads: Vec::new(),
        }
    }

    /// On a new pool: gives every lamp face's coarsest page a slot it keeps, all drawn in this one frame, so a lookup
    /// on any face of theirs always finds a page. When not every lamp fits, a frame's draws stay free for the rest. A
    /// sun square moves over the ground, so its pages are never pinned.
    pub(super) fn pin(&mut self) -> Vec<PageDraw> {
        let layout = self.layout.clone();
        let owners = (0u32..).zip(&layout.lamps).filter_map(|(lamp, pages)| Some((lamp, (*pages)?))).filter(|&(lamp, _)| layout.square(lamp).is_none());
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
        self.slots[slot as usize] = Some(Held { word, key, last_used: self.frame, floor: key.mip == pages.floor, optional: need == Need::Optional });
        self.reads.push((self.frame, slot));
        PageDraw { slot, key, levels: pages.levels }
    }

    /// The page in `slot`, if the list it was last read in is `frame`. Never a pinned slot.
    fn read_in(&self, slot: u32, frame: u64) -> Option<Held> {
        self.slots[slot as usize].filter(|held| slot >= self.pinned && held.last_used == frame)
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

    /// The page held in the slot the word's table value names, if it is this word's.
    fn holder(&self, word: u32) -> Option<Held> {
        self.read_slot(word).and_then(|slot| self.slots[slot as usize]).filter(|held| held.word == word)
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
        Some((self.slot_of(word)?, self.read.binary_search_by_key(&word, |&(word, _)| word).is_ok()))
    }

    pub(super) fn read_pages(&self) -> &ReadPages {
        &self.read_pages
    }

    pub(super) fn asked(&self) -> &[(u32, Need, PageKey)] {
        &self.asked
    }

    /// Queues the resident pages `touched` picks to be drawn again in their own slots, for casters that changed after
    /// them: a late caster's lamp, a prop that came to rest or woke.
    pub(super) fn redraw_where(&mut self, touched: impl Fn(PageKey) -> bool) {
        let stale = self.slots.iter().flatten().filter(|held| touched(held.key)).map(|held| (held.key, held.word));
        self.stale.extend(stale);
        self.stale.sort_unstable_by_key(|&(key, word)| (self.layout.past_floor(key), word));
        self.stale.dedup();
    }

    /// Touches the page the lookups read for this word.
    fn read_through(&mut self, word: u32, need: Need) -> Option<(u32, PageKey)> {
        let slot = self.read_slot(word)?;
        let frame = self.frame;
        let held = self.slots[slot as usize].as_mut()?;
        let first_read = held.last_used < frame;
        held.optional = need == Need::Optional && (first_read || held.optional);
        held.last_used = frame;
        let read = (held.word, held.key);
        if first_read {
            self.reads.push((frame, slot));
        }
        Some(read)
    }

    /// `marked`: the pages pixels read, each bringing its face's floor page, and under `OPTIONAL_WORD` the blend band's
    /// next mips, given slots only when no page a pixel reads loses one.
    pub(super) fn frame(&mut self, marked: &[u32]) -> PoolFrame {
        if self.reads.len() > 2 * self.slots.len() {
            let mut reads = mem::take(&mut self.reads);
            reads.retain(|&(frame, slot)| self.read_in(slot, frame).is_some());
            self.reads = reads;
        }
        self.frame += 1;
        let mut asked = mem::take(&mut self.asked);
        asked.clear();
        asked.append(&mut self.parents);
        for &mark in marked {
            let (word, need) = if mark & OPTIONAL_WORD == 0 { (mark, Need::Required) } else { (mark & !OPTIONAL_WORD, Need::Optional) };
            // A resident page's key is held; only a miss decodes its word.
            let Some(key) = self.holder(word).map(|held| held.key).or_else(|| self.layout.key(word)) else { continue };
            asked.push((word, need, key));
            asked.extend(self.layout.floor(key).filter(|_| need == Need::Required).and_then(|floor| Some((self.layout.word(floor)?, need, floor))));
        }
        // A page asked both ways keeps its required entry, which sorts first.
        asked.sort_unstable_by_key(|&(word, need, _)| (word, need));
        asked.dedup_by_key(|&mut (word, ..)| word);
        let mut fresh = mem::take(&mut self.fresh);
        fresh.clear();
        for &(word, need, key) in &asked {
            if self.slot_of(word).is_none() {
                let past_floor = self.layout.past_floor(key);
                fresh.push((need, !(past_floor == 0 && self.layout.square(key.lamp).is_some()), past_floor, word, key));
            }
            self.read_through(word, need);
        }
        fresh.sort_unstable();

        let mut out = PoolFrame { fresh: fresh.len() as u32, ..PoolFrame::default() };
        let mut stale = mem::take(&mut self.stale);
        stale.retain(|&(_, word)| self.slot_of(word).is_some());
        // Redraws keep at most half the draws from the gives, so a burst of them never starves pixels on a coarser page.
        // A square's floor pages go past the budget: ground a square newly covers reads its floor mip at once, never full sun.
        let floors = fresh.iter().take_while(|&&(need, after_floors, ..)| need == Need::Required && !after_floors).count();
        let budget = (MOST_DRAWS_A_FRAME - stale.len().min(MOST_DRAWS_A_FRAME / 2)).max(floors);
        let mut changed = mem::take(&mut self.moved);
        let mut victims = None;
        let mut full = false;
        for &(need, _, _, word, key) in &fresh {
            if out.given as usize == budget {
                break;
            }
            let Some(pages) = self.layout.lamp(key.lamp) else { continue };
            let slot = match self.free.pop() {
                Some(slot) => slot,
                None => {
                    let victims = victims.get_or_insert_with(|| self.victims(budget - out.given as usize));
                    let Some(&(slot, unread_since)) = victims.last() else {
                        full = true;
                        break;
                    };
                    if need == Need::Optional && unread_since.is_none_or(|last| last + OPTIONAL_GRACE > self.frame) {
                        full = true;
                        continue;
                    }
                    victims.pop();
                    if let Some(old) = self.slots[slot as usize].take() {
                        let coarser = self.layout.coarser(old.key).and_then(|up| self.layout.word(up)).map_or(0, |up| self.value(up));
                        self.resolve(old.key, coarser, &mut changed);
                        out.evicted.push(old.word);
                    }
                    slot
                }
            };
            out.given += 1;
            out.draws.push(self.give(slot, word, key, pages, need));
            self.resolve(key, table_word(slot, key.mip), &mut changed);
        }
        // After the gives, in the draws they left, so a stale page whose slot one of them took is not drawn over it.
        let redrawn = stale.len().min(MOST_DRAWS_A_FRAME.saturating_sub(out.given as usize));
        for (key, word) in stale.drain(..redrawn) {
            if let (Some(slot), Some(pages)) = (self.slot_of(word), self.layout.lamp(key.lamp)) {
                out.draws.push(PageDraw { slot, key, levels: pages.levels });
            }
        }
        self.stale = stale;
        // A page that waits only for the draw budget gets its slot with the next list; one the pool has no room for
        // asks for its coarser page, so its pixels read one mip up instead of the face's floor.
        let mut parents = mem::take(&mut self.parents);
        parents.extend(
            fresh
                .iter()
                .filter(|_| full)
                .filter(|&&(need, _, _, word, _)| need == Need::Required && self.slot_of(word).is_none())
                .filter_map(|&(.., key)| self.layout.coarser(key).and_then(|up| Some((self.layout.word(up)?, Need::Required, up)))),
        );
        self.parents = parents;
        self.fresh = fresh;
        let mut read = mem::take(&mut self.next_read);
        read.clear();
        read.extend(asked.iter().filter_map(|&(word, need, _)| self.read_through(word, need)));
        read.sort_unstable_by_key(|&(word, _)| word);
        read.dedup_by_key(|&mut (word, _)| word);
        if read != self.read {
            self.read_pages = ReadPages::new(&read);
        }
        self.next_read = mem::replace(&mut self.read, read);
        self.asked = asked;
        self.moved = changed;
        out.changes = self.take_moved();
        out
    }

    /// Moves a square owner's resident pages with its square, `by` whole floor pages in columns and rows: pages that
    /// leave the square or are coarser than its floor give up their slots, all of them when the square's pages no
    /// longer hold. Its table words follow in the next changes.
    pub(super) fn move_square(&mut self, owner: u32, moved: SquareMove) {
        let layout = self.layout.clone();
        let Some(pages) = layout.lamp(owner).filter(|_| moved != SquareMove::Kept) else { return };
        let mut resident = FxHashMap::default();
        for slot in 0..self.slots.len() {
            let Some(held) = self.slots[slot].as_mut().filter(|held| held.key.lamp == owner) else { continue };
            match moved_key(&layout, moved, held.key) {
                Some((key, word)) => {
                    (held.key, held.word) = (key, word);
                    resident.insert(word, slot as u32);
                }
                None => {
                    self.slots[slot] = None;
                    self.free.push(slot as u32);
                }
            }
        }
        for mip in (0..pages.levels).rev() {
            let across = pages_across(pages.levels, mip) as u16;
            for (x, y) in (0..across).flat_map(|y| (0..across).map(move |x| (x, y))) {
                let key = PageKey { lamp: owner, face: 0, mip, x, y };
                let Some(word) = layout.word(key) else { continue };
                let value = resident.get(&word).map_or_else(|| layout.coarser(key).and_then(|up| layout.word(up)).map_or(0, |up| self.value(up)), |&slot| table_word(slot, mip));
                let at = &mut self.table[(word - layout.table_start) as usize];
                if *at != value {
                    *at = value;
                    self.moved.push(word);
                }
            }
        }
        self.stale.retain_mut(|(key, word)| key.lamp != owner || moved_key(&layout, moved, *key).map(|now| (*key, *word) = now).is_some());
        self.parents.retain(|&(_, _, key)| key.lamp != owner);
        // A shift keeps the word order inside each mip, so the owner's run stays sorted.
        let words = layout.owner_words(owner);
        let [first, last] = [words.start, words.end].map(|word| self.read.partition_point(|&(read, _)| read < word));
        let read: Vec<(u32, PageKey)> = self.read[first..last].iter().filter_map(|&(_, key)| moved_key(&layout, moved, key).map(|(key, word)| (word, key))).collect();
        self.read_pages.set_face((owner, 0), &read);
        self.read.splice(first..last, read);
    }

    /// Whether the pool may serve the sun of `squares`: every placed square's floor pages hold slots. A lookup that
    /// finds no page reads full sun, so until then the sun readers keep the leaves' sun.
    fn floors_held(&self, squares: &[Option<Square>; SUN_SQUARES]) -> bool {
        let layout = &self.layout;
        squares[0].is_some() && (0..SUN_SQUARES).filter(|&at| squares[at].is_some()).all(|at| floor_words(layout, layout.square_owner(at)).all(|word| self.slot_of(word).is_some()))
    }

    /// The table words changed since the last upload, with their values.
    fn take_moved(&mut self) -> Vec<(u32, u32)> {
        let mut words = mem::take(&mut self.moved);
        words.sort_unstable();
        words.dedup();
        words.into_iter().map(|word| (word, self.value(word))).collect()
    }

    /// The `most` slots evicted first, in reverse eviction order, each with the list it was last read in when that was
    /// before this one: pages unread this list oldest first, a face's floor pages after them, then pages read only for
    /// a blend band. Never a pinned slot.
    fn victims(&self, most: usize) -> Vec<(u32, Option<u64>)> {
        let (unread, read) = self.reads.split_at(self.reads.partition_point(|&(frame, _)| frame < self.frame));
        let (mut victims, mut floors) = (Vec::new(), Vec::new());
        'order: for lists in [unread, read] {
            for list in lists.chunk_by(|a, b| a.0 == b.0) {
                let (frame, start, floor_start) = (list[0].0, victims.len(), floors.len());
                let unread_since = (frame < self.frame).then_some(frame);
                for &(_, slot) in list {
                    if let Some(held) = self.read_in(slot, frame).filter(|held| unread_since.is_some() || held.optional) {
                        if held.floor { &mut floors } else { &mut victims }.push((slot, unread_since));
                    }
                }
                sort_unique_from(&mut victims, start);
                sort_unique_from(&mut floors, floor_start);
                if victims.len() >= most {
                    break 'order;
                }
            }
            victims.append(&mut floors);
            if victims.len() >= most {
                break;
            }
        }
        victims.truncate(most);
        victims.reverse();
        victims
    }
}

/// Sorts `list` from `start` on and drops the repeats there: a slot given twice in one list is filed twice under it.
fn sort_unique_from(list: &mut Vec<(u32, Option<u64>)>, start: usize) {
    list[start..].sort_unstable();
    let mut kept = start;
    for at in start..list.len() {
        if kept == start || list[at] != list[kept - 1] {
            list[kept] = list[at];
            kept += 1;
        }
    }
    list.truncate(kept);
}

/// Every floor page of a square owner: asked for each frame, so ground that turns into view reads the floor at least.
fn floor_words(layout: &PageLayout, owner: u32) -> impl Iterator<Item = u32> + '_ {
    let across = pages_across(SQUARE_LEVELS, SQUARE_FLOOR) as u16;
    (0..across * across).filter_map(move |page| layout.word(PageKey { lamp: owner, face: 0, mip: SQUARE_FLOOR, x: page % across, y: page / across }))
}

/// A square owner's page after its square moved, with its word: the page over the same ground, none once that leaves
/// the square, is coarser than its floor or the square's pages no longer hold.
fn moved_key(layout: &PageLayout, moved: SquareMove, key: PageKey) -> Option<(PageKey, u32)> {
    let by = match moved {
        SquareMove::Kept => return Some((key, layout.word(key)?)),
        SquareMove::Shifted(by) => by * (1 << layout.lamp(key.lamp)?.floor.checked_sub(key.mip)?),
        SquareMove::Lost => return None,
    };
    let at = |page: u16, by: i32| u16::try_from(i32::from(page) + by).ok();
    let key = PageKey { x: at(key.x, by.x)?, y: at(key.y, by.y)?, ..key };
    Some((key, layout.word(key)?))
}

/// A table word after `owner`'s square moved, as `moved_key` moves it. Other owners' words stay.
fn moved_word(layout: &PageLayout, owner: u32, moved: SquareMove, word: u32) -> Option<u32> {
    if !layout.owner_words(owner).contains(&word) {
        return Some(word);
    }
    Some(moved_key(layout, moved, layout.key(word)?)?.1)
}

/// Moves marks made with the squares `marked` to the pages over the same ground of the squares `now`, dropping those
/// that leave them: a request list is read back frames after its marks.
fn follow_squares(marks: &mut Vec<u32>, layout: &PageLayout, marked: &[Option<Square>; SUN_SQUARES], now: &[Option<Square>; SUN_SQUARES]) {
    for (at, (was, now)) in marked.iter().zip(now).enumerate() {
        let (owner, moved) = (layout.square_owner(at), square_move(was.as_ref(), now.as_ref()));
        if moved != SquareMove::Kept {
            marks.retain_mut(|mark| moved_word(layout, owner, moved, *mark & !OPTIONAL_WORD).map(|word| *mark = word | (*mark & OPTIONAL_WORD)).is_some());
        }
    }
}

#[derive(Resource, Default)]
pub(super) struct PoolState {
    pub(super) pool: Option<PagePool>,
    key: Option<(usize, u32, BufferId)>,
    pub(super) squares: [Option<Square>; SUN_SQUARES],
    /// The squares the marks of each request copy still to be read were made with, by copy.
    marked_with: Vec<(u64, [Option<Square>; SUN_SQUARES])>,
}

/// The main view's sun this frame, decided once for every reader: `serves` once every placed square's floor pages hold
/// slots, so every sun reader takes its shadow and open sky from them (a square's floor pages until its finer ones are
/// drawn), and `screen` where the view has a screen texture the screen sun is written to.
#[derive(Resource, Clone, Copy, Default)]
pub(super) struct SunSource {
    pub(super) serves: bool,
    pub(super) screen: bool,
}

impl PoolState {
    /// The pool, if its table lives in this lists buffer for this layout; any other buffer has other words.
    pub(super) fn serving(&self, layout: Option<&Arc<PageLayout>>, lists: BufferId) -> Option<&PagePool> {
        let key = self.key?;
        (layout.is_some_and(|layout| Arc::as_ptr(layout).addr() == key.0) && key.2 == lists).then_some(self.pool.as_ref()?)
    }

    pub(super) fn square_records(&self) -> [SquareRecord; SUN_SQUARES] {
        std::array::from_fn(|at| {
            let pages = self.pool.as_ref().and_then(|pool| pool.layout.lamp(pool.layout.square_owner(at)));
            self.squares[at].zip(pages).map_or_else(SquareRecord::default, |(square, pages)| square.record(pages))
        })
    }
}

/// Feeds the marked pages to the allocator and scatters its table changes into the lists buffer; the caster pass follows.
pub(super) fn run_page_pool(
    atlas: Res<LampAtlas>,
    mut ready: ResMut<StaticCastersReady>,
    (storage, cache): (Res<RenderAssets<GpuShaderBuffer>>, Res<PipelineCache>),
    (device, queue, mut scatter, mut stage): (Res<RenderDevice>, Res<RenderQueue>, ResMut<TableScatter>, ResMut<StageEncoder<Prepared>>),
    (mut requests, counts): (ResMut<PageRequests>, Res<PoolCounts>),
    (sun, screen_texture, views): (Res<SunLight>, Res<ScreenTexture>, Query<&ExtractedView, (With<WorldCamera>, Without<ChildCamera>)>),
    (mut draws, mut state, mut source): (ResMut<PageDraws>, ResMut<PoolState>, ResMut<SunSource>),
) {
    let view = views.iter().next();
    // The screen texture and the prepass both take the camera's target size, which a viewport inside it never changes.
    let screen = view.is_some() && screen_texture.size.x > 0;
    *source = SunSource { serves: false, screen };
    let lists = atlas.book.as_ref().and_then(|book| storage.get(&book.lists)).filter(|_| scatter.ready(&cache));
    let (Some(layout), Some(bake), Some(lists)) = (atlas.pages.clone().filter(|_| atlas.pool_on()), atlas.bake.as_ref(), lists) else {
        *state = PoolState::default();
        draws.draws.clear();
        (draws.pool_side, draws.dropped) = (0, false);
        source.serves = false;
        return;
    };
    let key = (Arc::as_ptr(&layout).addr(), atlas.pool_side, lists.buffer.id());
    if ready.bake != Some(Arc::as_ptr(bake).addr()) {
        return;
    }
    // A list the caster pass could not draw waits for it, rather than a new pool and a whole table upload each frame. The
    // squares stay, so this frame's marks are made with them; the list still unread keeps its squares too.
    if draws.dropped && state.key == Some(key) {
        let (copy, next, squares) = (requests.copy, requests.next_copy, state.squares);
        state.marked_with.retain(|&(marked, _)| marked >= copy && marked != next);
        state.marked_with.push((next, squares));
        return;
    }
    draws.draws.clear();
    let (late, squares_late) = (mem::take(&mut ready.late), mem::take(&mut ready.squares_late));
    if state.key != Some(key) {
        let mut pool = PagePool::new(layout, atlas.static_slots());
        draws.draws = pool.pin();
        // The whole table in one write, which clears an older pool's words too.
        queue.write_buffer(&lists.buffer, u64::from(pool.layout().table_start) * 4, bytemuck::cast_slice(pool.table()));
        *state = PoolState { pool: Some(pool), key: Some(key), ..PoolState::default() };
        draws.dropped = false;
    }
    draws.pool_side = atlas.pool_side;
    let state = &mut *state;
    let Some(pool) = state.pool.as_mut() else { return };
    let layout = pool.layout.clone();
    if !late.is_empty() || squares_late {
        pool.redraw_where(|key| late.contains(&key.lamp) || (squares_late && layout.square(key.lamp).is_some()));
    }
    let eye = view.map_or(bevy::math::Vec3::ZERO, |view| view.world_from_view.translation());
    let squares = place_squares(&sun, eye, &state.squares);
    for (at, (was, now)) in state.squares.iter().zip(&squares).enumerate() {
        pool.move_square(layout.square_owner(at), square_move(was.as_ref(), now.as_ref()));
    }
    state.squares = squares;
    let requests = &mut *requests;
    let fresh = mem::take(&mut requests.fresh);
    let marked = state.marked_with.iter().find(|&&(copy, _)| copy == requests.copy).map_or([None; SUN_SQUARES], |&(_, marked)| marked);
    if fresh {
        follow_squares(&mut requests.words, &layout, &marked, &squares);
    }
    state.marked_with.retain(|&(copy, _)| copy > requests.copy && copy != requests.next_copy);
    state.marked_with.push((requests.next_copy, squares));
    if !fresh {
        scatter.scatter(&pool.take_moved(), &lists.buffer, &cache, &device, &queue, &mut stage);
        source.serves = pool.floors_held(&state.squares);
        return;
    }
    requests.words.extend((0..SUN_SQUARES).filter(|&at| squares[at].is_some()).flat_map(|at| floor_words(&layout, layout.square_owner(at))));
    let frame = pool.frame(&requests.words);
    scatter.scatter(&frame.changes, &lists.buffer, &cache, &device, &queue, &mut stage);
    source.serves = pool.floors_held(&state.squares);
    let band = requests.words.iter().filter(|&&word| word & OPTIONAL_WORD != 0).count() as u32;
    let wanted = || pool.asked().iter().filter(|&&(_, need, _)| need == Need::Required).map(|&(.., key)| key);
    let wanted_count = wanted().count() as u32;
    counts.add(|tally| {
        tally.lists += 1;
        tally.asked = tally.asked.max(requests.words.len() as u32 - band);
        tally.band = tally.band.max(band);
        tally.marked = tally.marked.max(requests.marked);
        tally.run_words = tally.run_words.max(requests.run_words);
        tally.inline_tiles = tally.inline_tiles.max(requests.inline_tiles);
        if requests.walked[0] > tally.walked[0] {
            tally.walked = requests.walked;
        }
        if wanted_count > tally.wanted {
            tally.top = top_lamps(wanted(), |lamp| bake.casters(lamp).map_or(0.0, |casters| casters.radius));
        }
        tally.wanted = tally.wanted.max(wanted_count);
        tally.fresh = tally.fresh.max(frame.fresh);
        tally.waiting = tally.waiting.max(frame.fresh - frame.given);
        tally.drawn += frame.given;
        tally.redrawn += frame.draws.len() as u32 - frame.given;
        tally.evicted += frame.evicted.len() as u32;
        (tally.resident, tally.slots) = (pool.resident() as u32, pool.slots.len() as u32);
        (tally.pinned, tally.owners) = (pool.pinned / FACES, layout.lamps[..layout.square_owner(0) as usize].iter().flatten().count() as u32);
        tally.oldest = tally.oldest.max(requests.age);
    });
    draws.draws.extend(frame.draws);
}

#[cfg(test)]
mod tests {
    use bevy::math::{IVec2, Vec2};

    use super::super::pages::{MOST_POOL_HEIGHT, MOST_POOL_WIDTH, PAGE_TEXELS, overlay_slots};
    use super::super::sun_squares::{SKY_SQUARE, eye_over, low_sun, sun_of};
    use super::*;

    /// Each table word as the walk up its mips finds it: the nearest resident page at or above it, else 0.
    fn walked_table(pool: &PagePool) -> Vec<u32> {
        let resident: FxHashMap<u32, u32> = (0u32..).zip(&pool.slots).filter_map(|(slot, held)| Some((held.as_ref()?.word, slot))).collect();
        let walked = |word: u32| std::iter::successors(pool.layout.key(word), |&key| pool.layout.coarser(key)).find_map(|key| Some(table_word(*resident.get(&pool.layout.word(key)?)?, key.mip)));
        (pool.layout.table_start..pool.layout.table_end).map(|word| walked(word).unwrap_or(0)).collect()
    }

    #[test]
    fn sun_squares_join_the_pool_unpinned_and_every_lamp_pin_and_static_slot_still_fits() {
        for pool_side in [MOST_POOL_WIDTH / 2, MOST_POOL_WIDTH] {
            let slots = pool_side / PAGE_TEXELS * (MOST_POOL_HEIGHT / PAGE_TEXELS);
            let statics = slots - overlay_slots(slots);
            assert!(statics - 1 <= WORD_SLOT, "every static slot fits a table word's slot bits");
            let lamps = statics as usize / 2 / FACES as usize;
            let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &vec![Some(40.0); lamps], SUN_SQUARES).unwrap());
            let mut pool = PagePool::new(layout.clone(), statics);
            let pins = pool.pin();
            assert_eq!(pins.len(), lamps * FACES as usize, "every lamp face is pinned with the squares in the layout");
            assert!(pins.iter().all(|draw| layout.square(draw.key.lamp).is_none()));
            let owner = layout.square_owner(SKY_SQUARE);
            let fine = layout.word(PageKey { lamp: owner, face: 0, mip: 0, x: 31, y: 31 }).unwrap();
            let drawn = pool.frame(&[fine]).draws;
            assert_eq!(drawn.iter().map(|draw| (draw.key.mip, draw.key.x)).collect::<Vec<_>>(), [(2, 7), (0, 31)], "a square's page brings its floor page, not its coarsest");
            assert!(drawn.iter().all(|draw| draw.slot >= pool.pinned && draw.slot <= WORD_SLOT));
            assert_eq!(pool.table()[(fine - layout.table_start) as usize], table_word(drawn[1].slot, 0));
        }
    }

    #[test]
    fn a_square_that_moves_keeps_its_pages_on_the_same_ground_and_drops_those_it_leaves() {
        let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(40.0)], 1).unwrap());
        let owner = layout.square_owner(0);
        let word = |mip: u8, x: u16, y: u16| layout.word(PageKey { lamp: owner, face: 0, mip, x, y }).unwrap();
        let lamp = layout.word(PageKey { lamp: 0, face: 2, mip: 0, x: 0, y: 0 }).unwrap();
        let mut pool = PagePool::new(layout.clone(), 64);
        pool.frame(&[word(0, 9, 4), word(1, 1, 0), word(0, 0, 0), lamp]);
        let slot = |pool: &PagePool, word: u32| pool.held(word).map(|(slot, _)| slot);
        let [fine, floor, lamp_slot] = [word(0, 9, 4), word(2, 2, 1), lamp].map(|word| slot(&pool, word));
        pool.move_square(owner, SquareMove::Shifted(IVec2::new(-1, 1)));
        assert_eq!([word(0, 5, 8), word(2, 1, 2), lamp].map(|word| slot(&pool, word)), [fine, floor, lamp_slot], "a floor page's step: four mip 0 pages");
        assert_eq!([word(0, 9, 4), word(1, 1, 0), word(0, 0, 0)].map(|word| slot(&pool, word)), [None; 3]);
        assert_eq!(pool.resident(), 4, "the pages pushed off the square's edge give up their slots, the lamp's keep theirs");
        assert!(pool.held(word(0, 5, 8)).is_some_and(|(_, read)| read), "a moved page is read where it now lies");
        assert_eq!(pool.table(), walked_table(&pool));
        let moved = pool.take_moved();
        assert!(!moved.is_empty() && moved.windows(2).all(|pair| pair[0].0 < pair[1].0) && moved.iter().all(|&(word, value)| pool.table()[(word - layout.table_start) as usize] == value));
        assert!(pool.take_moved().is_empty());
        pool.move_square(owner, SquareMove::Lost);
        assert_eq!((pool.resident(), slot(&pool, lamp)), (2, lamp_slot), "a square whose pages no longer hold drops them all");
        assert_eq!(pool.table(), walked_table(&pool));
    }

    #[test]
    fn marks_made_before_a_square_moved_name_the_pages_over_the_same_ground() {
        let layout = PageLayout::new(0..u32::MAX, 0, &[Some(40.0)], 1).unwrap();
        let owner = layout.square_owner(0);
        let word = |x: u16| layout.word(PageKey { lamp: owner, face: 0, mip: 0, x, y: 4 }).unwrap();
        let lamp = layout.word(PageKey { lamp: 0, face: 2, mip: 0, x: 0, y: 0 }).unwrap();
        let place = |x: f32| place_squares(&sun_of(low_sun(), &[512.0]), eye_over(low_sun(), Vec2::new(x, 0.0), 0.0), &[None; SUN_SQUARES]);
        let mut marks = vec![word(9) | OPTIONAL_WORD, word(1), lamp];
        follow_squares(&mut marks, &layout, &place(0.0), &place(128.0));
        assert_eq!(marks, [word(5) | OPTIONAL_WORD, lamp], "a floor page is four mip 0 pages; one pushed off the edge is dropped");
        follow_squares(&mut marks, &layout, &[None; SUN_SQUARES], &place(128.0));
        assert_eq!(marks, [lamp], "marks made with no square known");
    }

    #[test]
    fn a_squares_floor_pages_are_all_asked_and_held_while_finer_ones_come_and_go() {
        let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(40.0)], 1).unwrap());
        let owner = layout.square_owner(0);
        let floors: Vec<u32> = floor_words(&layout, owner).collect();
        assert_eq!(floors.len(), 64);
        assert!(floors.iter().all(|&word| layout.key(word).is_some_and(|key| key.lamp == owner && key.mip == SQUARE_FLOOR)));
        let mut pool = PagePool::new(layout.clone(), 80);
        assert_eq!(pool.frame(&floors).draws.len(), 64);
        for x in 0..32 {
            let fine = layout.word(PageKey { lamp: owner, face: 0, mip: 0, x, y: 0 }).unwrap();
            pool.frame(&[&floors[..], &[fine]].concat());
        }
        assert!(floors.iter().all(|&word| pool.held(word).is_some()), "the floor stays while finer pages share the rest");
    }

    #[test]
    fn the_pool_serves_the_sun_only_while_every_placed_squares_floor_pages_hold_slots() {
        let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(40.0)], SUN_SQUARES).unwrap());
        let squares = place_squares(&sun_of(low_sun(), &[512.0, 2048.0]), bevy::math::Vec3::ZERO, &[None; SUN_SQUARES]);
        let mut pool = PagePool::new(layout.clone(), 1024);
        assert!(!pool.floors_held(&squares), "squares placed, no page given");
        let floors: Vec<u32> = (0..SUN_SQUARES).filter(|&at| squares[at].is_some()).flat_map(|at| floor_words(&layout, layout.square_owner(at))).collect();
        pool.frame(&floors[..64]);
        assert!(!pool.floors_held(&squares), "one square's floor alone");
        pool.frame(&floors);
        assert!(pool.floors_held(&squares));
        pool.move_square(layout.square_owner(1), SquareMove::Lost);
        assert!(!pool.floors_held(&squares), "a lost square's pages are gone");
        assert!(!pool.floors_held(&[None; SUN_SQUARES]), "no square, no pool sun");
    }

    #[test]
    fn the_states_change_with_the_squares_and_whether_the_pool_serves_the_sun() {
        let state = PoolState { squares: place_squares(&sun_of(low_sun(), &[512.0]), bevy::math::Vec3::ZERO, &[None; SUN_SQUARES]), ..PoolState::default() };
        let mut data = super::super::book::StatesData::default();
        assert_eq!([true, false, false, true].map(|serves| data.take_pool(&state, serves)), [true, true, false, true]);
    }

    const FINEST_FLOORS: u32 = 4096;
    const COARSEST_FLOORS: u32 = 0;

    fn layout(unit: u32) -> Arc<PageLayout> {
        Arc::new(PageLayout::new(0..u32::MAX, unit, &[Some(600.0), Some(40.0)], 0).unwrap())
    }

    fn word(layout: &PageLayout, lamp: u32, mip: u8, page: u16) -> u32 {
        let across = pages_across(layout.lamps[lamp as usize].unwrap().levels, mip) as u16;
        layout.word(PageKey { lamp, face: 0, mip, x: page % across, y: page / across }).unwrap()
    }

    #[test]
    fn a_resident_request_draws_nothing() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 8);
        let a = word(&layout, 1, 0, 0);
        assert_eq!(pool.frame(&[a, a]).draws.len(), 1);
        let again = pool.frame(&[a]);
        assert!(again.draws.is_empty() && again.changes.is_empty());
        assert_eq!(pool.resident(), 1);
    }

    #[test]
    fn coarse_pages_are_given_first_under_the_budget_and_the_rest_wait() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 4096);
        let mut requested: Vec<u32> = (0..100).map(|x| word(&layout, 0, 0, x)).collect();
        requested.push(word(&layout, 0, 1, 0));
        requested.push(word(&layout, 0, 6, 0));
        let first = pool.frame(&requested);
        assert_eq!(first.draws.len(), MOST_DRAWS_A_FRAME);
        assert_eq!(first.draws[0].key.mip, 6);
        assert_eq!(first.draws[0].levels, 7);
        assert_eq!(first.draws[1].key.mip, 1);
        assert!(first.draws[2..].iter().all(|draw| draw.key.mip == 0));
        assert_eq!(pool.frame(&requested).draws.len(), requested.len() - MOST_DRAWS_A_FRAME);
        assert!(pool.frame(&requested).draws.is_empty());
    }

    #[test]
    fn lru_eviction_takes_the_oldest() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        let slot_a = pool.frame(&[a]).draws[0].slot;
        pool.frame(&[b]);
        let third = pool.frame(&[c]);
        assert_eq!(third.evicted, [a]);
        assert_eq!(third.fresh, 1);
        assert_eq!(third.draws[0].slot, slot_a);
        assert!(third.changes.contains(&(c, table_word(slot_a, 0))));
        assert_eq!(pool.resident(), 2);
    }

    #[test]
    fn a_page_touched_this_frame_is_never_evicted() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a]);
        pool.frame(&[b]);
        assert_eq!(pool.frame(&[a, c]).evicted, [b]);
    }

    #[test]
    fn a_full_pool_of_touched_pages_makes_new_requests_wait() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a, b]);
        let full = pool.frame(&[a, b, c]);
        assert!(full.draws.is_empty() && full.changes.is_empty() && full.evicted.is_empty());
        assert_eq!(full.fresh, 1, "one page left waiting");
        let parent = layout.word(layout.coarser(layout.key(c).unwrap()).unwrap()).unwrap();
        let next = pool.frame(&[c]);
        assert_eq!(next.draws.iter().map(|draw| layout.word(draw.key).unwrap()).collect::<Vec<_>>(), [parent, c], "the wait brings the parent first");
    }

    #[test]
    fn a_faces_coarsest_page_goes_last() {
        let layout = layout(COARSEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 3);
        let coarse = word(&layout, 1, 2, 0);
        let a = word(&layout, 1, 0, 0);
        pool.frame(&[coarse]);
        pool.frame(&[a]);
        let other_face = layout.word(PageKey { lamp: 1, face: 1, mip: 0, x: 0, y: 0 }).unwrap();
        assert_eq!(pool.frame(&[other_face]).evicted, [a]);

        let mut alone = PagePool::new(layout, 1);
        alone.frame(&[coarse]);
        let waits = alone.frame(&[a]);
        assert!(waits.draws.is_empty() && waits.changes.is_empty(), "a's lookups read the coarse page until a fits");
    }

    #[test]
    fn a_page_read_only_as_a_fallback_is_never_evicted() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 2);
        let coarse = word(&layout, 1, 2, 0);
        let mid = word(&layout, 1, 1, 0);
        let [fine, other] = [0, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[coarse]);
        pool.frame(&[mid]);
        let full = pool.frame(&[coarse, fine, other]);
        assert!(full.draws.is_empty() && full.changes.is_empty());
        assert!([coarse, mid].iter().all(|&word| pool.held(word).is_some_and(|(_, read)| read)));
    }

    #[test]
    fn pinned_pages_are_drawn_first_and_never_evicted() {
        let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(40.0); 20], 0).unwrap());
        let mut pool = PagePool::new(layout.clone(), 128);
        let pins = pool.pin();
        assert!(pins.len() == 20 * FACES as usize && pins.len() > MOST_DRAWS_A_FRAME, "every owner face at once, past the draw budget");
        let pinned: Vec<u32> = pins.iter().map(|draw| layout.word(draw.key).unwrap()).collect();
        for (draw, &word) in pins.iter().zip(&pinned) {
            assert_eq!(draw.key.mip, draw.levels - 1);
            assert_eq!(pool.held(word).map(|(slot, _)| slot), Some(draw.slot), "held in the frame it is drawn");
        }
        assert!(pool.frame(&pinned).draws.is_empty(), "a list asking for them finds them drawn");
        let mut evictions = 0;
        for lamp in 0..20 {
            let fine: Vec<u32> = (0..16).map(|page| layout.word(PageKey { lamp, face: 1, mip: 0, x: page % 4, y: page / 4 }).unwrap()).collect();
            let out = pool.frame(&fine);
            evictions += out.evicted.len();
            assert!(out.evicted.iter().all(|word| !pinned.contains(word)));
        }
        assert!(evictions > 0 && pinned.iter().all(|&word| pool.held(word).is_some()));
        let crowded = 3 * FACES + MOST_DRAWS_A_FRAME as u32 + 1;
        assert_eq!(PagePool::new(layout, crowded).pin().len(), 3 * FACES as usize, "when not every owner fits: whole owners, and a frame's draws stay free");
    }

    #[test]
    fn a_requested_page_brings_its_faces_floor_page_and_the_floor_is_drawn_first() {
        let layout = layout(COARSEST_FLOORS);
        let fine = word(&layout, 0, 0, 0);
        let first = PagePool::new(layout.clone(), 8).frame(&[fine, fine]);
        assert_eq!(first.draws.iter().map(|draw| draw.key.mip).collect::<Vec<_>>(), [6, 0]);
        assert_eq!(PagePool::new(layout, 8).frame(&[fine | OPTIONAL_WORD]).draws.len(), 1, "a blend band page brings no floor");
    }

    #[test]
    fn a_small_lamps_floor_page_goes_before_a_large_lamps_finer_pages() {
        let layout = layout(COARSEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 8);
        let big_mid = word(&layout, 0, 5, 0);
        let small_floor = word(&layout, 1, 2, 0);
        let first = pool.frame(&[big_mid, small_floor]);
        assert_eq!(first.draws.iter().map(|draw| (draw.key.lamp, draw.key.mip)).collect::<Vec<_>>(), [(0, 6), (1, 2), (0, 5)]);
    }

    #[test]
    fn a_late_casters_lamp_redraws_its_resident_pages_in_place_first_with_no_table_write() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 8);
        let [a, b] = [0, 1].map(|x| word(&layout, 1, 0, x));
        let coarse = word(&layout, 1, 2, 0);
        let other = word(&layout, 0, 0, 0);
        pool.frame(&[a, coarse, other]);
        let slot_of = |word: u32| pool.held(word).unwrap().0;
        let slots = [slot_of(coarse), slot_of(a)];
        pool.redraw_where(|key| key.lamp == 1);
        let next = pool.frame(&[a, b]);
        assert_eq!(next.draws.iter().map(|draw| draw.slot).collect::<Vec<_>>()[1..], slots);
        assert_eq!(next.draws.len(), 3);
        assert_eq!(next.changes.len(), 1, "only b's new slot");
        assert!(pool.frame(&[a, b]).draws.is_empty());
    }

    #[test]
    fn a_stale_pages_slot_given_away_in_the_same_list_gets_no_redraw() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a]);
        pool.frame(&[b]);
        pool.redraw_where(|key| key.lamp == 1);
        let next = pool.frame(&[b, c]);
        assert_eq!(next.evicted, [a]);
        let drawn: Vec<u32> = next.draws.iter().map(|draw| layout.word(draw.key).unwrap()).collect();
        assert_eq!(drawn, [c, b], "a's redraw would land under c");
    }

    #[test]
    fn every_table_word_names_its_nearest_resident_page_and_the_changes_alone_carry_it() {
        let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(300.0), Some(40.0), Some(120.0)], 0).unwrap());
        let (start, words) = (layout.table_start, layout.table_end - layout.table_start);
        let mut seed = 0x9e37_79b9_u32;
        let mut random = move |below: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % below
        };
        let fnv = |digest: u64, value: u32| (digest ^ u64::from(value)).wrapping_mul(0x0100_0000_01b3);
        let page = |draw: &PageDraw| [draw.slot, layout.word(draw.key).unwrap()];
        for (slots, expected) in [(12, 0xf963_4637_ed0f_81b4), (40, 0xd22d_657d_b063_8862), (300, 0xad95_c115_774d_21c5)] {
            let mut pool = PagePool::new(layout.clone(), slots);
            let pins = pool.pin();
            assert_eq!(pins.is_empty(), slots < 3 * FACES, "pinned only when every owner fits");
            let mut digest = pins.iter().flat_map(page).fold(0xcbf2_9ce4_8422_2325_u64, fnv);
            let mut gpu = pool.table().to_vec();
            let mut evictions = 0;
            for frame in 0..60 {
                let mut asked: Vec<u32> = (0..random(30)).map(|_| start + random(words)).collect();
                asked.extend((0..random(6)).map(|_| (start + random(words)) | OPTIONAL_WORD));
                if frame % 7 == 0 {
                    pool.redraw_where(|key| key.lamp == frame % 3);
                }
                let out = pool.frame(&asked);
                let changes = out.changes.iter().flat_map(|&(word, value)| [word, value]);
                digest = out.draws.iter().flat_map(page).chain(out.evicted.iter().copied()).chain(changes).chain([out.fresh, out.given]).chain(pool.read.iter().map(|&(word, _)| word)).fold(digest, fnv);
                evictions += out.evicted.len();
                for (word, value) in out.changes {
                    gpu[(word - start) as usize] = value;
                }
                assert_eq!(gpu, pool.table(), "{slots} slots, frame {frame}");
                assert_eq!(pool.table(), walked_table(&pool), "{slots} slots, frame {frame}");
            }
            assert!(evictions > 50, "{slots} slots: {evictions} evictions");
            assert_eq!(digest, expected, "{slots} slots: the draws, evictions, table changes or reads changed");
        }
    }

    fn scanned_victims(pool: &PagePool, most: usize) -> Vec<(u32, Option<u64>)> {
        let mut held: Vec<_> = (0u32..)
            .zip(&pool.slots)
            .skip(pool.pinned as usize)
            .filter_map(|(slot, held)| {
                let held = (*held)?;
                let unread = held.last_used < pool.frame;
                (unread || held.optional).then_some((!unread, held.floor, held.last_used, slot))
            })
            .collect();
        held.sort_unstable_by_key(|&order| Reverse(order));
        held.split_off(held.len().saturating_sub(most)).into_iter().map(|(read, _, last_used, slot)| (slot, (!read).then_some(last_used))).collect()
    }

    #[test]
    fn the_victims_filed_by_list_come_in_the_order_a_scan_of_every_slot_gives() {
        let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(300.0), Some(40.0), Some(120.0)], 1).unwrap());
        let (start, words, owner) = (layout.table_start, layout.table_end - layout.table_start, layout.square_owner(0));
        let mut seed = 0x2545_f491_u32;
        let mut random = move |below: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % below
        };
        for slots in [12, 40, 300] {
            let mut pool = PagePool::new(layout.clone(), slots);
            pool.pin();
            for frame in 0..200 {
                let mut asked: Vec<u32> = (0..random(40)).map(|_| start + random(words)).collect();
                asked.extend((0..random(8)).map(|_| (start + random(words)) | OPTIONAL_WORD));
                if frame % 13 == 0 {
                    pool.move_square(owner, SquareMove::Shifted(IVec2::new(random(3) as i32 - 1, random(3) as i32 - 1)));
                }
                pool.frame(&asked);
                for most in [1, 5, 40, slots as usize] {
                    assert_eq!(pool.victims(most), scanned_victims(&pool, most), "{slots} slots, frame {frame}, the {most} first");
                }
            }
            assert!(pool.reads.len() <= 3 * slots as usize + MOST_DRAWS_A_FRAME, "{slots} slots: {} filed reads", pool.reads.len());
        }
    }

    #[test]
    fn a_frames_evictions_and_gives_go_up_as_one_list_with_each_word_once() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 2);
        let (coarse, mid, fine) = (word(&layout, 1, 2, 0), word(&layout, 1, 1, 0), word(&layout, 1, 0, 0));
        pool.frame(&[coarse]);
        pool.frame(&[fine]);
        let out = pool.frame(&[mid]);
        assert_eq!(out.evicted, [fine]);
        assert!(out.changes.windows(2).all(|pair| pair[0].0 < pair[1].0), "each word once");
        assert_eq!(out.changes.len(), 5, "mid and the four pages under it, the evicted one among them");
        assert!(out.changes.iter().all(|&(_, value)| value == table_word(out.draws[0].slot, 1)));
    }

    #[test]
    fn a_page_asked_for_without_a_slot_is_read_through_its_nearest_resident_coarser_page() {
        let layout = layout(FINEST_FLOORS);
        let pages = layout.lamps[0].unwrap();
        let coarse = layout.word(PageKey { lamp: 0, face: 1, mip: pages.levels - 1, x: 0, y: 0 }).unwrap();
        let fine = layout.word(PageKey { lamp: 0, face: 1, mip: 0, x: 3, y: 2 }).unwrap();
        let mut pool = PagePool::new(layout, 1);
        pool.frame(&[coarse]);
        pool.frame(&[coarse, fine]);
        assert_eq!(pool.held(fine), None);
        assert_eq!(pool.held(coarse).map(|(_, read)| read), Some(true));
    }

    #[test]
    fn a_blend_band_page_takes_a_free_slot_or_one_long_unread_never_a_page_just_read() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        assert_eq!(pool.frame(&[a, b | OPTIONAL_WORD]).draws.len(), 2, "free slots take band pages");
        let waits = pool.frame(&[a, c | OPTIONAL_WORD]);
        assert!(waits.draws.is_empty(), "b was read one list ago");
        for _ in 0..OPTIONAL_GRACE {
            pool.frame(&[a]);
        }
        assert_eq!(pool.frame(&[a, c | OPTIONAL_WORD]).evicted, [b]);
    }

    #[test]
    fn a_page_a_pixel_reads_takes_the_slot_of_a_page_read_only_for_a_blend_band() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a, b | OPTIONAL_WORD]);
        let next = pool.frame(&[a, c, b | OPTIONAL_WORD]);
        assert_eq!(next.evicted, [b]);
        assert_eq!(next.draws.len(), 1);
    }

    #[test]
    fn a_page_asked_both_ways_is_required() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 2);
        let [a, b, c] = [0, 1, 2].map(|x| word(&layout, 1, 0, x));
        pool.frame(&[a, b, b | OPTIONAL_WORD]);
        assert!(pool.frame(&[a, b, c]).draws.is_empty(), "b was read as required, so c waits");
    }

    #[test]
    fn the_top_lamps_are_the_ones_asking_for_the_most_pages() {
        let layout = layout(FINEST_FLOORS);
        let mut requested: Vec<u32> = (0..5).map(|x| word(&layout, 0, 0, x)).collect();
        requested.push(word(&layout, 1, 0, 0));
        let top = top_lamps(requested.iter().filter_map(|&word| layout.key(word)), |lamp| [600.0, 40.0][lamp as usize]);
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
    fn a_new_squares_floor_pages_are_all_given_slots_in_the_frame_it_is_placed_before_any_other_page() {
        let layout = Arc::new(PageLayout::new(0..u32::MAX, 0, &[Some(40.0)], SUN_SQUARES).unwrap());
        let lamp = layout.word(PageKey { lamp: 0, face: 0, mip: 0, x: 0, y: 0 }).unwrap();
        let mut marks: Vec<u32> = (0..SUN_SQUARES).flat_map(|at| floor_words(&layout, layout.square_owner(at))).collect();
        let floors = marks.len();
        assert!(floors > MOST_DRAWS_A_FRAME);
        marks.push(lamp);
        let mut pool = PagePool::new(layout, 1024);
        assert_eq!(pool.frame(&marks).given as usize, floors, "past the draw budget");
        assert!(pool.held(lamp).is_none(), "a lamp's page waits for the next list");
    }

    #[test]
    fn stale_redraws_leave_fresh_pages_half_the_draws() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 4096);
        let resident: Vec<u32> = (0..MOST_DRAWS_A_FRAME as u16).map(|x| word(&layout, 0, 0, x)).collect();
        pool.frame(&resident);
        pool.redraw_where(|_| true);
        let fresh: Vec<u32> = (0..MOST_DRAWS_A_FRAME as u16).map(|x| word(&layout, 0, 0, 200 + x)).collect();
        let out = pool.frame(&fresh);
        assert_eq!((out.given as usize, out.draws.len()), (MOST_DRAWS_A_FRAME / 2, MOST_DRAWS_A_FRAME));
    }

    #[test]
    fn unknown_words_are_ignored() {
        let layout = layout(FINEST_FLOORS);
        let mut pool = PagePool::new(layout.clone(), 4);
        let out = pool.frame(&[layout.table_end, layout.table_end + 5, u32::MAX]);
        assert!(out.draws.is_empty() && out.changes.is_empty());
        assert_eq!(pool.resident(), 0);
    }
}
