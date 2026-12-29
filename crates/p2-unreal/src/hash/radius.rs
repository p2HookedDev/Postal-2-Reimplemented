//! Radius queries prepend hits while walking X, Y, Z in ascending order.
//! Each cell links newest first. Sorting on the first shared cell and link
//! age recovers the returned list without building a second spatial grid.

use std::cmp::Reverse;

use super::{CELL, Gather};
use crate::{LoaderRef, ObjectId, ObjectStore, Vm, classes};
use p2_math::Vector;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Hit {
    cell: Reverse<[u16; 3]>,
    link: u64,
    actor: ObjectId,
}

#[derive(Clone, Copy, Debug, Default)]
struct Link {
    order: u64,
    cells: Option<[[u16; 3]; 2]>,
}

const LINKS_PER_PAGE: usize = 32;
type Page = [Link; LINKS_PER_PAGE];

#[derive(Debug, Default)]
pub(super) struct RadiusOrder {
    pages: Vec<Option<Box<Page>>>,
    next: u64,
    hits: Vec<Hit>,
}

impl RadiusOrder {
    fn link(&mut self, actor: ObjectId) -> &mut Link {
        let i = actor.0 as usize;
        let page = i / LINKS_PER_PAGE;
        if self.pages.len() <= page {
            self.pages.resize_with(page + 1, || None);
        }
        let links = self.pages[page].get_or_insert_with(Box::default);
        &mut links[i % LINKS_PER_PAGE]
    }

    // A move can change the link order even within the same cell.
    pub(super) fn relink(&mut self, actor: ObjectId) {
        self.next += 1;
        *self.link(actor) = Link { order: self.next, cells: None };
    }
}

fn indices(point: Vector) -> [u16; 3] {
    [0, 1, 2].map(|i| ((point[i] + 262_144.0) / CELL).round().clamp(0.0, 16_383.0) as u16)
}

impl<L: LoaderRef> Vm<L> {
    fn radius_bounds(&mut self, actor: ObjectId, at: Vector) -> (Vector, Vector) {
        if let Some(bounds) = self.ragdoll_box(actor) {
            return bounds;
        }
        if self.store.is_a(actor, self.script.lookups.class_names.fluid_surface_info) {
            return self.fluid_bounds(actor).into();
        }
        if let Some((min, max)) = self.placed_bounds(actor)
            && min.x <= max.x
        {
            return (min, max);
        }
        let (r, h) = self.store.collision_size(actor);
        let extent = Vector::new(r + 1.0, r + 1.0, h + 1.0);
        (at - extent, at + extent)
    }

    // Iterator bodies and damage callbacks can start another query before this one finishes.
    pub(crate) fn radius_actors<T>(&mut self, centre: Vector, radius: f32, mut select: impl FnMut(&ObjectStore, ObjectId) -> Option<T>) -> Vec<T> {
        let delta = Vector::new(radius, radius, radius);
        let (lo, hi) = (indices(centre - delta), indices(centre + delta));
        if lo > hi {
            return Vec::new();
        }
        let r = radius.abs();
        let near = self.collision_hash().near([centre.x - r, centre.y - r], [centre.x + r, centre.y + r], Gather::All);
        self.hash.radius.hits.clear();
        for entry in &near {
            let actor = entry.actor;
            if self.store.is_deleted(actor) || !self.store.read_or(actor, classes::Actor::bCollideActors, false) {
                continue;
            }
            let at = self.store.vector(actor, classes::Actor::Location);
            if (at - centre).size_squared() < radius * radius {
                let link = *self.hash.radius.link(actor);
                let [first, last] = link.cells.unwrap_or_else(|| {
                    let (min, max) = self.radius_bounds(actor, at);
                    let cells = [indices(min), indices(max)];
                    self.hash.radius.link(actor).cells = Some(cells);
                    cells
                });
                if (0..3).any(|i| first[i] > hi[i] || last[i] < lo[i]) {
                    continue;
                }
                let cell = Reverse([0, 1, 2].map(|i| first[i].max(lo[i])));
                self.hash.radius.hits.push(Hit { cell, link: link.order, actor });
            }
        }
        self.give_entries(near);
        let hits = &mut self.hash.radius.hits;
        hits.sort_unstable();
        let mut items = Vec::with_capacity(hits.len());
        items.extend(hits.iter().filter_map(|hit| select(&self.store, hit.actor)));
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_links_keep_insertion_order_without_reserving_every_gap() {
        let mut order = RadiusOrder::default();
        for i in 1..=25 {
            order.relink(ObjectId(i * 257));
        }
        let pages = order.pages.iter().flatten().count();
        let bytes = order.pages.capacity() * size_of::<Option<Box<Page>>>() + pages * size_of::<Page>();
        for i in 1..=25 {
            assert_eq!(order.link(ObjectId(i * 257)).order, u64::from(i));
        }
        assert!(bytes < 32 * 1024, "sparse links reserve {bytes} bytes");
    }

    #[test]
    fn hash_indices_round_half_up_and_clamp_at_world_edges() {
        assert_eq!(indices(Vector::new(-128.0, 127.0, 128.0)), [1024, 1024, 1025]);
        assert_eq!(indices(Vector::new(-129.0, -300_000.0, 5_000_000.0)), [1023, 0, 16_383]);
    }
}
