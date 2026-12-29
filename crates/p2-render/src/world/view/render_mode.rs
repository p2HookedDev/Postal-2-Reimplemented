use bevy::ecs::prelude::{Res, ResMut};
use bevy::pbr::wireframe::WireframeConfig;
use p2_handoff::RenderMode;
use crate::world::frame_facts::FrameFacts;

pub(super) fn show_wire(facts: Res<FrameFacts>, wire: Option<ResMut<WireframeConfig>>) {
    let Some(mut wire) = wire else { return };
    let on = facts.render_mode == Some(RenderMode::Wire);
    if wire.global != on {
        wire.global = on;
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/view/render_mode.rs"]
mod tests;
