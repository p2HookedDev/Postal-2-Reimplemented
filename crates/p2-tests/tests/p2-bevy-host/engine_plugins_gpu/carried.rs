#[path = "../../p2-render/common/skinned.rs"]
mod skinned;

use std::time::Instant;

use bevy::app::{App, PluginGroup, PostUpdate};
use bevy::asset::Assets;
use bevy::camera::Camera;
use bevy::ecs::prelude::{Entity, Res, With};
use bevy::mesh::Mesh;
use bevy::pbr::{MaterialExtension, StandardMaterial};
use bevy::render::RenderApp;
use bevy::render::render_resource::{ComputePipelineDescriptor, PipelineCache, PipelineDescriptor, RenderPipelineDescriptor, TextureFormat};
use bevy::shader::{Shader, ShaderDefVal, ShaderRef};
use p2_bevy_host::P2EnginePlugins;
use p2_host::settings::{MODERN_GRAPHICS, Settings};
use p2_render::gpu::compiling::CompilingPipelines;
use p2_render::lighting::actor_light::{ActorLitMaterial, HardwareLighting};
use p2_render::world::view::HudCamera;

use super::{COMPILE_TIMEOUT, SIZE, common, compiled, started_engine};

const DEPTH_LABEL: &str = "hud_slot_depth";
const MAY_DISCARD: &str = "MAY_DISCARD";
const HELD_FRAMES: usize = 8;

#[derive(Default)]
struct Requested {
    opaque: Vec<RenderPipelineDescriptor>,
    masked: Vec<RenderPipelineDescriptor>,
    depth: Vec<RenderPipelineDescriptor>,
}

impl Requested {
    fn has_depth_for_newest_color(&self) -> bool {
        self.opaque
            .last()
            .is_some_and(|color| self.depth.contains(&RenderPipelineDescriptor { label: Some(DEPTH_LABEL.into()), fragment: None, ..color.clone() }))
    }
}

fn defines(defs: &[ShaderDefVal], name: &'static str) -> bool {
    defs.contains(&name.into())
}

fn requested(app: &App, stride: u64) -> Requested {
    let ShaderRef::Handle(actor_shader) = HardwareLighting::fragment_shader() else { panic!("the actor material names no shader handle") };
    let mut found = Requested::default();
    for pipeline in app.sub_app(RenderApp).world().resource::<PipelineCache>().pipelines() {
        let PipelineDescriptor::RenderPipelineDescriptor(render) = &pipeline.descriptor else { continue };
        let same_layout = render.vertex.buffers.first().is_some_and(|buffer| buffer.array_stride == stride);
        if !same_layout || !defines(&render.vertex.shader_defs, "SKINNED") {
            continue;
        }
        let group = match &render.fragment {
            None if render.label.as_deref() == Some(DEPTH_LABEL) => &mut found.depth,
            Some(fragment) if fragment.shader == actor_shader && defines(&fragment.shader_defs, "OVERLAY_ACTOR") => {
                if defines(&fragment.shader_defs, MAY_DISCARD) { &mut found.masked } else { &mut found.opaque }
            }
            _ => continue,
        };
        group.push((**render).clone());
    }
    found
}

fn without_discard(mut color: RenderPipelineDescriptor) -> RenderPipelineDescriptor {
    let discard = ShaderDefVal::from(MAY_DISCARD);
    color.vertex.shader_defs.retain(|def| *def != discard);
    if let Some(fragment) = &mut color.fragment {
        fragment.shader_defs.retain(|def| *def != discard);
    }
    color
}

fn run_until(app: &mut App, stride: u64, wanted: &str, done: impl Fn(&Requested) -> bool) -> Requested {
    let start = Instant::now();
    loop {
        app.update();
        let timed_out = start.elapsed() >= COMPILE_TIMEOUT;
        if compiled(app.sub_app(RenderApp).world().resource::<PipelineCache>(), timed_out).is_none() {
            continue;
        }
        let found = requested(app, stride);
        if done(&found) {
            return found;
        }
        if timed_out {
            let world = app.world_mut();
            let target = world.query_filtered::<&Camera, With<HudCamera>>().single(world).map(Camera::physical_target_size);
            panic!(
                "{wanted} never came: {} opaque, {} masked and {} depth pipelines, HUD target {target:?}",
                found.opaque.len(),
                found.masked.len(),
                found.depth.len()
            );
        }
    }
}

fn check_carried_pipelines(settings: Settings, format: TextureFormat) {
    let mut app = started_engine(P2EnginePlugins.build());
    let section = skinned::skinned_section();
    let stride = section.get_vertex_size();
    let before = requested(&app, stride);
    assert!(before.opaque.is_empty() && before.masked.is_empty() && before.depth.is_empty());

    let world = app.world_mut();
    world.insert_resource(settings);
    let target = common::CapturedFrame::target(world, SIZE);
    let hud = world.query_filtered::<Entity, With<HudCamera>>().single(world).expect("the engine spawns one HUD camera");
    world.entity_mut(hud).insert(target);
    let _section = world.resource_mut::<Assets<Mesh>>().add(section);
    let _look = world
        .resource_mut::<Assets<ActorLitMaterial>>()
        .add(ActorLitMaterial { base: StandardMaterial::default(), extension: HardwareLighting::default() });
    let warmed = run_until(&mut app, stride, "the opaque colour and its depth pipeline", Requested::has_depth_for_newest_color);
    let opaque = warmed.opaque.last().cloned().expect("an opaque colour pipeline");
    let target = opaque.fragment.as_ref().and_then(|stage| stage.targets.first()).and_then(Option::as_ref);
    assert_eq!(target.map(|target| target.format), Some(format), "the warmed HUD must use the active camera format");

    let late = app.world().resource::<Assets<Shader>>().reserve_handle();
    app.sub_app(RenderApp)
        .world()
        .resource::<PipelineCache>()
        .queue_compute_pipeline(ComputePipelineDescriptor { label: Some("held back by the test".into()), shader: late.clone(), ..Default::default() });
    app.update();
    assert!(requested(&app, stride).masked.is_empty(), "the masked colour was requested under the load screen");

    app.add_systems(PostUpdate, |pipelines: Res<CompilingPipelines>| pipelines.set_shown(true));
    for frame in 0..HELD_FRAMES {
        assert_ne!(app.world().resource::<CompilingPipelines>().count(), 0, "frame {frame}");
        app.update();
        assert!(requested(&app, stride).masked.is_empty(), "the masked colour did not wait for the backlog on frame {frame}");
    }

    let shader = Shader::from_wgsl("@compute @workgroup_size(1) fn main() {}", "late.wgsl");
    app.world_mut().resource_mut::<Assets<Shader>>().insert(&late, shader).expect("a reserved shader handle");
    let shown = run_until(&mut app, stride, "the masked colour", |found| !found.masked.is_empty());
    assert!(shown.masked.into_iter().map(without_discard).eq([opaque]), "the masked colour differs from the warmed one by more than its discard");
}

#[test]
#[ignore = "needs a GPU"]
fn the_hud_prepares_skinned_colour_and_depth_before_reveal_and_defers_the_masked_variant() {
    let modern = Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() });
    check_carried_pipelines(Settings::default(), TextureFormat::Rgba8UnormSrgb);
    check_carried_pipelines(modern, TextureFormat::Rgba16Float);
}
