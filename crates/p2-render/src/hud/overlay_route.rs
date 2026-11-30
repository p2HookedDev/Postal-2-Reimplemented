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

/// 2D painted before a slot must land under it, so the HUD carries only the slots from the last such one on.
pub(crate) fn overlay_routes(shown: usize, canvas_below: [bool; SLOTS], hud_carries: bool) -> [usize; SLOTS] {
    let shown = shown.min(SLOTS);
    let first = (0..shown).rfind(|&slot| canvas_below[slot]).unwrap_or(0);
    std::array::from_fn(|slot| if hud_carries && (first..shown).contains(&slot) { HUD_SLOT } else { slot })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hud_carries_every_slot_from_the_last_one_with_2d_below() {
        let mut map_screen = [false; SLOTS];
        map_screen[1] = true;
        let mut first_only = [false; SLOTS];
        first_only[0] = true;
        let cases = [
            (1, [false; SLOTS], true, [HUD_SLOT, 1, 2, 3]),
            (2, [false; SLOTS], true, [HUD_SLOT, HUD_SLOT, 2, 3]),
            (2, map_screen, true, [0, HUD_SLOT, 2, 3]),
            (2, first_only, true, [HUD_SLOT, HUD_SLOT, 2, 3]),
            (2, [false; SLOTS], false, [0, 1, 2, 3]),
            (0, [false; SLOTS], true, [0, 1, 2, 3]),
        ];
        for (shown, canvas_below, hud_carries, routes) in cases {
            assert_eq!(overlay_routes(shown, canvas_below, hud_carries), routes, "{shown} {canvas_below:?} {hud_carries}");
        }
    }
}
