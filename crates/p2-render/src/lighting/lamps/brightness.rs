use bevy::app::{App, Plugin, Update};
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::Vec3;
use bevy::render::RenderApp;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use p2_render_cpu::{LightClock, LightType, MeshLight};
use rustc_hash::FxHashMap;

use super::{LampSystems, scene_place};
use crate::world::frame_facts::FrameFacts;

#[derive(Resource, Default)]
pub(crate) struct LampClock {
    lights: Vec<MeshLight>,
    clock: LightClock,
    animated: bool,
    numbers: FxHashMap<[u32; 3], u32>,
}

impl LampClock {
    pub(super) fn start(&mut self, lights: &[MeshLight], origin: Vec3) {
        let numbers = lights.iter().enumerate().map(|(number, light)| (scene_place(light, origin).0.to_array().map(f32::to_bits), number as u32)).collect();
        *self = Self { lights: lights.to_vec(), animated: lights.iter().any(|light| light.light_type != LightType::Steady), numbers, ..Self::default() };
    }

    pub(super) fn stop(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn number(&self, at: Vec3) -> Option<u32> {
        self.numbers.get(&at.to_array().map(f32::to_bits)).copied()
    }
}

/// Each lamp's brightness this frame: retail's intensity squared, as a lamp's colour is `4 c²` of retail's `c`.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(crate) struct LampBrightness {
    pub(super) values: Vec<f32>,
}

pub(super) struct LampBrightnessPlugin;

impl Plugin for LampBrightnessPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LampClock>();
        app.init_resource::<LampBrightness>();
        app.add_systems(Update, animate_lamps.in_set(LampSystems::Brightness));
        app.add_plugins(ExtractResourcePlugin::<LampBrightness>::default());
    }
}

fn animate_lamps(facts: Res<FrameFacts>, clock: ResMut<LampClock>, mut brightness: ResMut<LampBrightness>) {
    let LampClock { lights, clock, animated, .. } = clock.into_inner();
    if brightness.values.len() != lights.len() {
        brightness.values = vec![1.0; lights.len()];
    }
    if !*animated {
        return;
    }
    for (value, &light) in brightness.values.iter_mut().zip(lights.iter()) {
        let intensity = clock.animate(light, facts.level_time).intensity;
        *value = intensity * intensity;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};

    #[test]
    fn a_pulse_lamp_takes_retails_intensity_squared_and_a_steady_lamp_stays_whole() {
        let pulse = MeshLight { light_type: LightType::Pulse, period: 32, ..MeshLight::default() };
        let mut app = App::new();
        app.insert_resource(FrameFacts { level_time: 0.25, ..FrameFacts::default() });
        app.init_resource::<LampClock>();
        app.init_resource::<LampBrightness>();
        app.add_systems(Update, animate_lamps);
        app.world_mut().resource_mut::<LampClock>().start(&[MeshLight::default(), pulse], Vec3::ZERO);
        app.update();
        let retail = LightClock::default().animate(pulse, 0.25).intensity;
        assert_eq!(app.world().resource::<LampBrightness>().values, [1.0, retail * retail]);
        assert!(retail < 1.0);
    }

    #[test]
    fn a_lamp_is_found_by_the_place_it_is_drawn_at() {
        let light = MeshLight { location: p2_math::Vector::new(10.0, 20.0, 30.0), ..MeshLight::default() };
        let mut clock = LampClock::default();
        let origin = Vec3::new(1.0, 2.0, 3.0);
        clock.start(&[MeshLight::default(), light], origin);
        assert_eq!(clock.number(scene_place(&light, origin).0), Some(1));
        assert_eq!(clock.number(Vec3::splat(7.0)), None);
    }
}
