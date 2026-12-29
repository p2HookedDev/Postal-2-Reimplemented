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
