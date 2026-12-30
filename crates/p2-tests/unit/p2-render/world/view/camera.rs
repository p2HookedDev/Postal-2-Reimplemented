use super::*;
use bevy::ecs::world::World;

#[test]
fn every_view_takes_the_texture_bias_in_its_first_frame_and_follows_a_change() {
    use bevy::asset::AssetApp;
    use p2_handoff::SlotPlan;

    let settings = |bias: &str, detail: &str| Settings::read(|key| match key {
        "ini:Engine.Engine.RenderDevice DefaultTexMipBias" => bias,
        "ini:Engine.Engine.RenderDevice DetailTexMipBias" => detail,
        _ => "",
    }.to_owned());
    let mut app = super::super::tests::view_app();
    app.init_asset::<ChildSceneMaterial>().insert_resource(settings("1.25", ""));
    let hud = app.world_mut().spawn(hud_camera()).id();
    let other = app.world_mut().spawn((Camera3d::default(), MipBias(3.0))).id();
    let assert_biases = |app: &mut App, expected: f32| {
        let world = app.world_mut();
        assert_eq!(world.query::<(&SceneView, &MipBias)>().iter(world).count(), 1);
        for (camera, bias) in world.query_filtered::<(Entity, Option<&MipBias>), With<Camera3d>>().iter(world) {
            assert_eq!(bias.unwrap().0, if camera == other { 3.0 } else { expected });
        }
    };
    app.update();
    assert_biases(&mut app, 1.25);

    let mirror = ChildView { through: Through::Mirror { normal: Vector::ZERO, d: 0.0 }, zone: 0, far_zone: 0, polygons: Vec::new() };
    app.insert_resource(child_scenes::PendingChildScenes(vec![mirror]));
    app.world_mut().resource_mut::<HudView>().overlays = vec![SlotPlan { fov: 50.0, clear_z: false }; 2];
    app.world_mut().resource_mut::<MainView>().viewport = Some((UVec2::new(60, 10), UVec2::new(1280, 960)));
    app.update();
    let world = app.world_mut();
    assert!(world.query::<(&ChildCamera, &MipBias)>().iter(world).next().is_some());
    assert_eq!(world.query::<(&OverlayCamera, &MipBias)>().iter(world).count(), 3);
    assert_biases(&mut app, 1.25);

    app.insert_resource(settings("-2", ""));
    app.update();
    assert_biases(&mut app, -2.0);
    let written = |app: &App| app.world().entity(hud).get_ref::<MipBias>().unwrap().last_changed();
    let before = written(&app);
    app.insert_resource(settings("-2", "4"));
    app.update();
    assert_eq!(written(&app), before);
    app.insert_resource(settings("bad", "4"));
    app.update();
    assert_biases(&mut app, -0.5);
}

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
fn a_long_hud_run_switches_to_individual_views_for_an_inset_and_back() {
    use bevy::camera::RenderTargetInfo;
    use p2_handoff::SlotPlan;

    let size = UVec2::new(1280, 960);
    let inset = UVec2::new(60, 10);
    let draws: Vec<_> = (0..80).map(|i| SlotPlan { fov: 50.0 + (i % 40) as f32, clear_z: i % 3 == 1 }).collect();
    let mut app = super::super::tests::view_app();
    let hud = app.world_mut().spawn(hud_camera()).id();
    app.world_mut().get_mut::<Camera>(hud).unwrap().computed.target_info = Some(RenderTargetInfo { physical_size: size, ..Default::default() });
    app.world_mut().resource_mut::<HudView>().overlays.clone_from(&draws);
    app.world_mut().resource_mut::<MainView>().viewport = Some((UVec2::ZERO, size));
    app.update();
    let world = app.world_mut();
    let plan = world.resource::<HudSlotPlan>();
    let vertical = |fov| crate::world::modern_view::vertical_fov(fov, 4.0 / 3.0);
    assert_eq!(plan.carried.len(), draws.len());
    for (slot, (call, draw)) in plan.carried.iter().zip(&draws).enumerate() {
        assert_eq!(*call, CarriedSlot { slot, fov: vertical(draw.fov), clear_z: draw.clear_z });
    }
    let fov = |lens: &Projection| match lens {
        Projection::Perspective(lens) => lens.fov,
        _ => panic!("expected a perspective camera"),
    };
    assert_eq!(fov(world.get::<Projection>(hud).unwrap()), vertical(89.0));
    assert_eq!(world.query::<&OverlayCamera>().iter(world).count(), 1);
    let hud_layers = world.get::<RenderLayers>(hud).unwrap();
    assert!((0..draws.len()).all(|i| hud_layers.intersects(&RenderLayers::none().with(FIRST_OVERLAY_LAYER + i))));
    let eye = world.query_filtered::<Entity, With<SceneView>>().single(world).unwrap();
    let lights = world.get::<RenderLayers>(eye).unwrap().clone().with(SUN_VIEW_LAYER);
    world.entity_mut(eye).insert((Hdr, Msaa::Sample4, lights, AmbientLight { brightness: 43.0, ..Default::default() }));
    world.resource_mut::<MainView>().viewport = Some((inset, size));
    app.update();
    let world = app.world_mut();
    assert!(world.resource::<HudSlotPlan>().carried.is_empty());
    let mut slots = Vec::new();
    let mut lenses = world.query::<(&OverlayCamera, &Camera, &Projection, &RenderLayers, &Msaa, Has<Hdr>, &AmbientLight, &Camera3d)>();
    for (role, camera, projection, layers, msaa, hdr, ambient, depth) in lenses.iter(world) {
        let OverlayCamera::Slot(slot) = *role else { continue };
        assert!(camera.is_active && hdr);
        assert_eq!(*msaa, Msaa::Sample4);
        assert_eq!(ambient.brightness, 43.0);
        assert_eq!(camera.viewport.as_ref().unwrap().physical_position, inset);
        assert_eq!(fov(projection), vertical(draws[slot].fov));
        assert_eq!(matches!(depth.depth_load_op, Camera3dDepthLoadOp::Clear(0.0)), draws[slot].clear_z);
        assert_eq!(layers, &RenderLayers::from_layers(&[FIRST_OVERLAY_LAYER + slot, OVERLAY_LIGHT_LAYER, SUN_VIEW_LAYER]));
        slots.push((camera.order, slot));
    }
    slots.sort_unstable();
    assert_eq!(slots.len(), draws.len());
    assert!(slots.iter().enumerate().all(|(i, &(order, slot))| i == slot && order == 2 * slot as isize + 2 && order < HUD_ORDER - 1));
    world.resource_mut::<MainView>().viewport = Some((UVec2::ZERO, size));
    world.resource_mut::<HudView>().overlays.truncate(1);
    app.update();
    let world = app.world_mut();
    assert_eq!(world.resource::<HudSlotPlan>().carried.len(), 1);
    assert_eq!(world.query_filtered::<&Camera, With<OverlayCamera>>().iter(world).filter(|camera| camera.is_active).count(), 1);
    assert_eq!(world.get::<RenderLayers>(hud).unwrap(), &RenderLayers::from_layers(&[FIRST_OVERLAY_LAYER, OVERLAY_LIGHT_LAYER]));
}

#[test]
fn the_first_hud_draw_keeps_only_compatible_world_depth_and_honours_clear_z() {
    use bevy::camera::RenderTargetInfo;
    use crate::world::components::OverlayLook;
    use p2_handoff::SlotPlan;

    let mut app = App::new();
    let size = UVec2::new(1024, 768);
    app.insert_resource(MainView { viewport: Some((UVec2::ZERO, size)), ..Default::default() })
        .insert_resource(HudView { overlays: vec![SlotPlan { fov: 80.0, clear_z: false }] })
        .init_resource::<FrameFacts>()
        .init_resource::<OverlayLook>()
        .init_resource::<HudSlotPlan>()
        .add_systems(PostUpdate, (prepare_overlay_cameras, place_overlay_cameras).chain());
    let scene = app.world_mut().spawn((Camera3d::default(), SceneView::default(), RenderLayers::default(), Msaa::Off, AmbientLight::default())).id();
    let hud = app.world_mut().spawn(hud_camera()).id();
    app.world_mut().get_mut::<Camera>(hud).unwrap().computed.target_info = Some(RenderTargetInfo { physical_size: size, ..Default::default() });
    let clears = |app: &mut App| {
        app.update();
        assert_eq!(app.world().resource::<HudSlotPlan>().carried.len(), 1);
        matches!(app.world().get::<Camera3d>(hud).unwrap().depth_load_op, Camera3dDepthLoadOp::Clear(0.0))
    };
    assert!(!clears(&mut app));
    app.world_mut().resource_mut::<HudView>().overlays[0].clear_z = true;
    assert!(clears(&mut app));
    app.world_mut().resource_mut::<HudView>().overlays[0].clear_z = false;
    app.world_mut().entity_mut(scene).insert(RenderTarget::None { size: size / 2 });
    assert!(clears(&mut app));
    app.world_mut().entity_mut(scene).insert((RenderTarget::default(), Msaa::Sample4));
    assert!(clears(&mut app));
    app.world_mut().entity_mut(scene).insert(Msaa::Off);
    app.world_mut().get_mut::<Camera>(scene).unwrap().is_active = false;
    assert!(clears(&mut app));
    app.world_mut().get_mut::<Camera>(scene).unwrap().is_active = true;
    assert!(!clears(&mut app));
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
        let CameraOutputMode::Write { blend_state, clear_color } = &camera.output_mode else { panic!("the HUD writes the window") };
        assert_eq!(*blend_state, Some(if loads { REPLACE_KEEP_ALPHA } else { BlendState::PREMULTIPLIED_ALPHA_BLENDING }));
        assert_eq!(matches!(clear_color, ClearColorConfig::Custom(Color::BLACK)), loads);
        assert_eq!(matches!(clear_color, ClearColorConfig::None), !loads);
    }
}
