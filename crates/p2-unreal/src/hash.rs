//! Every write of a colliding actor's `Location` or collision must go through [`Vm::relocate`].

use p2_collision::segment_cells;
use p2_math::Vector;
use rustc_hash::FxHashMap;

use crate::profiling::Work;
use crate::{LoaderRef, ObjectId, Vm};
use crate::classes;

mod radius;

const CELL: f32 = 256.0;
const MAX_SPREAD_CELLS: i64 = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Entry {
    pub actor: ObjectId,
    pub blocks: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    Cells([i32; 4]),
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Layer {
    Traced,
    StaticWorld,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Gather {
    All,
    Traced,
}

#[derive(Debug, Default)]
struct Grid {
    cells: FxHashMap<(i32, i32), Vec<ObjectId>>,
    always: Vec<ObjectId>,
}

impl Grid {
    fn add(&mut self, actor: ObjectId, place: Place) {
        match place {
            Place::Always => self.always.push(actor),
            Place::Cells(range) => {
                for c in place_cells(range) {
                    self.cells.entry(c).or_default().push(actor);
                }
            }
        }
    }

    fn take(&mut self, actor: ObjectId, place: Place) {
        match place {
            Place::Always => self.always.retain(|&a| a != actor),
            Place::Cells(range) => {
                for c in place_cells(range) {
                    if let Some(list) = self.cells.get_mut(&c)
                        && let Some(i) = list.iter().position(|&a| a == actor)
                    {
                        list.swap_remove(i);
                    }
                }
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct CollisionHash {
    radius: radius::RadiusOrder,
    unlinked: Vec<ObjectId>,
    traced: Grid,
    static_world: Grid,
    placed: FxHashMap<ObjectId, (Layer, Place)>,
    stamps: Vec<u32>,
    stamp: u32,
    spare: Vec<Vec<Entry>>,
    pub(crate) spare_actors: Vec<Vec<ObjectId>>,
    pub(crate) built: bool,
}

fn cell(v: f32) -> i32 {
    (v / CELL).floor() as i32
}

fn place_of(location: Vector, radius: f32) -> Place {
    if radius <= CELL {
        let (x, y) = (cell(location[0]), cell(location[1]));
        return Place::Cells([x, x, y, y]);
    }
    let (x0, x1) = (cell(location[0] - radius), cell(location[0] + radius));
    let (y0, y1) = (cell(location[1] - radius), cell(location[1] + radius));
    if (i64::from(x1) - i64::from(x0) + 1) * (i64::from(y1) - i64::from(y0) + 1) > MAX_SPREAD_CELLS {
        return Place::Always;
    }
    Place::Cells([x0, x1, y0, y1])
}

fn place_cells([x0, x1, y0, y1]: [i32; 4]) -> impl Iterator<Item = (i32, i32)> {
    (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
}

impl CollisionHash {
    fn grid(&mut self, layer: Layer) -> &mut Grid {
        match layer {
            Layer::Traced => &mut self.traced,
            Layer::StaticWorld => &mut self.static_world,
        }
    }

    fn insert(&mut self, actor: ObjectId, location: Vector, radius: f32, layer: Layer) -> bool {
        let place = place_of(location, radius);
        if self.placed.get(&actor) == Some(&(layer, place)) {
            return false;
        }
        self.remove(actor);
        self.grid(layer).add(actor, place);
        self.placed.insert(actor, (layer, place));
        true
    }

    pub(crate) fn remove(&mut self, actor: ObjectId) {
        let Some((layer, place)) = self.placed.remove(&actor) else { return };
        self.grid(layer).take(actor, place);
    }

    fn gather(&mut self, keys: impl Iterator<Item = (i32, i32)>, gather: Gather) -> Vec<Entry> {
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.stamps.fill(0);
            self.stamp = 1;
        }
        let mut found = self.spare.pop().unwrap_or_default();
        let (traced, stamps, stamp) = (&self.traced, &mut self.stamps, self.stamp);
        let world = (gather == Gather::All).then_some(&self.static_world);
        let cells = keys.flat_map(|c| traced.cells.get(&c).into_iter().chain(world.and_then(|w| w.cells.get(&c)))).flatten();
        for &actor in cells.chain(&traced.always).chain(world.into_iter().flat_map(|w| &w.always)) {
            let i = actor.0 as usize;
            if stamps.len() <= i {
                stamps.resize(i + 1, 0);
            }
            if stamps[i] != stamp {
                stamps[i] = stamp;
                found.push(Entry { actor, blocks: false });
            }
        }
        found
    }

    pub(crate) fn near(&mut self, min: [f32; 2], max: [f32; 2], gather: Gather) -> Vec<Entry> {
        let (x0, x1) = (cell(min[0] - CELL), cell(max[0] + CELL));
        let (y0, y1) = (cell(min[1] - CELL), cell(max[1] + CELL));
        let cells = (i64::from(x1) - i64::from(x0) + 1).saturating_mul(i64::from(y1) - i64::from(y0) + 1);
        if cells > self.placed.len() as i64 {
            let overlaps = |&(layer, place): &(Layer, Place)| {
                (gather == Gather::All || layer == Layer::Traced)
                    && match place {
                        Place::Always => true,
                        Place::Cells([a0, a1, b0, b1]) => a0 <= x1 && x0 <= a1 && b0 <= y1 && y0 <= b1,
                    }
            };
            let mut found = self.spare.pop().unwrap_or_default();
            found.extend(self.placed.iter().filter(|(_, place)| overlaps(place)).map(|(&actor, _)| Entry { actor, blocks: false }));
            return found;
        }
        self.gather(place_cells([x0, x1, y0, y1]), gather)
    }

    pub(crate) fn near_segment(&mut self, a: [f32; 2], b: [f32; 2], pad: f32) -> Vec<Entry> {
        self.gather(segment_cells(a, b, pad + CELL, CELL), Gather::Traced)
    }
}

impl<L: LoaderRef> Vm<L> {
    fn hash_read(&self, actor: ObjectId) -> Option<(ObjectId, Vector, Option<f32>, Layer)> {
        if self.store.is_deleted(actor) || !self.store.read_or(actor, classes::Actor::bCollideActors, false) || self.hash.unlinked.contains(&actor) {
            return None;
        }
        let world = self.world.cached(actor, crate::world::cached::LINE) && self.world.cached(actor, crate::world::cached::BOX);
        let layer = if world { Layer::StaticWorld } else { Layer::Traced };
        if let Some((min, max)) = self.ragdoll_box(actor) {
            let half = (max.x - min.x).max(max.y - min.y) * 0.5;
            return Some((actor, (min + max) * 0.5, Some(half), layer));
        }
        let reach = if world { Some(self.store.read_or(actor, classes::Actor::CollisionRadius, 0.0)) } else { self.placed_reach(actor) };
        Some((actor, self.store.vector(actor, classes::Actor::Location), reach, layer))
    }

    pub(crate) fn collision_hash(&mut self) -> &mut CollisionHash {
        if !self.hash.built {
            let phase = self.profile_start();
            let mut hash = CollisionHash { radius: std::mem::take(&mut self.hash.radius), ..CollisionHash::default() };
            let read: Vec<_> = self.actors().map(|actor| self.hash_read(actor)).collect();
            self.count_n(Work::HashActor, read.len());
            for (actor, location, reach, layer) in read.into_iter().flatten() {
                self.count(Work::HashEntry);
                let radius = reach.unwrap_or_else(|| self.collision_reach(actor));
                hash.insert(actor, location, radius, layer);
            }
            hash.unlinked = std::mem::take(&mut self.hash.unlinked);
            hash.built = true;
            self.hash = hash;
            self.profile_phase("collision hash", phase);
        }
        &mut self.hash
    }

    pub fn collision_hash_census(&self) -> (usize, usize, usize) {
        let hash = &self.hash;
        let stale = hash.placed.keys().filter(|&&actor| self.store.is_deleted(actor) || !self.store.read_or(actor, classes::Actor::bCollideActors, false)).count();
        (hash.placed.len(), hash.traced.always.len() + hash.static_world.always.len(), stale)
    }

    // Retail unlinks around placement, including the script calls it makes.
    pub(crate) fn while_unlinked<T>(&mut self, actor: ObjectId, place: impl FnOnce(&mut Self) -> T) -> T {
        if !self.store.read_or(actor, classes::Actor::bCollideActors, false) {
            let result = place(self);
            if self.store.read_or(actor, classes::Actor::bCollideActors, false) {
                self.relocate(actor);
            }
            return result;
        }
        self.hash.remove(actor);
        self.hash.unlinked.push(actor);
        let result = place(self);
        self.hash.unlinked.pop();
        self.relocate(actor);
        result
    }

    pub(crate) fn relocate(&mut self, actor: ObjectId) {
        self.hash.radius.relink(actor);
        self.update_hash_entry(actor);
    }

    /// Unlike [`Vm::relocate`] it keeps the actor's place in radius queries.
    pub(crate) fn update_hash_entry(&mut self, actor: ObjectId) {
        if !self.hash.built {
            return;
        }
        self.count(Work::HashActor);
        let fixed = self.store.read_or(actor, classes::Actor::bStatic, false);
        // Script can change a fixed actor of the level that is swapped out.
        if fixed && !self.store.actor_ids.contains(&actor) {
            self.hash.remove(actor);
            return;
        }
        match self.hash_read(actor) {
            None => self.hash.remove(actor),
            Some((_, location, reach, layer)) => {
                // The loose bound of a moving actor could give a fixed one more cells than a full build does.
                let radius = reach.unwrap_or_else(|| if fixed { self.collision_reach(actor) } else { self.moved_reach(actor) });
                if self.hash.insert(actor, location, radius, layer) {
                    self.count(Work::HashEntry);
                }
            }
        }
    }

    pub(crate) fn colliders_along(&mut self, a: [f32; 2], b: [f32; 2], radius: f32) -> Vec<Entry> {
        let mut found = self.collision_hash().near_segment(a, b, radius);
        found.sort_unstable_by_key(|e| e.actor);
        found
    }

    pub(crate) fn colliders_near(&mut self, min: [f32; 2], max: [f32; 2], radius: f32) -> Vec<Entry> {
        self.entries_near(min, max, radius, Gather::All)
    }

    pub(crate) fn entries_near(&mut self, min: [f32; 2], max: [f32; 2], radius: f32, gather: Gather) -> Vec<Entry> {
        let (min, max) = ([min[0] - radius, min[1] - radius], [max[0] + radius, max[1] + radius]);
        let found = self.collision_hash().near(min, max, gather);
        self.current_entries(found)
    }

    pub(crate) fn give_entries(&mut self, mut entries: Vec<Entry>) {
        entries.clear();
        self.hash.spare.push(entries);
    }

    fn current_entries(&self, mut found: Vec<Entry>) -> Vec<Entry> {
        use crate::world::cached;
        for entry in &mut found {
            let blocks = |flag: crate::native::Field<bool>, shape: u8| self.store.read_or(entry.actor, flag, false) && !self.world.cached(entry.actor, shape);
            entry.blocks = blocks(classes::Actor::bBlockZeroExtentTraces, cached::LINE) || blocks(classes::Actor::bBlockNonZeroExtentTraces, cached::BOX);
        }
        found.sort_unstable_by_key(|e| e.actor);
        found
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/hash.rs"]
mod tests;
