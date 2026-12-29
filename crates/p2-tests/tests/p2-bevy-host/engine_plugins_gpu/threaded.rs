use std::sync::mpsc;
use std::time::Instant;

use bevy::app::App;
use bevy::camera::visibility::Visibility;
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::ecs::prelude::{IntoScheduleConfigs, Res};
use bevy::light::cluster::GlobalClusterSettings;
use bevy::mesh::MeshPlugin;
use bevy::render::pipelined_rendering::RenderAppChannels;
use bevy::render::render_resource::PipelineCache;
use bevy::render::settings::{Backends, InstanceFlags, WgpuFeatures, WgpuSettings};
use bevy::render::{Render, RenderApp, RenderPlugin, RenderSystems};
use bevy_egui::EguiPlugin;
use p2_bevy_host::P2EnginePlugins;
use p2_render::gpu::mesh_index::MeshIndexPlugin;

use super::{COMPILE_TIMEOUT, common, compiled, green_square, green_square_drawn};

const TURNS: usize = 9;

fn renders_on_its_own_thread(app: &App) -> bool {
    app.get_sub_app(RenderApp).is_none() && app.world().contains_resource::<RenderAppChannels>()
}

#[test]
#[ignore = "needs a GPU"]
fn the_games_plugin_set_compiles_and_draws_on_the_render_thread() {
    p2_bevy_host::play::init_script_stacks();
    let mut wgpu = WgpuSettings { backends: Some(Backends::VULKAN), disabled_features: Some(WgpuFeatures::PIPELINE_STATISTICS_QUERY), ..Default::default() };
    wgpu.instance_flags.remove(InstanceFlags::VALIDATION_INDIRECT_CALL);
    let mut app = App::new();
    common::offscreen_renderer(&mut app, |plugins| {
        plugins.set(RenderPlugin { render_creation: wgpu.into(), ..Default::default() }).add_after::<MeshPlugin>(MeshIndexPlugin).disable::<MeshPlugin>()
    });
    app.add_plugins((EguiPlugin::default(), P2EnginePlugins));
    let (sender, reports) = mpsc::channel();
    let start = Instant::now();
    let report = move |cache: Res<PipelineCache>, clusters: Res<GlobalClusterSettings>| {
        let ready = compiled(&cache, start.elapsed() >= COMPILE_TIMEOUT);
        let _ = sender.send((ready, clusters.gpu_clustering.is_none()));
    };
    app.sub_app_mut(RenderApp).add_systems(Render, report.in_set(RenderSystems::Cleanup));
    app.finish();
    app.cleanup();
    assert!(renders_on_its_own_thread(&app));
    app.update();
    let square = green_square(&mut app, DepthPrepass);

    let start = Instant::now();
    let mut last = None;
    let mut turns = 0_usize;
    while turns < TURNS {
        app.update();
        if let Some(exit) = app.should_exit() {
            panic!("the app ended after {turns} turns: {exit:?}");
        }
        assert!(renders_on_its_own_thread(&app));
        let mut settled = None;
        for (ready, cpu_clusters) in reports.try_iter() {
            assert!(cpu_clusters, "overlapping decals need stable cluster order on the render thread");
            settled = ready.filter(|_| ready == last);
            last = ready;
        }
        let shown = turns.is_multiple_of(2);
        let drawn = green_square_drawn(&mut app);
        if settled.is_some_and(|(render, compute)| render > 0 && compute > 0) && drawn == Some(shown) {
            turns += 1;
            app.world_mut().entity_mut(square).insert(if shown { Visibility::Hidden } else { Visibility::Inherited });
        }
        assert!(start.elapsed() < COMPILE_TIMEOUT, "turn {turns}: green square {drawn:?} instead of {shown}, compiled: {last:?}");
    }
}
