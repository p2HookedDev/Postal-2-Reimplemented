use bevy::ecs::prelude::Component;
use p2_collision::StaticWorld;
use p2_math::Vector;
use p2_unreal::{ESoundOcclusion, ObjectId, SoundPlace, classes};
use crate::play::PlayWorld;

const HIDDEN_SHARE: f32 = 0.35;
const GLIDE_SECONDS: f32 = 1.0;
const LEAST_RADIUS: f32 = 1.0;

#[derive(Component)]
pub(crate) struct Muffling {
    settled: f32,
    pub(super) to: Option<f32>,
    elapsed: f32,
    pub(super) reach: Option<f32>,
}

impl Muffling {
    pub(super) fn new() -> Self {
        Self { settled: 0.0, to: None, elapsed: GLIDE_SECONDS, reach: None }
    }

    pub(super) fn heard_radius(&mut self, muffle: Option<f32>, radius: f32, seconds: f32) -> f32 {
        self.glide(Self::target(muffle, radius), seconds)
    }

    pub(super) fn target(muffle: Option<f32>, radius: f32) -> f32 {
        muffle.map_or(radius, |zone| radius * zone * HIDDEN_SHARE)
    }

    fn glide(&mut self, target: f32, seconds: f32) -> f32 {
        if self.to.is_some_and(|previous| previous != target) {
            self.elapsed = 0.0;
        }
        self.to = Some(target);
        self.elapsed += seconds;
        // A reversal starts at the last settled radius, even halfway through a glide.
        if self.elapsed >= GLIDE_SECONDS {
            self.settled = target;
        }
        self.reference(target)
    }

    pub(super) fn reference(&self, radius: f32) -> f32 {
        let target = self.to.unwrap_or(radius);
        if self.elapsed >= GLIDE_SECONDS {
            target.max(LEAST_RADIUS)
        } else {
            (self.settled + (target - self.settled) * (self.elapsed / GLIDE_SECONDS)).max(LEAST_RADIUS)
        }
    }
}

impl PlayWorld {
    pub(super) fn muffle(&self, statics: &StaticWorld, listener: Vector, actor: Option<ObjectId>, place: SoundPlace, sound: Vector) -> Option<f32> {
        let audio = &self.frame.audio;
        let mut mode = ESoundOcclusion::Default;
        if let Some(actor) = actor {
            if place == SoundPlace::Fixed {
                mode = ESoundOcclusion::from_byte(self.natives.read(actor, classes::Actor::SoundOcclusion));
            } else if let Ok(index) = audio.muffling.binary_search_by_key(&actor, |&(id, _)| id) {
                return audio.muffling[index].1;
            }
        }
        let hidden = (mode.checks_fast_line() && !statics.fast_line_clear(listener, sound))
            || (mode.checks_world_line() && !statics.sound_line_clear(listener, sound, &self.level_lines, actor.map(|a| a.0)));
        if !hidden {
            return None;
        }
        audio.zone_multipliers.get(usize::from(statics.zone(sound))).copied()
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/sound/occlusion.rs"]
mod tests;
