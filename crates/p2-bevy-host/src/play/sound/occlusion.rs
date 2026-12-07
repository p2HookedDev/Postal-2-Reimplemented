use bevy::ecs::prelude::Component;
use p2_assets::Model;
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
}

impl Muffling {
    pub(super) fn new() -> Self {
        Self { from: 0.0, to: None, elapsed: GLIDE_SECONDS }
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
    /// The VM's answer for a live actor's sound; others, actor-less or destroyed, take the default occlusion: a clear BSP line.
    pub(super) fn muffle(&self, model: &Model, listener: Vector, actor: Option<ObjectId>, sound: Vector) -> Option<f32> {
        let audio = &self.frame.audio;
        match actor.and_then(|actor| audio.muffling.binary_search_by_key(&actor, |&(id, _)| id).ok()) {
            Some(index) => audio.muffling[index].1,
            None if p2_collision::fast_line_check(model, listener, sound) => None,
            None => audio.zone_multipliers.get(usize::from(p2_collision::point_zone(model, sound))).copied(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_starts_at_its_radius_then_glides_to_a_new_one_over_a_second() {
        let mut muffling = Muffling::new();
        assert_eq!(muffling.glide(35.0, 0.0), 35.0);
        assert_eq!(muffling.glide(35.0, 0.1), 35.0);
        assert!((muffling.glide(100.0, 0.5) - 67.5).abs() < 1e-3);
        assert!((muffling.glide(100.0, 0.5) - 100.0).abs() < 1e-3);
        assert!((muffling.glide(35.0, 0.25) - 83.75).abs() < 1e-3);
        assert_eq!(muffling.glide(0.0, 2.0), LEAST_RADIUS);
    }

    #[test]
    fn a_hidden_sound_carries_its_zone_multiplier_times_the_hidden_share() {
        let mut muffling = Muffling::new();
        assert_eq!(muffling.heard_radius(None, 200.0, 0.0), 200.0);
        let mut hidden = Muffling::new();
        assert!((hidden.heard_radius(Some(0.5), 200.0, 0.0) - 35.0).abs() < 1e-3);
    }

    #[test]
    fn the_vm_answers_for_a_live_actor_and_any_other_sound_takes_the_bsp_line() {
        let (live, gone) = (ObjectId::from_index(1), ObjectId::from_index(2));
        let mut world = PlayWorld::with_actors([]);
        world.frame.audio.muffling = vec![(live, Some(0.5))];
        world.frame.audio.zone_multipliers = vec![0.25];
        let (open, solid) = (Model { root_outside: true, ..Model::default() }, Model::default());
        let (listener, sound) = (Vector::ZERO, Vector::new(100.0, 0.0, 0.0));
        assert_eq!(world.muffle(&open, listener, Some(live), sound), Some(0.5));
        assert_eq!(world.muffle(&open, listener, Some(gone), sound), None);
        assert_eq!(world.muffle(&solid, listener, Some(gone), sound), Some(0.25));
        assert_eq!(world.muffle(&solid, listener, None, sound), Some(0.25));
    }
}
