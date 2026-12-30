use bevy::ecs::prelude::Component;
use p2_collision::StaticWorld;
use p2_math::Vector;
use p2_unreal::ObjectId;
use crate::play::PlayWorld;

const HIDDEN_SHARE: f32 = 0.35;
const GLIDE_SECONDS: f32 = 1.0;
const LEAST_RADIUS: f32 = 1.0;

#[derive(Component)]
pub(crate) struct Muffling {
    from: f32,
    to: Option<f32>,
    elapsed: f32,
    pub(super) reach: Option<f32>,
}

impl Muffling {
    pub(super) fn new() -> Self {
        Self { from: 0.0, to: None, elapsed: GLIDE_SECONDS, reach: None }
    }

    pub(super) fn heard_radius(&mut self, muffle: Option<f32>, radius: f32, seconds: f32) -> f32 {
        self.glide(muffle.map_or(radius, |zone| radius * zone * HIDDEN_SHARE), seconds)
    }

    fn now(&self) -> f32 {
        let to = self.to.unwrap_or(self.from);
        (self.from + (to - self.from) * (self.elapsed / GLIDE_SECONDS).min(1.0)).max(LEAST_RADIUS)
    }

    fn glide(&mut self, target: f32, seconds: f32) -> f32 {
        match self.to {
            None => {
                self.from = target;
                self.to = Some(target);
            }
            Some(to) if to != target => {
                self.from = self.now();
                self.to = Some(target);
                self.elapsed = 0.0;
            }
            Some(_) => {}
        }
        self.elapsed += seconds;
        self.now()
    }
}

impl PlayWorld {
    pub(super) fn muffle(&self, statics: &StaticWorld, listener: Vector, actor: Option<ObjectId>, sound: Vector) -> Option<f32> {
        let audio = &self.frame.audio;
        match actor.and_then(|actor| audio.muffling.binary_search_by_key(&actor, |&(id, _)| id).ok()) {
            Some(index) => audio.muffling[index].1,
            None if statics.fast_line_clear(listener, sound) => None,
            None => audio.zone_multipliers.get(usize::from(statics.zone(sound))).copied(),
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/sound/occlusion.rs"]
mod tests;
