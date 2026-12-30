use super::*;
use p2_collision::{LineOverlay, LineShape, LineSource};
use p2_unreal::{LineBlocking, classes};

impl LevelLineReads {
    pub(super) fn read(&mut self, vm: &mut Vm<Arc<Loader>>, new: &[ObjectId], watched: &[ObjectId], frame: &mut ParticleFrame) {
        let rebuilt = self.world.as_ref().is_none_or(|world| !Arc::ptr_eq(world, vm.static_world()));
        let mut written = std::mem::take(&mut self.written);
        if rebuilt {
            self.world = Some(Arc::clone(vm.static_world()));
            self.off.clear();
            self.shapes.clear();
            self.blockers.clear();
            self.movers = None;
            self.sources.clear();
            written.clear();
            written.extend(vm.actors());
        } else {
            written.extend_from_slice(new);
        }
        if self.movers.is_none() && watched.iter().any(|&actor| {
            vm.store.is_a(actor, Kind::Emitter) && !vm.store.is_deleted(actor) && p2_unreal::ESoundOcclusion::of(vm, Some(actor)).checks_world_line()
        }) {
            self.movers = Some(FxHashMap::default());
            if !rebuilt {
                written.extend(vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::Mover)));
            }
        }
        let mut changed = rebuilt;
        for &actor in &written {
            changed |= self.read_actor(vm, actor);
        }
        written.clear();
        self.written = written;
        let before = self.shapes.len() + self.blockers.len();
        self.shapes.retain(|&owner, _| !vm.store.is_deleted(ObjectId(owner)));
        self.blockers.retain(|&owner, _| !vm.store.is_deleted(ObjectId(owner)));
        changed |= self.shapes.len() + self.blockers.len() != before;
        if let Some(movers) = &mut self.movers {
            let count = movers.len();
            movers.retain(|&owner, _| !vm.store.is_deleted(ObjectId(owner)));
            changed |= movers.len() != count;
        }
        let sources: FxHashMap<u32, LineSource> = watched
            .iter()
            .filter(|&&emitter| vm.store.is_a(emitter, Kind::Emitter) && !vm.store.is_deleted(emitter))
            .map(|&emitter| (emitter.0, self.source(vm, emitter)))
            .filter(|(_, source)| *source != LineSource::default())
            .collect();
        if sources != self.sources {
            self.sources = sources;
            changed = true;
        }
        if changed {
            let movers = self.movers.iter().flat_map(|shapes| shapes.values()).cloned().collect();
            let lines = LineOverlay::new(self.off.clone(), self.shapes.values().cloned().collect(), self.sources.clone());
            frame.level_lines = Some(Arc::new(lines.with_movers(movers)));
        }
    }

    fn read_actor(&mut self, vm: &mut Vm<Arc<Loader>>, actor: ObjectId) -> bool {
        let blocking = vm.level_line_blocking(actor);
        let cached = vm.static_line_cached(actor);
        let owner = actor.0;
        let stops = blocking == LineBlocking::Stops;
        let edited = cached && stops && vm.static_world().cylinder_owned_by(owner).is_some_and(|cylinder| {
            (cylinder.radius, cylinder.height) != vm.store.collision_size(actor) || cylinder.location != vm.store.location(actor)
        });
        let hide_cached = vm.static_shape_replaced(actor) || (cached && !stops) || edited;
        let mut changed = if hide_cached { self.off.insert(owner) } else { self.off.remove(&owner) };
        if let Some(movers) = &mut self.movers {
            let mover = (blocking == LineBlocking::Mover).then(|| vm.line_shape(actor)).flatten();
            changed |= keep_shape(movers, owner, mover);
        }
        let shape = (stops && (!cached || edited)).then(|| vm.line_shape(actor)).flatten();
        changed |= keep_shape(&mut self.shapes, owner, shape);
        let blocker = (blocking == LineBlocking::ByClass).then(|| vm.line_shape(actor)).flatten();
        changed | keep_shape(&mut self.blockers, owner, blocker)
    }

    fn source(&self, vm: &Vm<Arc<Loader>>, emitter: ObjectId) -> LineSource {
        let hittable = |owner: ObjectId| Some(owner) == vm.level() || vm.store.is_a(owner, Kind::TerrainInfo) || vm.store.is_a(owner, Kind::Mover) || vm.store.read_or(owner, classes::Actor::bWorldGeometry, false);
        LineSource {
            owners: vm.owner_chain(emitter).filter(|&owner| hittable(owner)).map(|owner| owner.0).collect(),
            shapes: self.blockers.iter().filter(|&(&volume, _)| vm.class_blocks(ObjectId(volume), emitter)).map(|(_, shape)| shape.clone()).collect(),
            level_only: vm.store.read_or(emitter, classes::Actor::bOnlyAffectPawns, false),
        }
    }
}

fn keep_shape(shapes: &mut FxHashMap<u32, LineShape>, owner: u32, shape: Option<LineShape>) -> bool {
    match shape {
        Some(shape) => shapes.insert(owner, shape.clone()).is_none_or(|old| old != shape),
        None => shapes.remove(&owner).is_some(),
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/vm_thread/level_lines.rs"]
mod tests;
