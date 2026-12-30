use std::collections::BTreeMap;

use bevy::app::{App, PluginGroup, Update};
use bevy::asset::Assets;
use bevy::ecs::prelude::{Children, Commands, Entity, IntoScheduleConfigs, Or, Res, ResMut, Resource, With};
use bevy::ecs::system::RunSystemOnce;
use bevy::image::Image;
use bevy::math::UVec2;
use bevy::mesh::Mesh;
use bevy::pbr::{MaterialExtension, SpecializedMaterialPipelineCache};
use bevy::prelude::{Transform, Visibility};
use bevy::render::RenderApp;
use bevy::render::render_resource::{
    BlendComponent, BlendFactor, BlendOperation, BlendState, CachedPipelineState, Face, PipelineCache, PipelineDescriptor, RenderPipelineDescriptor, TextureFormat,
};
use bevy::render::sync_world::MainEntity;
use bevy::shader::ShaderRef;
use p2_assets::{Blending, RenderState};
use p2_bevy_host::P2EnginePlugins;
use p2_bevy_host::play::PlaySystems;
use p2_handoff::{ObjectId, SlotPlan};
use p2_host::settings::{MODERN_GRAPHICS, Settings};
use p2_render::gpu::compiling::{CompilingPipelines, LoadHold};
use p2_render::world::blended::OpaqueDecals;
use p2_render::world::frame_facts::HudView;
use p2_render::world::scene::{MaterialImages, SectionView};
use p2_render::world::view::{ActorLook, ActorMaterials, HudCamera, MainView, OverlaySlot, SceneView, spawn_actor_sections};

use super::{SIZE, common, run_until_compiled, started_engine};

const DEPTH: f32 = -400.0;
const LIT: u8 = 60;

#[derive(Resource)]
struct Loading(bool);

fn follow_loading(loading: Res<Loading>, mut hold: ResMut<LoadHold>, pipelines: Res<CompilingPipelines>) {
    hold.0 = loading.0;
    pipelines.set_shown(!loading.0);
}

#[derive(Clone, Copy, Debug)]
enum Look {
    HudDarken,
    WorldAdditive,
}

impl Look {
    fn is_made_by(self, render: &RenderPipelineDescriptor, format: TextureFormat) -> bool {
        let ShaderRef::Handle(shader) = OpaqueDecals::fragment_shader() else { panic!("the blended material names no shader handle") };
        let (pass, src_factor, dst_factor, cull_mode, fogged) = match self {
            Self::HudDarken => ("P2_DARKEN", BlendFactor::Zero, BlendFactor::OneMinusSrc, Some(Face::Back), false),
            Self::WorldAdditive => ("P2_ADDITIVE", BlendFactor::One, BlendFactor::One, None, true),
        };
        let blend = BlendState {
            color: BlendComponent { src_factor, dst_factor, operation: BlendOperation::Add },
            alpha: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
        };
        let Some(fragment) = render.fragment.as_ref().filter(|fragment| fragment.shader == shader) else { return false };
        let [Some(target)] = &fragment.targets[..] else { return false };
        let [buffer] = &render.vertex.buffers[..] else { return false };
        buffer.array_stride == 32
            && buffer.attributes.iter().map(|attribute| (attribute.shader_location, attribute.offset)).eq([(0, 0), (1, 12), (2, 24)])
            && fragment.shader_defs.contains(&pass.into())
            && fragment.shader_defs.contains(&"DISTANCE_FOG".into()) == fogged
            && (target.format, target.blend) == (format, Some(blend))
            && (render.primitive.cull_mode, render.multisample.count) == (cull_mode, 1)
            && render.depth_stencil.as_ref().is_some_and(|depth| depth.depth_write_enabled == Some(false))
    }

    fn ready(self, app: &App, format: TextureFormat) -> BTreeMap<usize, usize> {
        let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
        let made = cache.pipelines().enumerate().filter(|(_, pipeline)| {
            matches!(pipeline.state, CachedPipelineState::Ok(_))
                && matches!(&pipeline.descriptor, PipelineDescriptor::RenderPipelineDescriptor(render) if self.is_made_by(render, format))
        });
        made.map(|(id, pipeline)| (id, pipeline.skipped_phase_items())).collect()
    }

    fn draw(self, app: &mut App) -> Entity {
        let (blending, darken, half, look, slot) = match self {
            Self::HudDarken => (Blending::Modulate, true, 100.0, ActorLook::Canvas, OverlaySlot(Some(0))),
            Self::WorldAdditive => (Blending::Additive, false, 300.0, ActorLook::Spawned, OverlaySlot(None)),
        };
        let state = RenderState { blending: Some(blending), darken, two_sided: !darken, unlit: true, ..Default::default() };
        let world = app.world_mut();
        let mesh = common::quad(half, DEPTH, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_UV_1).with_removed_attribute(Mesh::ATTRIBUTE_COLOR);
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let image = world.resource_mut::<Assets<Image>>().add(Image::default());
        let section = SectionView::textured(mesh, Some(MaterialImages { image, state, ..Default::default() }));
        let root = world.spawn((Transform::default(), Visibility::default())).id();
        world
            .run_system_once(move |mut commands: Commands, mut materials: ActorMaterials| {
                let actor = (ObjectId::from_index(1), slot);
                spawn_actor_sections(&mut commands, root, vec![section.clone()], Transform::default(), actor, (&mut materials, look), None, ());
            })
            .expect("the section is spawned");
        world.get::<Children>(root).expect("the drawn section")[0]
    }
}

fn check_blended_pipelines(settings: Settings, format: TextureFormat) {
    let looks = [Look::HudDarken, Look::WorldAdditive];
    let mut app = started_engine(P2EnginePlugins.build());
    assert!(looks.iter().all(|look| look.ready(&app, format).is_empty()), "something else makes these pipelines");
    app.insert_resource(settings).insert_resource(Loading(true)).add_systems(Update, follow_loading.after(PlaySystems::Tick));
    let world = app.world_mut();
    world.resource_mut::<MainView>().viewport = Some((UVec2::ZERO, UVec2::splat(SIZE)));
    let target = common::CapturedFrame::target(world, SIZE);
    let cameras: Vec<Entity> = world.query_filtered::<Entity, Or<(With<HudCamera>, With<SceneView>)>>().iter(world).collect();
    assert_eq!(cameras.len(), 2, "the engine spawns one scene camera and one HUD camera");
    for camera in cameras {
        world.entity_mut(camera).insert(target.clone());
    }
    run_until_compiled(&mut app, |app| match looks.iter().find(|look| look.ready(app, format).is_empty()) {
        Some(look) => Err(format!("the load screen made no {look:?} pipeline for {format:?}")),
        None => Ok(()),
    });
    let held = looks.map(|look| look.ready(&app, format));

    app.insert_resource(Loading(false));
    app.world_mut().resource_mut::<HudView>().overlays = vec![SlotPlan { fov: 90.0, clear_z: true }];
    let draws = looks.map(|look| look.draw(&mut app));
    run_until_compiled(&mut app, |app| {
        for ((look, held), draw) in looks.iter().zip(&held).zip(draws) {
            let world = app.sub_app(RenderApp).world();
            let views = world.resource::<SpecializedMaterialPipelineCache>();
            let used: Vec<usize> = views.values().filter_map(|view| view.get(&MainEntity::from(draw))).map(|id| id.id()).collect();
            for id in &used {
                assert!(held.contains_key(id), "{look:?} first asked for #{id} after the load screen, which made {held:?}");
            }
            assert_eq!(&look.ready(app, format), held, "{look:?} gained a pipeline or skipped a draw after the load screen");
            if used.is_empty() {
                return Err(format!("{look:?} is not queued"));
            }
        }
        let frame = common::CapturedFrame::take(app.world_mut()).ok_or("no picture")?;
        let pixel = |x: u32| &frame[((SIZE / 2 * SIZE + x) * 4) as usize..][..3];
        let (dark, lit) = (pixel(SIZE / 2), pixel(SIZE * 3 / 4));
        if lit.iter().zip(dark).all(|(&lit, &dark)| lit > LIT && dark < lit / 2) { Ok(()) } else { Err(format!("lit {lit:?}, darkened {dark:?}")) }
    });
}

#[test]
#[ignore = "needs a GPU"]
fn blended_effects_draw_with_the_pipelines_made_under_the_load_screen() {
    let modern = Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() });
    check_blended_pipelines(Settings::default(), TextureFormat::Rgba8UnormSrgb);
    check_blended_pipelines(modern, TextureFormat::Rgba16Float);
}
