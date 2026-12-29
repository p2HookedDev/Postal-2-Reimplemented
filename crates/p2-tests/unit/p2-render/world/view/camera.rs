use super::*;
use bevy::ecs::world::World;

#[test]
fn world_scaling_restores_the_primary_camera_and_leaves_other_targets_alone() {
    use crate::post::resolution::test_device_limit;
    use p2_host::settings::{MODERN_GRAPHICS, MODERN_RENDER_SCALE};
    let settings = |master: &str, scale: &str| Settings::read(|query| match query {
        MODERN_GRAPHICS => master,
        MODERN_RENDER_SCALE => scale,
        _ => "",
    }.to_owned());
    let mut app = App::new();
    let native = UVec2::new(1280, 720);
    let offset = UVec2::new(140, 0);
    app.insert_resource(MainView { viewport: Some((offset, native)), ..Default::default() })
        .init_resource::<FrameFacts>()
        .init_resource::<ShownScene>()
        .insert_resource(settings("True", "0"))
        .add_systems(Update, place_camera);
    let scene = app.world_mut().spawn((
        Camera3d::default(), SceneView::default(), Hdr, Msaa::Off,
        Camera { output_mode: CameraOutputMode::Skip, clear_color: ClearColorConfig::Custom(Color::WHITE), ..Default::default() },
    )).id();
    let hud = app.world_mut().spawn((hud_camera(), Hdr)).id();
    let scaled = |app: &App| app.world().get::<ScaledScene>(scene).map(|scene| scene.size);
    test_device_limit(&mut app, 0);
    app.update();
    assert_eq!(scaled(&app), None);
    test_device_limit(&mut app, 8192);
    app.update();
    assert_eq!(scaled(&app), Some(native / 2));
    let camera = app.world().get::<Camera>(scene).unwrap();
    assert!(camera.viewport.is_none() && matches!(camera.clear_color, ClearColorConfig::Custom(Color::WHITE)));
    assert!(matches!(app.world().get::<RenderTarget>(hud), Some(RenderTarget::Window(_))));
    app.insert_resource(settings("True", "7"));
    app.update();
    assert_eq!(scaled(&app), Some(native * 2));
    app.world_mut().get_mut::<Camera>(hud).unwrap().is_active = false;
    app.update();
    assert_eq!(scaled(&app), None);
    app.world_mut().get_mut::<Camera>(hud).unwrap().is_active = true;
    app.update();
    assert_eq!(scaled(&app), Some(native * 2));
    app.insert_resource(settings("False", "7"));
    app.update();
    assert_eq!(scaled(&app), None);
    let viewport = app.world().get::<Camera>(scene).unwrap().viewport.as_ref().unwrap();
    assert_eq!((viewport.physical_position, viewport.physical_size), (offset, native));
    assert!(matches!(app.world().get::<RenderTarget>(scene), Some(RenderTarget::Window(_))));
    app.insert_resource(settings("True", "5"));
    app.update();
    let other = UVec2::splat(64);
    app.world_mut().entity_mut(scene).insert(RenderTarget::None { size: other });
    app.update();
    assert_eq!(scaled(&app), None);
    assert!(matches!(app.world().get::<RenderTarget>(scene), Some(RenderTarget::None { size }) if *size == other));
}

#[test]
fn the_hud_carries_only_where_the_overlay_would_draw_the_same_pixels() {
    let size = UVec2::new(1920, 1080);
    let full = Viewport { physical_size: size, ..Default::default() };
    assert!(hud_may_carry(Some(&full), Some(size)));
    assert!(!hud_may_carry(Some(&full), Some(UVec2::new(2560, 1080))));
    assert!(!hud_may_carry(Some(&Viewport { physical_position: UVec2::new(200, 0), ..full }), Some(size)));
    assert!(!hud_may_carry(None, Some(size)));
}

#[test]
fn the_hud_draws_on_the_frame_only_while_it_loads() {
    let mut world = World::new();
    let (clear_color, output_mode) = hud_alone();
    let hud = world.spawn(Camera { clear_color, output_mode, ..Default::default() }).id();
    for loads in [true, false] {
        if let Some(mut camera) = world.get_mut::<Camera>(hud) {
            set_hud_output(&mut camera, loads);
        }
        let camera = world.get::<Camera>(hud).expect("spawned");
        assert_eq!(matches!(camera.clear_color, ClearColorConfig::None), loads);
        assert_eq!(matches!(camera.output_mode, CameraOutputMode::Write { blend_state: None, .. }), loads);
    }
}
