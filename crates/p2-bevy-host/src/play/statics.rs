use std::sync::Arc;

use bevy::ecs::prelude::Resource;

#[derive(Resource)]
pub(crate) struct LevelStatics {
    world: Arc<p2_collision::StaticWorld>,
    floors: Vec<Arc<p2_collision::MeshCollision>>,
    floor_set: p2_collision::MeshSet,
}

impl LevelStatics {
    pub(crate) fn new(world: Arc<p2_collision::StaticWorld>, floors: Vec<Arc<p2_collision::MeshCollision>>) -> Self {
        Self { world, floor_set: p2_collision::MeshSet::new(&floors), floors }
    }

    pub(crate) fn world(&self) -> &Arc<p2_collision::StaticWorld> {
        &self.world
    }

    pub(crate) fn ground(&self, start: p2_math::Vector, end: p2_math::Vector) -> Option<p2_collision::Hit> {
        let level = self.world.level(start, end, p2_math::Vector::ZERO).map(|(_, hit, _)| hit);
        let floor = self.floor_set.line_check_at(&self.floors, start, end).map(|(hit, ..)| hit);
        level.into_iter().chain(floor).min_by(|a, b| a.time.total_cmp(&b.time))
    }
}
