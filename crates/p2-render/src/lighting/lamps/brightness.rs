use bevy::app::{App, Plugin, Update};
use bevy::ecs::prelude::{DetectChanges, Res, ResMut, Resource};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::Vec3;
use bevy::render::RenderApp;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use p2_render_cpu::{LightClock, LightType, MeshLight};
use rustc_hash::FxHashMap;

use super::{LampSystems, scene_place};
use crate::world::frame_facts::FrameFacts;
use crate::world::view::ShownScene;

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

/// A map light, by the number the dump report gives it, whose lamp alone gives light: every other lamp is dark and
/// every shadow is drawn as before.
#[derive(Resource, Default)]
pub struct LampSolo(pub Option<i32>);

pub(super) struct LampBrightnessPlugin;

impl Plugin for LampBrightnessPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FrameFacts>();
        app.init_resource::<LampClock>();
        app.init_resource::<LampBrightness>();
        app.init_resource::<LampSolo>();
        app.add_systems(Update, animate_lamps.in_set(LampSystems::Brightness));
        app.add_plugins(ExtractResourcePlugin::<LampBrightness>::default());
    }
}

fn animate_lamps(facts: Res<FrameFacts>, (solo, shown): (Res<LampSolo>, Option<Res<ShownScene>>), clock: ResMut<LampClock>, mut brightness: ResMut<LampBrightness>) {
    let LampClock { lights, clock, animated, numbers } = clock.into_inner();
    let fresh = brightness.values.len() != lights.len();
    if fresh {
        brightness.values = vec![1.0; lights.len()];
    }
    if !*animated && !fresh && !solo.is_changed() {
        return;
    }
    let alone = solo.0.and_then(|reference| {
        let shown = shown.as_deref()?;
        let light = shown.lighting.as_ref()?.lights.get(&reference)?;
        numbers.get(&scene_place(light, shown.origin).0.to_array().map(f32::to_bits)).copied()
    });
    for ((value, &light), number) in brightness.values.iter_mut().zip(lights.iter()).zip(0u32..) {
        let intensity = if *animated { clock.animate(light, facts.level_time).intensity } else { 1.0 };
        *value = if alone.is_some_and(|alone| alone != number) { 0.0 } else { intensity * intensity };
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
        app.init_resource::<LampSolo>();
        app.add_systems(Update, animate_lamps);
        app.world_mut().resource_mut::<LampClock>().start(&[MeshLight::default(), pulse], Vec3::ZERO);
        app.update();
        let retail = LightClock::default().animate(pulse, 0.25).intensity;
        assert_eq!(app.world().resource::<LampBrightness>().values, [1.0, retail * retail]);
        assert!(retail < 1.0);
    }

    #[test]
    fn a_solo_lamp_keeps_its_light_and_every_other_lamp_goes_dark() {
        let lights = [MeshLight::default(), MeshLight { location: p2_math::Vector::new(10.0, 0.0, 0.0), ..MeshLight::default() }];
        let environment = crate::lighting::actor_light::LightEnvironment::new(FxHashMap::from_iter([(7, lights[1])]), Vec::new(), 1.0);
        let mut app = App::new();
        app.insert_resource(FrameFacts::default());
        app.init_resource::<LampClock>();
        app.init_resource::<LampBrightness>();
        app.insert_resource(ShownScene { lighting: Some(std::sync::Arc::new(environment)), ..ShownScene::default() });
        app.insert_resource(LampSolo(Some(7)));
        app.add_systems(Update, animate_lamps);
        app.world_mut().resource_mut::<LampClock>().start(&lights, Vec3::ZERO);
        app.update();
        assert_eq!(app.world().resource::<LampBrightness>().values, [0.0, 1.0]);
        app.world_mut().resource_mut::<LampSolo>().0 = None;
        app.update();
        assert_eq!(app.world().resource::<LampBrightness>().values, [1.0, 1.0]);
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
