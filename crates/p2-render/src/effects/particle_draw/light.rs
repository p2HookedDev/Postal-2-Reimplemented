use bevy::ecs::prelude::{Changed, Or, Query, RemovedComponents, Res, With};
use bevy::ecs::system::SystemParam;
use bevy::math::Vec3;
use bevy::transform::components::Transform;
use p2_bevy_assets::to_bevy;
use p2_math::Vector;

use super::sprites::{emitter_light, glow_at, lamps_shown};
use p2_host::settings::{ModernLevel, Settings};
use crate::world::level_collision::LevelCollision;
use crate::lighting::bsp_light::DynamicLightList;
use crate::world::frame_facts::FrameFacts;
use crate::lighting::lamps::{Lamp, Placed, lamp_sum};
use crate::effects::particle_frame::DrawnActor;
use crate::world::view::ShownScene;
use crate::modern::modern_level;

const LAMP_RECHECK_UNITS: f32 = 16.0;
const LAMP_RECHECK_FRAMES: u8 = 30;
const LAMP_CLEARANCE: f32 = 16.0;

#[derive(Default)]
pub(crate) struct ActorLight {
    lamps: Option<LampLight>,
    fire_light: Vec3,
}

struct LampLight {
    light: Vec3,
    alone: Vec3,
    at: Vec3,
    age: u8,
}

impl ActorLight {
    pub(crate) fn header(&self) -> Option<[Vec3; 2]> {
        self.lamps.as_ref().map(|lamps| [lamps.light + self.fire_light, lamps.alone + self.fire_light])
    }
}

impl LampLight {
    fn due(&self, here: Vec3) -> bool {
        self.age >= LAMP_RECHECK_FRAMES || here.distance_squared(self.at) > LAMP_RECHECK_UNITS * LAMP_RECHECK_UNITS
    }
}

#[derive(SystemParam)]
pub struct ParticleLights<'w, 's> {
    facts: Res<'w, FrameFacts>,
    lamps: Query<'w, 's, (&'static Transform, &'static Placed), With<Lamp>>,
    changed_lamps: Query<'w, 's, (), (With<Lamp>, Or<(Changed<Transform>, Changed<Placed>)>)>,
    gone_lamps: RemovedComponents<'w, 's, Lamp>,
    shown: Option<Res<'w, ShownScene>>,
    collision: Option<Res<'w, LevelCollision>>,
    lights: DynamicLightList<'w>,
}

impl ParticleLights<'_, '_> {
    pub(crate) fn wanted(&self, settings: Option<&Settings>) -> Option<LitBy> {
        (self.facts.in_play && modern_level(settings, ModernLevel::ParticleLight) > 0)
            .then(|| if modern_level(settings, ModernLevel::FireLight) > 0 { LitBy::ScriptLightsToo } else { LitBy::Lamps })
    }

    /// Call on every run, even with the light off, since a lamp change is only seen by the next run.
    pub(crate) fn forget_changed_lamps<'a>(&mut self, held: impl Iterator<Item = &'a mut ActorLight>) {
        let gone = self.gone_lamps.read().count() > 0;
        if gone || !self.changed_lamps.is_empty() {
            held.for_each(|light| light.lamps = None);
        }
    }

    pub(crate) fn follow(&self, light: &mut ActorLight, slot: &DrawnActor, glow: Option<LitBy>) {
        let (Some(glow), Some(location)) = (glow, slot.place) else { return };
        let lighting = self.shown.as_deref().and_then(|shown| shown.lighting.as_deref());
        let brightness = lighting.map_or(1.0, |lighting| lighting.level_brightness);
        light.fire_light = if glow == LitBy::ScriptLightsToo { glow_at(self.lights.iter(), location, brightness) } else { Vec3::ZERO };
        let origin = self.facts.origin;
        let here = Vec3::from(to_bevy(location)) + origin;
        light.lamps.take_if(|lamps| {
            lamps.age += 1;
            lamps.due(here)
        });
        if light.lamps.is_none() {
            let level = self.collision.as_deref().and_then(|collision| collision.0.as_deref());
            let reaches = |at: Vec3| {
                level.is_none_or(|level| {
                    let to_lamp = Vector::from(to_bevy(at - origin)) - location;
                    let distance = to_lamp.size();
                    distance <= LAMP_CLEARANCE || level.first_hit(location, location + to_lamp * (1.0 - LAMP_CLEARANCE / distance)).is_none()
                })
            };
            let zone = level.map_or(0, |level| p2_collision::point_zone(&level.model, location));
            let zone_ambients = lighting.map_or(&[][..], |lighting| &lighting.zone_ambients[..]);
            let ambient = Vec3::from(zone_ambients.get(usize::from(zone)).copied().unwrap_or_default());
            let sum = lamp_sum(self.lamps.iter().map(|(at, placed)| (at.translation, placed)), here, reaches);
            light.lamps = Some(LampLight { light: emitter_light(ambient, sum), alone: lamps_shown(sum), at: here, age: 0 });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LitBy {
    Lamps,
    ScriptLightsToo,
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/effects/particle_draw/light.rs"]
mod tests;
