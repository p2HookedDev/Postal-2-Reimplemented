use bevy::app::{App, Plugin, Update};
use bevy::ecs::entity::Entity;
use bevy::ecs::query::With;
use bevy::ecs::prelude::Message;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Commands, Query, Res};
use bevy::post_process::dof::{DepthOfField, DepthOfFieldMode};

use crate::world::components::SceneView;
use p2_host::settings::{ModernLevel, Settings};

mod capture;
pub use capture::ScreenshotFile;

const NEAREST_FOCUS: f32 = 32.0;
const UNITS_PER_METER: f32 = 50.0;
const F_STOPS_AT_ONE: f32 = 22.0;

pub(crate) struct PhotoPlugin;

#[derive(Message)]
pub struct ScreenshotRequest;

impl Plugin for PhotoPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<ScreenshotRequest>()
            .add_plugins(capture::CapturePlugin)
            .add_systems(Update, follow_photo_lens.in_set(crate::RenderFollowSystems));
    }
}

pub(crate) fn focus_distance(level: u8) -> f32 {
    NEAREST_FOCUS * (f32::from(level) / 4.0).exp2()
}

pub(crate) fn photo_lens(settings: &Settings) -> Option<DepthOfField> {
    let focus = settings.modern_level(ModernLevel::PhotoFocus);
    if focus == 0 || !settings.photo_active() {
        return None;
    }
    let blur = settings.modern_level(ModernLevel::PhotoBlur);
    (blur > 0).then(|| {
        let default = DepthOfField::default();
        DepthOfField {
            mode: DepthOfFieldMode::Gaussian,
            focal_distance: focus_distance(focus),
            aperture_f_stops: F_STOPS_AT_ONE / f32::from(blur),
            sensor_height: default.sensor_height * UNITS_PER_METER,
            ..default
        }
    })
}

pub(crate) fn follow_photo_lens(mut commands: Commands, settings: Option<Res<Settings>>, cameras: Query<(Entity, Option<&DepthOfField>), With<SceneView>>) {
    let wanted = settings.as_deref().and_then(photo_lens);
    for (entity, shown) in &cameras {
        match (shown, wanted) {
            (None, None) => {}
            (Some(shown), Some(wanted)) if shown.aperture_f_stops == wanted.aperture_f_stops && shown.focal_distance == wanted.focal_distance => {}
            (_, Some(wanted)) => {
                commands.entity(entity).insert(wanted);
            }
            (Some(_), None) => {
                commands.entity(entity).remove::<DepthOfField>();
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/post/photo.rs"]
mod tests;
