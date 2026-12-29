use super::*;
use bevy::asset::AssetApp;
use bevy::ecs::message::Messages;
use bevy::state::prelude::State;

#[test]
fn level_loading_steps_follow_the_ini_then_the_map_in_the_fixed_maps_folder() {
    let root = std::env::temp_dir().join(format!("p2-level-loading-{}", std::process::id()));
    let (system, maps, other) = (root.join("System"), root.join("Maps"), root.join("Other"));
    for dir in [&system, &maps, &other] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(maps.join("Town.fuk"), vec![0_u8; 6_000]).unwrap();
    std::fs::write(other.join("Far.fuk"), vec![0_u8; 6_000]).unwrap();
    std::fs::write(maps.join("Empty.fuk"), b"").unwrap();
    assert_eq!(level_loading_steps(Some(" 1954x"), &system, "Town"), 1954);
    assert_eq!(level_loading_steps(Some("x"), &system, "Town"), 0);
    assert_eq!(level_loading_steps(Some("-3"), &system, "Town"), -3);
    assert_eq!(level_loading_steps(None, &system, "Town"), 2);
    assert_eq!(level_loading_steps(None, &system, "Far"), DEFAULT_LEVEL_STEPS);
    assert_eq!(level_loading_steps(None, &system, "Empty"), 0);
    assert_eq!(size_steps(5_862_000), 1954);
}

#[test]
fn phase_fill_clamps_below_full() {
    assert!((phase_fill(977, 1954) - 0.5).abs() < 1e-6);
    assert!((phase_fill(5000, 1954) - PHASE_FILL_LIMIT).abs() < 1e-6);
    assert!(phase_fill(10, 0).abs() < f32::EPSILON);
}

pub(in crate::map) fn host() -> App {
    use bevy::app::PluginGroup;
    let root = std::env::temp_dir().join("p2-bevy-host-no-such-install");
    let mut app = App::new();
    app.add_plugins((
        bevy::MinimalPlugins,
        bevy::asset::AssetPlugin::default(),
        bevy::transform::TransformPlugin,
        bevy::state::app::StatesPlugin,
        p2_render::P2RenderPlugins.build().disable::<p2_render::post::gamma::GammaPlugin>().disable::<p2_render::modern::ModernGraphicsPlugin>().disable::<p2_render::effects::wounds::WoundsPlugin>(),
        crate::play::PlayPlugin,
        crate::animation::AnimationPlugin,
        MapLoadPlugin,
    ))
    .init_asset::<Mesh>()
    .init_asset::<Image>()
    .init_asset::<bevy::pbr::StandardMaterial>()
    .init_asset::<SkinnedMeshInverseBindposes>()
    .init_asset::<bevy::audio::AudioSource>()
    .init_resource::<Fluids>()
    .init_resource::<MaterialSwitches>()
    .init_resource::<Projectors>()
    .init_resource::<Particles>()
    .init_resource::<SpawnedActors>()
    .init_resource::<Hud>()
    .insert_resource(Session::new(root));
    app
}

#[test]
fn a_map_that_cannot_be_opened_fails_is_dropped_and_no_map_is_loading() {
    let mut app = host();
    app.world_mut().write_message(LoadMap { package: map_package("Nope"), url: None });
    let level = app.world().resource::<p2_render::effects::particle_frame::DrawnParticles>().level;
    app.world_mut().run_schedule(EguiPrimaryContextPass);
    assert_ne!(app.world().resource::<p2_render::effects::particle_frame::DrawnParticles>().level, level);
    let failures: Vec<String> = app.world_mut().resource_mut::<Messages<MapFailed>>().drain().map(|failed| failed.0).collect();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("Nope"), "{failures:?}");
    app.update();
    assert_eq!(*app.world().resource::<State<MapState>>().get(), MapState::Empty);
    assert!(app.world().resource::<Session>().loading().is_none());
}

#[test]
fn without_an_area_the_canvas_is_left_alone() {
    let mut app = host();
    app.init_resource::<CanvasArea>().init_resource::<bevy_egui::EguiUserTextures>().add_systems(EguiPrimaryContextPass, hud::canvas::paint_map_canvas);
    let canvas = app.world().resource::<Play>().canvas();
    app.world_mut().run_schedule(EguiPrimaryContextPass);
    assert_eq!(app.world().resource::<Play>().canvas(), canvas);
}
