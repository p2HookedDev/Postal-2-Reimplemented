use bevy::ecs::prelude::{Res, ResMut};
use bevy::pbr::wireframe::WireframeConfig;
use p2_handoff::RenderMode;
use crate::world::frame_facts::FrameFacts;

/// Retail's wire mode draws edges only; here the edges draw over the shaded scene.
pub(super) fn show_wire(facts: Res<FrameFacts>, wire: Option<ResMut<WireframeConfig>>) {
    let Some(mut wire) = wire else { return };
    let on = facts.render_mode == Some(RenderMode::Wire);
    if wire.global != on {
        wire.global = on;
    }
}

#[cfg(test)]
mod tests {
    use bevy::app::{App, Update};
    use super::*;

    #[test]
    fn wire_mode_turns_every_mesh_wireframe_and_other_modes_turn_it_off() {
        let mut app = App::new();
        app.init_resource::<FrameFacts>().init_resource::<WireframeConfig>().add_systems(Update, show_wire);
        let global = |app: &App| app.world().resource::<WireframeConfig>().global;
        app.world_mut().resource_mut::<FrameFacts>().render_mode = Some(RenderMode::Wire);
        app.update();
        assert!(global(&app));
        app.world_mut().resource_mut::<FrameFacts>().render_mode = Some(RenderMode::Lit);
        app.update();
        assert!(!global(&app));
    }
}
