use p2_math::Vector;
use crate::states::Event;
use crate::{Error, ObjectId, LoaderRef, Value, Vm};
use crate::classes;

mod encroach;
mod level;
mod lifecycle;
mod tick;
mod touch;

fn add_time(profile: &mut rustc_hash::FxHashMap<String, std::time::Duration>, name: &str, time: std::time::Duration) {
    match profile.get_mut(name) {
        Some(total) => *total += time,
        None => {
            profile.insert(name.to_owned(), time);
        }
    }
}

const SPAWN_EVENTS: [Event; 2] = [Event::PreBeginPlay, Event::BeginPlay];
const BEGUN_EVENTS: [Event; 2] = [Event::PostBeginPlay, Event::SetInitialState];
const MIN_TICK: f32 = 0.0005;
const MAX_TICK: f32 = 0.4;

#[derive(Debug, Default)]
pub(crate) struct SpawnExtras {
    pub(crate) skin: Option<ObjectId>,
    pub(crate) properties: Vec<(String, String)>,
}

#[derive(Debug, Default)]
pub(crate) struct DynamicActors {
    ids: Vec<ObjectId>,
    unsorted: Vec<ObjectId>,
    /// `Owner` and `Touching` are `const` in script (unverified), so only natives write them.
    linked_statics: Option<std::collections::BTreeSet<ObjectId>>,
    spare: Vec<ObjectId>,
    pending: level::PendingTicks,
}

impl DynamicActors {
    pub(crate) fn added(&mut self, actor: ObjectId) {
        self.unsorted.push(actor);
    }

    pub(crate) fn removed(&mut self, actor: ObjectId) {
        if let Ok(at) = self.ids.binary_search(&actor) {
            self.ids.remove(at);
        }
        self.unsorted.retain(|&a| a != actor);
        if let Some(list) = &mut self.linked_statics {
            list.remove(&actor);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.ids.clear();
        self.unsorted.clear();
        self.linked_statics = None;
    }

    pub(crate) fn forget_linked_statics(&mut self) {
        self.linked_statics = None;
    }

    fn walk(&mut self, is_static: impl Fn(ObjectId) -> bool) -> Vec<ObjectId> {
        self.sort_new(is_static);
        let mut list = std::mem::take(&mut self.spare);
        list.clone_from(&self.ids);
        list
    }

    fn sort_new(&mut self, is_static: impl Fn(ObjectId) -> bool) {
        for actor in self.unsorted.drain(..) {
            if is_static(actor) {
                continue;
            }
            if self.ids.last().is_none_or(|&last| last < actor) {
                self.ids.push(actor);
            } else if let Err(at) = self.ids.binary_search(&actor) {
                self.ids.insert(at, actor);
            }
        }
    }

    fn next_after(&self, after: Option<ObjectId>) -> Option<ObjectId> {
        let at = after.map_or(0, |after| self.ids.partition_point(|&id| id <= after));
        let linked = self.linked_statics.as_ref().and_then(|list| next_level_actor(list, after));
        self.ids.get(at).copied().into_iter().chain(linked).min()
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn mark_rendered(&mut self, actor: ObjectId) -> Result<(), Error> {
        let Some(level) = self.store.read_or(actor, classes::Actor::Level, None).or(self.level) else { return Ok(()) };
        let time = self.store.get(level, classes::LevelInfo::TimeSeconds).unwrap_or(Value::Float(0.0));
        // Script, senses and stasis read this directly. It changes neither geometry nor rest eligibility.
        self.store.set_unstamped(actor, classes::Actor::LastRenderTime, time);
        Ok(())
    }

    pub fn place_attachment(&mut self, actor: ObjectId, location: Vector, axes: [Vector; 3]) {
        if self.store.is_deleted(actor) || self.bone_attachment(actor).is_none() {
            return;
        }
        self.store.set_undrawn(actor, classes::Actor::Location, Value::Vector(location));
        self.store.set_undrawn(actor, classes::Actor::Rotation, Value::Rotator(crate::natives::orthogonal_rotation(axes[0], axes[1], axes[2])));
        self.volume_moved(actor);
        self.relocate(actor);
    }
}

pub(crate) fn cylinders_meet(here: Vector, there: Vector, radii: f32, heights: f32) -> bool {
    let (dx, dy, dz) = (here[0] - there[0], here[1] - there[1], here[2] - there[2]);
    dz * dz < heights * heights && dy * dy + dx * dx < radii * radii
}

#[expect(clippy::struct_excessive_bools, reason = "the actor flags retail's IsOverlapping reads, one field each")]
#[derive(Clone, Copy, Default)]
struct OverlapSide {
    brush: bool,
    encroacher: bool,
    only_affect_pawns: bool,
    pawn: bool,
    blocks_extent: bool,
}

/// Retail reads `bBlockNonZeroExtentTraces` here, not `bCollideActors`.
fn overlap_allowed(a: OverlapSide, b: OverlapSide) -> bool {
    !(a.brush && b.brush)
        && !(a.encroacher && b.encroacher)
        && (!a.only_affect_pawns || b.pawn)
        && (!b.only_affect_pawns || a.pawn)
        && a.blocks_extent
        && b.blocks_extent
}

fn encroachment_tested([collide_actors, block_actors, block_players, encroacher]: [bool; 4]) -> bool {
    collide_actors || block_actors || block_players || encroacher
}

fn next_level_actor(actors: &std::collections::BTreeSet<ObjectId>, after: Option<ObjectId>) -> Option<ObjectId> {
    match after {
        Some(after) => actors.range((std::ops::Bound::Excluded(after), std::ops::Bound::Unbounded)).next().copied(),
        None => actors.first().copied(),
    }
}

fn same_members(before: impl Iterator<Item = ObjectId> + Clone, now: &[ObjectId]) -> bool {
    before.clone().all(|old| now.contains(&old)) && now.iter().all(|&new| before.clone().any(|old| old == new))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encroachment {
    Checked,
    Ignored,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FarMove {
    Detach,
    KeepBase,
    AlreadyChecked,
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/actors.rs"]
mod tests;
