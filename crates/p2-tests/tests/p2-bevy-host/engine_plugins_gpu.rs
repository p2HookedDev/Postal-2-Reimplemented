mod common;
#[path = "engine_plugins_gpu/blended.rs"]
mod blended;
#[path = "engine_plugins_gpu/carried.rs"]
mod carried;
#[path = "engine_plugins_gpu/distant.rs"]
mod distant;
#[path = "engine_plugins_gpu/heat.rs"]
mod heat;
#[path = "engine_plugins_gpu/menu.rs"]
mod menu;
#[path = "engine_plugins_gpu/opaque.rs"]
mod opaque;
#[path = "engine_plugins_gpu/particle_warm.rs"]
mod particle_warm;
#[path = "engine_plugins_gpu/threaded.rs"]
mod threaded;
#[path = "engine_plugins_gpu/translucent.rs"]
mod translucent;

use std::time::{Duration, Instant};

use bevy::app::{App, PluginGroup, PluginGroupBuilder};
use bevy::asset::{Assets, Handle};
use bevy::camera::{Camera, Camera3d, ClearColorConfig};
use bevy::color::Color;
use bevy::ecs::prelude::Entity;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::prelude::Transform;
use bevy::render::RenderApp;
use bevy::render::render_resource::{CachedPipelineState, ComputePipelineDescriptor, Pipeline, PipelineCache, PipelineDescriptor};
use bevy::render::view::{DebandDither, Msaa, Tonemapping};
use bevy::shader::{Shader, ShaderCacheError};
use bevy_egui::EguiPlugin;
use p2_bevy_host::P2EnginePlugins;
use p2_host::settings::DisplayPlugin;
use p2_render::post::gamma::GammaPlugin;
use p2_render::modern::ModernGraphicsPlugin;

const SIZE: u32 = 64;
const COMPILE_TIMEOUT: Duration = Duration::from_secs(120);
const DITHER: &str = "VISIBILITY_RANGE_DITHER";

fn compiled(cache: &PipelineCache, timed_out: bool) -> Option<(usize, usize)> {
    let (mut render, mut compute) = (0, 0);
    let mut pending = false;
    for pipeline in cache.pipelines() {
        let name = || {
            let label = match &pipeline.descriptor {
                PipelineDescriptor::RenderPipelineDescriptor(render) => &render.label,
                PipelineDescriptor::ComputePipelineDescriptor(compute) => &compute.label,
                PipelineDescriptor::MeshPipelineDescriptor(mesh) => &mesh.label,
            };
            format!("{} from {}", label.as_deref().unwrap_or("unnamed"), pipeline.requested_by)
        };
        match &pipeline.state {
            CachedPipelineState::Ok(made) => {
                assert!(pipeline.timings().is_some(), "{} is ready without a finished compile job", name());
                match made {
                    Pipeline::ComputePipeline(_) => compute += 1,
                    Pipeline::RenderPipeline(_) | Pipeline::MeshPipeline(_) => render += 1,
                }
            }
            CachedPipelineState::Err(error @ (ShaderCacheError::ProcessShaderError(_) | ShaderCacheError::CreateShaderModule(_))) => {
                panic!("{} failed: {error}", name())
            }
            state if timed_out => panic!("{} never finished: {state:?}", name()),
            _ => pending = true,
        }
    }
    (!pending).then_some((render, compute))
}

fn run_until_compiled(app: &mut App, mut check: impl FnMut(&mut App) -> Result<(), String>) -> (usize, usize) {
    let start = Instant::now();
    let mut last = None;
    loop {
        app.update();
        let timed_out = start.elapsed() >= COMPILE_TIMEOUT;
        let ready = compiled(app.sub_app(RenderApp).world().resource::<PipelineCache>(), timed_out);
        let checked = check(app);
        if checked.is_ok() && ready == last && let Some(counts) = ready {
            return counts;
        }
        last = ready;
        assert!(!timed_out, "{checked:?}, compiled: {ready:?}");
    }
}

fn hold_shader(app: &mut App) -> Handle<Shader> {
    let late = app.world().resource::<Assets<Shader>>().reserve_handle();
    app.sub_app(RenderApp)
        .world()
        .resource::<PipelineCache>()
        .queue_compute_pipeline(ComputePipelineDescriptor { label: Some("held back by the test".into()), shader: late.clone(), ..Default::default() });
    late
}

fn release_shader(app: &mut App, late: Handle<Shader>) {
    let shader = Shader::from_wgsl("@compute @workgroup_size(1) fn main() {}", "late.wgsl");
    app.world_mut().resource_mut::<Assets<Shader>>().insert(&late, shader).expect("a reserved shader handle");
}

fn started_engine(engine: PluginGroupBuilder) -> App {
    p2_bevy_host::play::init_script_stacks();
    let mut app = App::new();
    common::headless_renderer(&mut app);
    app.add_plugins((EguiPlugin::default(), engine));
    app.finish();
    app.cleanup();
    app.update();
    app
}

fn capture_game_view(world: &mut bevy::ecs::world::World) {
    use bevy::ecs::prelude::{Or, With};
    use bevy::math::UVec2;
    use p2_render::world::view::{HudCamera, MainView, SceneView};

    world.resource_mut::<MainView>().viewport = Some((UVec2::ZERO, UVec2::splat(SIZE)));
    let target = common::CapturedFrame::target(world, SIZE);
    let cameras: Vec<Entity> = world.query_filtered::<Entity, Or<(With<HudCamera>, With<SceneView>)>>().iter(world).collect();
    assert_eq!(cameras.len(), 2, "the engine spawns one scene camera and one HUD camera");
    for camera in cameras {
        world.entity_mut(camera).insert(target.clone());
    }
}

fn green_square(app: &mut App, camera: impl bevy::ecs::bundle::Bundle) -> Entity {
    let world = app.world_mut();
    let target = common::CapturedFrame::target(world, SIZE);
    let square = world.resource_mut::<Assets<Mesh>>().add(common::quad(1.0, -5.0, [1.0; 4]));
    let green = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial { base_color: Color::srgb(0.0, 1.0, 0.0), unlit: true, ..Default::default() });
    world.spawn((
        Camera3d::default(),
        camera,
        Camera { clear_color: ClearColorConfig::Custom(Color::srgb(0.0, 0.0, 1.0)), ..Default::default() },
        target,
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
    ));
    world.spawn((Mesh3d(square), MeshMaterial3d(green), Transform::default())).id()
}

fn green_square_drawn(app: &mut App) -> Option<bool> {
    let middle = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
    let frame = common::CapturedFrame::take(app.world_mut())?;
    assert_eq!(frame.len(), (SIZE * SIZE * 4) as usize);
    let blue = |rgb: &[u8]| rgb[0] < 50 && rgb[1] < 50 && rgb[2] > 200;
    if !blue(&frame) {
        return None;
    }
    let centre = &frame[middle..];
    if blue(centre) {
        Some(false)
    } else {
        (centre[0] < 50 && centre[1] > 200 && centre[2] < 50).then_some(true)
    }
}

fn run_frames(engine: PluginGroupBuilder) {
    let mut app = started_engine(engine);
    green_square(&mut app, ());
    let (render, compute) = run_until_compiled(&mut app, |app| {
        if green_square_drawn(app) == Some(true) { Ok(()) } else { Err("no green square".to_owned()) }
    });
    assert!(render > 0 && compute > 0, "compiled {render} render and {compute} compute pipelines");
}

#[test]
#[ignore = "needs a GPU"]
fn the_games_plugin_set_builds_and_runs_frames() {
    run_frames(P2EnginePlugins.build());
}

#[test]
#[ignore = "needs a GPU"]
fn the_viewers_plugin_set_builds_and_runs_frames() {
    run_frames(P2EnginePlugins.build().disable::<DisplayPlugin>().disable::<GammaPlugin>().disable::<ModernGraphicsPlugin>());
}
