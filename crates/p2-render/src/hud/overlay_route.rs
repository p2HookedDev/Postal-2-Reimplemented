use bevy::camera::visibility::RenderLayers;
use bevy::ecs::prelude::Resource;
use bevy::render::RenderApp;
use bevy::render::extract_resource::ExtractResource;

use crate::world::components::FIRST_OVERLAY_LAYER;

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
    layers.iter().find_map(|layer| layer.checked_sub(FIRST_OVERLAY_LAYER))
}

pub(crate) fn first_carried_slot(shown: usize, canvas_below: &[usize], hud_carries: bool) -> usize {
    if !hud_carries {
        return shown;
    }
    canvas_below.iter().rev().copied().find(|&slot| slot < shown).unwrap_or(0)
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/hud/overlay_route.rs"]
mod tests;
