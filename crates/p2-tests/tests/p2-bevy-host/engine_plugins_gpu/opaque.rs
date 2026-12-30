use std::collections::BTreeSet;

use bevy::app::{App, PluginGroup, Update};
use bevy::asset::Assets;
use bevy::camera::Camera;
use bevy::ecs::prelude::{Children, Commands, Entity, IntoScheduleConfigs, Res, ResMut, Resource, With};
use bevy::ecs::system::RunSystemOnce;
use bevy::image::Image;
use bevy::math::Vec3;
use bevy::mesh::Mesh;
use bevy::pbr::{MeshMaterial3d, SpecializedMaterialPipelineCache, SpecializedPrepassMaterialPipelineCache, StandardMaterial};
use bevy::prelude::{GlobalTransform, Transform, Visibility};
use bevy::render::RenderApp;
use bevy::render::render_resource::{CachedPipeline, Face, PipelineCache, PipelineDescriptor, RenderPipelineDescriptor, TextureFormat};
use bevy::render::sync_world::MainEntity;
use p2_bevy_host::P2EnginePlugins;
use p2_bevy_host::play::PlaySystems;
use p2_handoff::ObjectId;
use p2_host::settings::{MODERN_GRAPHICS, Settings};
use p2_render::gpu::compiling::{CompilingPipelines, LoadHold};
use p2_render::world::frame_facts::FrameFacts;
use p2_render::world::scene::{MaterialImages, SectionView};
use p2_render::world::view::{ActorLook, ActorMaterials, ActorModel, MainViewSystems, OverlaySlot, SceneView, spawn_actor_sections};

use super::{DITHER, SIZE, common, run_until_compiled, started_engine};

const DEPTH: f32 = -400.0;
const CULL_DISTANCE: f32 = 1000.0;
const STRIDE: u64 = 32;
const BRIGHT: u8 = 150;
const QUIET_FRAMES: usize = 10;
const LOOKS: [Look; 2] = [Look::Plain, Look::Fading];

#[derive(Resource)]
struct Loading(bool);

fn follow_loading(loading: Res<Loading>, mut hold: ResMut<LoadHold>, pipelines: Res<CompilingPipelines>, mut facts: ResMut<FrameFacts>) {
    hold.0 = loading.0;
    pipelines.set_shown(!loading.0);
    (facts.in_play, facts.eye_to_view_target) = (true, Some(0.0));
    facts.cull_distances.insert(Look::Fading.actor(), CULL_DISTANCE);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Plain,
    Fading,
}

#[derive(Clone, Copy, Debug)]
enum Pass {
    Color,
    Prepass,
}

impl Look {
    fn actor(self) -> ObjectId {
        ObjectId::from_index(match self {
            Self::Plain => 1,
            Self::Fading => 2,
        })
    }

    fn place(self) -> Vec3 {
        Vec3::new(if self == Self::Plain { -150.0 } else { 150.0 }, 0.0, DEPTH)
    }

    fn channel(self) -> usize {
        match self {
            Self::Plain => 0,
            Self::Fading => 1,
        }
    }

    fn is_shown_by(self, pixel: [u8; 3]) -> bool {
        let own = pixel[self.channel()];
        own > BRIGHT && (0..3).all(|other| other == self.channel() || pixel[other] < own / 2)
    }

    fn draw(self, app: &mut App) -> Entity {
        let world = app.world_mut();
        let mesh = common::quad(100.0, 0.0, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_UV_1).with_removed_attribute(Mesh::ATTRIBUTE_COLOR);
        assert_eq!(mesh.get_vertex_size(), STRIDE);
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let mut texel = vec![0, 0, 0, 255];
        texel[self.channel()] = 255;
        let image = world.resource_mut::<Assets<Image>>().add(Image { data: Some(texel), ..Default::default() });
        let section = SectionView::textured(mesh, Some(MaterialImages { image, ..Default::default() }));
        let root = world.spawn((ActorModel(self.actor()), Transform::default(), Visibility::default())).id();
        world
            .run_system_once(move |mut commands: Commands, mut materials: ActorMaterials| {
                let (at, actor) = (Transform::from_translation(self.place()), (self.actor(), OverlaySlot(None)));
                spawn_actor_sections(&mut commands, root, vec![section.clone()], at, actor, (&mut materials, ActorLook::Spawned), None, ());
            })
            .expect("the section is spawned");
        let draw = world.get::<Children>(root).expect("the drawn section")[0];
        assert!(world.get::<MeshMaterial3d<StandardMaterial>>(draw).is_some(), "{self:?} is no standard material draw");
        draw
    }

    fn is_drawn_by(self, render: &RenderPipelineDescriptor, pass: Pass, modern: bool) -> bool {
        let defines = |name: &'static str| render.vertex.shader_defs.contains(&name.into());
        stride(render) == Some(STRIDE)
            && render.primitive.cull_mode == Some(Face::Back)
            && defines(DITHER) == (modern && self == Self::Fading)
            && match pass {
                Pass::Color => opaque_format(render) == Some(scene_format(modern)),
                Pass::Prepass => defines("PREPASS_PIPELINE"),
            }
    }
}

fn scene_format(modern: bool) -> TextureFormat {
    if modern { TextureFormat::Rgba16Float } else { TextureFormat::Rgba8UnormSrgb }
}

fn stride(render: &RenderPipelineDescriptor) -> Option<u64> {
    render.vertex.buffers.first().map(|buffer| buffer.array_stride)
}

fn opaque_format(render: &RenderPipelineDescriptor) -> Option<TextureFormat> {
    let target = render.fragment.as_ref()?.targets.first()?.as_ref()?;
    target.blend.is_none().then_some(target.format)
}

fn render_descriptor(pipeline: &CachedPipeline) -> Option<&RenderPipelineDescriptor> {
    match &pipeline.descriptor {
        PipelineDescriptor::RenderPipelineDescriptor(render) => Some(render),
        _ => None,
    }
}

fn pipelines(app: &App) -> impl Iterator<Item = &CachedPipeline> {
    app.sub_app(RenderApp).world().resource::<PipelineCache>().pipelines()
}

fn used_by(app: &App, draw: Entity) -> [(Pass, BTreeSet<usize>); 2] {
    let world = app.sub_app(RenderApp).world();
    let draw = MainEntity::from(draw);
    let color = world.resource::<SpecializedMaterialPipelineCache>().values().filter_map(|view| view.get(&draw)).map(|id| id.id());
    let prepass = world.resource::<SpecializedPrepassMaterialPipelineCache>().values().filter_map(|view| view.get(&draw)).map(|(_, id, _)| id.id());
    [(Pass::Color, color.collect()), (Pass::Prepass, prepass.collect())]
}

fn pixels(app: &mut App) -> Option<[[u8; 3]; 2]> {
    let world = app.world_mut();
    let frame = common::CapturedFrame::take(world)?;
    let (camera, eye) = world.query_filtered::<(&Camera, &GlobalTransform), With<SceneView>>().single(world).expect("one scene camera");
    Some(LOOKS.map(|look| {
        let at = camera.world_to_viewport(eye, look.place()).expect("the draw is on the screen").as_uvec2();
        let start = ((at.y * SIZE + at.x) * 4) as usize;
        [frame[start], frame[start + 1], frame[start + 2]]
    }))
}

fn check_opaque_pipelines(settings: Settings) {
    let modern = settings.modern_graphics();
    let mut app = started_engine(P2EnginePlugins.build());
    app.insert_resource(settings).insert_resource(Loading(true));
    app.add_systems(Update, follow_loading.after(PlaySystems::Tick).before(MainViewSystems::Camera));
    super::capture_game_view(app.world_mut());

    let (mut made, mut quiet, mut empty) = (0, 0, None);
    run_until_compiled(&mut app, |app| {
        empty = pixels(app).or(empty);
        let now = pipelines(app).count();
        quiet = if now == made { quiet + 1 } else { 0 };
        made = now;
        let prepared = pipelines(app).filter_map(render_descriptor).any(|render| stride(render) == Some(STRIDE) && opaque_format(render) == Some(scene_format(modern)));
        if prepared && quiet >= QUIET_FRAMES && empty.is_some() { Ok(()) } else { Err(format!("under the load screen: prepared {prepared}, quiet for {quiet} frames, picture {empty:?}")) }
    });
    assert!(empty.is_some_and(|places| places.iter().flatten().all(|&channel| channel < BRIGHT / 2)), "the empty scene is already bright: {empty:?}");
    let dithered = pipelines(&app).filter_map(render_descriptor).filter(|render| render.vertex.shader_defs.contains(&DITHER.into())).count();
    assert_eq!(dithered > 0, modern, "the load screen requested {dithered} distance fade pipelines with Modern set to {modern}");
    let held: Vec<usize> = pipelines(&app).map(CachedPipeline::skipped_phase_items).collect();

    app.insert_resource(Loading(false));
    let draws = LOOKS.map(|look| look.draw(&mut app));
    run_until_compiled(&mut app, |app| {
        let (mut late, mut unlike) = (Vec::new(), Vec::new());
        for (look, draw) in LOOKS.into_iter().zip(draws) {
            for (pass, used) in used_by(app, draw) {
                if used.is_empty() {
                    unlike.push(format!("{look:?} {pass:?} is not queued"));
                }
                for id in used {
                    let pipeline = pipelines(app).nth(id).expect("a cached pipeline");
                    let (before, now) = (held.get(id), pipeline.skipped_phase_items());
                    if before != Some(&now) {
                        late.push(format!("{look:?} {pass:?} #{id}: {now} skips, {before:?} under the load screen"));
                    }
                    if !render_descriptor(pipeline).is_some_and(|render| look.is_drawn_by(render, pass, modern)) {
                        unlike.push(format!("{look:?} {pass:?} #{id} is another variant"));
                    }
                }
            }
        }
        assert!(late.is_empty(), "modern {modern}: opaque draws waited for pipelines after the load screen: {late:#?}");
        let shown = pixels(app);
        if unlike.is_empty() && shown.is_some_and(|places| LOOKS.into_iter().zip(places).all(|(look, pixel)| look.is_shown_by(pixel))) { Ok(()) } else { Err(format!("drawn {shown:?}, {unlike:?}")) }
    });
}

#[test]
#[ignore = "needs a GPU"]
fn classic_opaque_draws_reuse_the_pipelines_made_under_the_load_screen() {
    check_opaque_pipelines(Settings::default());
}

#[test]
#[ignore = "needs a GPU"]
fn modern_opaque_draws_reuse_the_pipelines_made_under_the_load_screen() {
    check_opaque_pipelines(Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() }));
}
