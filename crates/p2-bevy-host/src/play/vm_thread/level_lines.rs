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
            self.sources.clear();
            written.clear();
            written.extend(vm.actors());
        } else {
            written.extend_from_slice(new);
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
            frame.level_lines = Some(Arc::new(LineOverlay::new(self.off.clone(), self.shapes.values().cloned().collect(), self.sources.clone())));
        }
    }

    fn read_actor(&mut self, vm: &mut Vm<Arc<Loader>>, actor: ObjectId) -> bool {
        let blocking = vm.particle_line_blocking(actor);
        let cached = vm.static_line_cached(actor);
        let owner = actor.0;
        let mut changed = if cached && blocking != LineBlocking::Stops { self.off.insert(owner) } else { self.off.remove(&owner) };
        let shape = (!cached && blocking == LineBlocking::Stops).then(|| vm.line_shape(actor)).flatten();
        changed |= keep_shape(&mut self.shapes, owner, shape);
        let blocker = (blocking == LineBlocking::ByClass).then(|| vm.line_shape(actor)).flatten();
        changed | keep_shape(&mut self.blockers, owner, blocker)
    }

    /// Retail's particle line skips the emitter and its owners and drops their hits, the level's and a terrain's too.
    fn source(&self, vm: &Vm<Arc<Loader>>, emitter: ObjectId) -> LineSource {
        let hittable = |owner: ObjectId| Some(owner) == vm.level() || vm.store.is_a(owner, Kind::TerrainInfo) || vm.store.read_or(owner, classes::Actor::bWorldGeometry, false);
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
mod tests {
    use super::*;
    use p2_test_package::{PackageBuilder, PropertyType};
    use p2_unreal::Value;

    #[test]
    fn the_overlay_is_sent_when_live_world_geometry_changes() {
        let mut package = PackageBuilder::new("Lines");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let class = package.class("Actor", None);
        package.property(class, "Location", PropertyType::Struct(vector), 0);
        for name in ["CollisionRadius", "CollisionHeight"] {
            package.property(class, name, PropertyType::Float, 0);
        }
        for name in ["bCollideActors", "bBlockZeroExtentTraces", "bWorldGeometry"] {
            package.property(class, name, PropertyType::Bool, 0);
        }
        let dir = package.write_to_temp("level-lines").expect("the package is written");
        let mut loader = Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
        loader.load("Lines").expect("the package loads");
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Lines", "Actor").expect("the class is found");
        let mut reads = LevelLineReads::default();
        let mut read = |vm: &mut Vm<Arc<Loader>>, new: &[ObjectId]| {
            let mut frame = ParticleFrame::default();
            reads.read(vm, new, &[], &mut frame);
            frame.level_lines
        };
        assert!(read(&mut vm, &[]).is_some());
        let bucket = vm.new_object(class, None);
        for flag in [classes::Actor::bCollideActors, classes::Actor::bBlockZeroExtentTraces, classes::Actor::bWorldGeometry] {
            vm.store.set(bucket, flag, Value::Bool(true));
        }
        vm.store.set(bucket, classes::Actor::CollisionRadius, Value::Float(10.0));
        vm.store.set(bucket, classes::Actor::CollisionHeight, Value::Float(10.0));
        let world = Arc::clone(vm.static_world());
        let (from, to) = (Vector::new(0.0, 0.0, 100.0), Vector::new(0.0, 0.0, -100.0));
        let lines = read(&mut vm, &[bucket]).expect("the bucket is world geometry the static world does not hold");
        assert!(world.line_now(from, to, &lines, None).is_some());
        assert!(read(&mut vm, &[]).is_none());
        vm.store.set(bucket, classes::Actor::bCollideActors, Value::Bool(false));
        let lines = read(&mut vm, &[bucket]).expect("the bucket stopped blocking");
        assert!(world.line_now(from, to, &lines, None).is_none());
    }
}
