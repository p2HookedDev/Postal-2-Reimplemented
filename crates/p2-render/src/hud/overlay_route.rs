use bevy::camera::visibility::RenderLayers;
use bevy::ecs::prelude::Resource;
use bevy::render::RenderApp;
use bevy::render::extract_resource::ExtractResource;

use crate::world::components::OVERLAY_LAYERS;

const SLOTS: usize = OVERLAY_LAYERS.len();

pub(crate) const HUD_SLOT: usize = SLOTS;

#[derive(Resource, Clone, Default, Debug, PartialEq, ExtractResource)]
#[extract_app(RenderApp)]
pub(crate) struct HudSlotPlan {
    pub(crate) carried: Vec<CarriedSlot>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CarriedSlot {
    pub(crate) slot: usize,
    pub(crate) fov: f32,
    pub(crate) clear_z: bool,
}

pub(crate) fn slot_of_layers(layers: &RenderLayers) -> Option<usize> {
    OVERLAY_LAYERS.iter().position(|&layer| layers.intersects(&RenderLayers::layer(layer)))
}

pub(crate) fn overlay_routes(shown: usize, canvas_below: [bool; SLOTS], hud_carries: bool) -> [usize; SLOTS] {
    let shown = shown.min(SLOTS);
    let first = (0..shown).rfind(|&slot| canvas_below[slot]).unwrap_or(0);
    std::array::from_fn(|slot| if hud_carries && (first..shown).contains(&slot) { HUD_SLOT } else { slot })
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/hud/overlay_route.rs"]
mod tests;
