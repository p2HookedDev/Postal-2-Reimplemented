use std::sync::Arc;

use bevy::ecs::prelude::{Commands, Query, Res, Resource};
use bevy::math::Vec3;
use p2_render_cpu::{HardwareLight, MeshLight};

use crate::world::components::SceneView;
use p2_host::settings::Settings;
use crate::world::level_collision::LevelCollision;
use crate::lighting::actor_light::{LightEnvironment, SunSet};
use crate::modern::{fill_suns, sun_color};
use crate::world::view::ShownScene;

#[derive(Resource)]
pub struct MapLights {
    source: Arc<LightEnvironment>,
    zone: Option<u8>,
    pub(crate) sun: Option<(MeshLight, HardwareLight)>,
    pub(crate) sun_color: [f32; 3],
    pub(crate) fills: Vec<(Vec3, [f32; 3])>,
}

impl MapLights {
    pub fn new(environment: &Arc<LightEnvironment>) -> Self {
        Self::of(environment, environment.sun_set(), None)
    }

    fn of(environment: &Arc<LightEnvironment>, set: SunSet, zone: Option<u8>) -> Self {
        Self { source: environment.clone(), zone, sun: set.sun.copied(), sun_color: sun_color(set), fills: fill_suns(set) }
    }

    pub(crate) fn is_for(&self, environment: &Arc<LightEnvironment>) -> bool {
        Arc::ptr_eq(&self.source, environment)
    }
}

/// Retail bakes each zone's suns into that zone's surfaces; here the eye's zone's suns light the whole view.
pub(crate) fn follow_map_lights(
    settings: Res<Settings>,
    shown: Option<Res<ShownScene>>,
    level: Res<LevelCollision>,
    views: Query<&SceneView>,
    lights: Option<Res<MapLights>>,
    mut commands: Commands,
) {
    let shown = shown.as_deref().filter(|_| settings.modern_graphics());
    let environment = shown.and_then(|shown| shown.lighting.as_ref());
    match (environment, lights) {
        (Some(environment), Some(lights)) if lights.is_for(environment) => {
            let eye = shown.zip(level.model()).zip(views.iter().next());
            let zone = eye.map(|((shown, model), view)| p2_collision::point_zone(model, p2_bevy_assets::scene_to_unreal(view.position, shown.origin)));
            if lights.zone != zone
                && let Some(zone) = zone
                && let Some(set) = environment.zone_sun_set(zone)
            {
                commands.insert_resource(MapLights::of(environment, set, Some(zone)));
            }
        }
        (Some(environment), _) => commands.insert_resource(MapLights::new(environment)),
        (None, Some(_)) => commands.remove_resource::<MapLights>(),
        (None, None) => {}
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/lighting/map_lights.rs"]
mod tests;
