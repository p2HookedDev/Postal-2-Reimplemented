use bevy::app::{App, Plugin, Update};
use bevy::ecs::prelude::{Res, ResMut};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::{UVec2, Vec2, Vec3};
use bevy_egui::egui;

use p2_host::settings::{ModernLevel, Settings};
use crate::modern::modern_level;
use crate::world::view::{MainView, SceneViewSystems};
use crate::world::frame_facts::FrameFacts;

const WIDEST: f32 = 16.0 / 9.0;
const PANINI_PER_LEVEL: f32 = 0.1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "four switches of the view, each its own setting")]
pub struct ModernView {
    pub(crate) bars: bool,
    pub safe_area: bool,
    pub(crate) sharp_hud: bool,
    pub(crate) sharp_text: bool,
    pub(crate) photo_fov: Option<u8>,
}

pub(crate) struct ModernViewPlugin;

impl Plugin for ModernViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, follow_settings.before(SceneViewSystems::Place));
    }
}

fn follow_settings(settings: Option<Res<Settings>>, facts: Res<FrameFacts>, view: Option<ResMut<MainView>>) {
    let Some(mut view) = view else { return };
    let wide = modern_level(settings.as_deref(), ModernLevel::WideView) > 0;
    let sharp = modern_level(settings.as_deref(), ModernLevel::SharpHud);
    let wanted = ModernView {
        bars: wide && facts.cutscene,
        safe_area: modern_level(settings.as_deref(), ModernLevel::HudSafeArea) > 0,
        sharp_hud: sharp > 0,
        sharp_text: sharp > 1,
        photo_fov: settings.as_deref().and_then(Settings::photo_fov),
    };
    if view.modern != wanted {
        view.modern = wanted;
    }
}

pub(crate) fn vertical_fov(degrees: f32, aspect: f32) -> f32 {
    2.0 * ((degrees.to_radians() / 2.0).tan() / aspect).atan()
}

pub(crate) fn centred_wide(position: UVec2, size: UVec2) -> (UVec2, UVec2) {
    let width = (size.y as f32 * WIDEST).round() as u32;
    if width >= size.x {
        return (position, size);
    }
    (position + UVec2::new((size.x - width) / 2, 0), UVec2::new(width, size.y))
}

pub fn hud_area(rect: egui::Rect) -> egui::Rect {
    let width = (rect.height() * WIDEST).round();
    if width >= rect.width() {
        return rect;
    }
    egui::Rect::from_min_size(rect.min + egui::vec2(((rect.width() - width) / 2.0).round(), 0.0), egui::vec2(width, rect.height()))
}

pub(crate) fn panini(level: u8, vertical_fov: f32, aspect: f32) -> Vec3 {
    if level == 0 {
        return Vec3::ZERO;
    }
    let strength = f32::from(level) * PANINI_PER_LEVEL;
    let half = (vertical_fov / 2.0).tan();
    let extent = Vec2::new(half * aspect, half);
    let to_cylinder = 1.0 / (extent.x * extent.x + 1.0).sqrt();
    let edge = extent * to_cylinder * ((1.0 + strength) / (to_cylinder + strength));
    Vec3::new(strength, half, (edge.length() / extent.length()).clamp(0.0, 1.0))
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/world/modern_view.rs"]
mod tests;
