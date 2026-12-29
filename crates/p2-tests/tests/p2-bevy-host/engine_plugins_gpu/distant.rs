use std::collections::{BTreeMap, BTreeSet};

use bevy::app::{App, PluginGroup};
use bevy::asset::Assets;
use bevy::camera::Camera;
use bevy::color::Color;
use bevy::ecs::prelude::{ChildOf, Entity, With};
use bevy::material::AlphaMode;
use bevy::math::{UVec2, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MaterialExtension, MeshMaterial3d, SpecializedMaterialPipelineCache, SpecializedPrepassMaterialPipelineCache, StandardMaterial};
use bevy::prelude::{GlobalTransform, Transform, Visibility};
use bevy::render::RenderApp;
use bevy::render::render_resource::{BlendState, CachedPipeline, Face, PipelineCache, PipelineDescriptor, RenderPipelineDescriptor, TextureFormat};
use bevy::render::sync_world::MainEntity;
use bevy::shader::{ShaderDefVal, ShaderRef};
use p2_handoff::ObjectId;
use p2_host::settings::{MODERN_GRAPHICS, Settings};
use p2_render::P2RenderPlugins;
use p2_render::gpu::compiling::{CompilingPipelines, LoadHold};
use p2_render::world::frame_facts::FrameFacts;
use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
use p2_render::world::view::{ActorModel, MainView, SceneView};

use super::{SIZE, common, run_until_compiled, started_engine};

const CULL_DISTANCE: f32 = 1000.0;
const FAR: f32 = 1200.0;
const NEAR: f32 = 700.0;
const PLACES: [f32; 3] = [-300.0, 0.0, 300.0];
const VISIBLE: u8 = 60;
const BRIGHTER_THAN_BLOOM: u8 = 150;
const GREEN: usize = 1;
const VERTEX_COLORS: &str = "VERTEX_COLORS";
const DITHER: &str = "VISIBILITY_RANGE_DITHER";
const MAY_DISCARD: &str = "MAY_DISCARD";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Opaque,
    Cutout,
    Premultiplied,
}

impl Look {
    fn base(self) -> StandardMaterial {
        let (base_color, alpha_mode, cull_mode) = match self {
            Self::Opaque => (Color::srgb(1.0, 0.0, 0.0), AlphaMode::Opaque, Some(Face::Back)),
            Self::Cutout => (Color::srgb(0.0, 1.0, 0.0), AlphaMode::Mask(0.5), None),
            Self::Premultiplied => (Color::srgba(0.0, 0.0, 1.0, 0.5), AlphaMode::Premultiplied, Some(Face::Back)),
        };
        StandardMaterial { base_color, alpha_mode, cull_mode, double_sided: cull_mode.is_none(), unlit: true, ..Default::default() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Graphics {
    Classic,
    Modern,
}

impl Graphics {
    fn settings(self) -> Settings {
        match self {
            Self::Classic => Settings::default(),
            Self::Modern => Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() }),
        }
    }
}

fn fragment_defines(render: &RenderPipelineDescriptor, name: &'static str) -> bool {
    render.fragment.as_ref().is_some_and(|fragment| fragment.shader_defs.contains(&ShaderDefVal::from(name)))
}

fn fading_looks(app: &App, stride: u64) -> BTreeMap<usize, Look> {
    let ShaderRef::Handle(shader) = DynamicLit::fragment_shader() else { panic!("the mesh material names no shader handle") };
    let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
    cache.pipelines().enumerate().filter_map(|(id, pipeline)| {
        let PipelineDescriptor::RenderPipelineDescriptor(render) = &pipeline.descriptor else { return None };
        let fragment = render.fragment.as_ref().filter(|fragment| fragment.shader == shader)?;
        if render.vertex.buffers.first()?.array_stride != stride || !fragment_defines(render, DITHER) {
            return None;
        }
        let target = fragment.targets.first()?.as_ref()?;
        let look = match (target.blend, render.primitive.cull_mode, fragment_defines(render, MAY_DISCARD)) {
            (None, Some(Face::Back), false) => Look::Opaque,
            (None, None, true) => Look::Cutout,
            (Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING), Some(Face::Back), false) => Look::Premultiplied,
            other => panic!("unexpected fading pipeline {id}: {other:?}"),
        };
        Some((id, look))
    }).collect()
}

fn pipelines_of(app: &App, prop: Entity) -> (BTreeSet<usize>, BTreeSet<usize>) {
    let world = app.sub_app(RenderApp).world();
    let prop = MainEntity::from(prop);
    let color = world.resource::<SpecializedMaterialPipelineCache>().values().filter_map(|view| view.get(&prop)).map(|id| id.id());
    let prepass = world.resource::<SpecializedPrepassMaterialPipelineCache>().values().filter_map(|view| view.get(&prop)).map(|(_, id, _)| id.id());
    (color.collect(), prepass.collect())
}

fn pipeline(app: &App, id: usize) -> &CachedPipeline {
    app.sub_app(RenderApp).world().resource::<PipelineCache>().pipelines().nth(id).expect("a cached pipeline")
}

fn render_descriptor(app: &App, id: usize) -> &RenderPipelineDescriptor {
    let PipelineDescriptor::RenderPipelineDescriptor(render) = &pipeline(app, id).descriptor else { panic!("#{id} is no render pipeline") };
    render
}

fn depth_write(render: &RenderPipelineDescriptor) -> Option<bool> {
    render.depth_stencil.as_ref().expect("a depth state").depth_write_enabled
}

fn main_channels(app: &mut App, least: u8) -> Option<[Option<usize>; 3]> {
    let world = app.world_mut();
    let frame = common::CapturedFrame::take(world)?;
    let (camera, eye) = world.query_filtered::<(&Camera, &GlobalTransform), With<SceneView>>().single(world).expect("one scene camera");
    Some(PLACES.map(|place| {
        let at = camera.world_to_viewport(eye, Vec3::X * place).expect("the prop is on the screen").as_uvec2();
        let pixel = &frame[((at.y * SIZE + at.x) * 4) as usize..][..3];
        (0..3).find(|&channel| pixel[channel] > least && (0..3).all(|other| other == channel || pixel[other] < pixel[channel] / 2))
    }))
}

fn distant_props<const N: usize>(mesh: Mesh, looks: [Look; N]) -> (App, Entity, [Entity; N]) {
    let mut app = started_engine(P2RenderPlugins.build());
    let stride = mesh.get_vertex_size();
    let actor = ObjectId::from_index(1);

    let world = app.world_mut();
    world.insert_resource(Graphics::Modern.settings());
    world.insert_resource(LoadHold(true));
    world.resource_mut::<MainView>().viewport = Some((UVec2::ZERO, UVec2::splat(SIZE)));
    let mut facts = world.resource_mut::<FrameFacts>();
    (facts.in_play, facts.eye_to_view_target) = (true, Some(0.0));
    facts.cull_distances.insert(actor, CULL_DISTANCE);
    let target = common::CapturedFrame::target(world, SIZE);
    let eye = world.query_filtered::<Entity, With<SceneView>>().single(world).expect("one scene camera");
    world.entity_mut(eye).insert((target, SceneView { position: Vec3::Z * FAR, ..Default::default() }));
    run_until_compiled(&mut app, |app| main_channels(app, VISIBLE).map(|_| ()).ok_or_else(|| "no frame of the empty scene".to_owned()));
    assert!(fading_looks(&app, stride).is_empty(), "something else makes these pipelines");

    let world = app.world_mut();
    let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
    let root = world.spawn((ActorModel(actor), Transform::default(), Visibility::default())).id();
    let mut places = PLACES.into_iter();
    let props = looks.map(|look| {
        let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base: look.base(), extension: DynamicLit::default() });
        let at = Transform::from_xyz(places.next().expect("a place for each prop"), 0.0, 0.0);
        world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material), at, ChildOf(root))).id()
    });
    (app, eye, props)
}

struct Held {
    looks: BTreeMap<usize, Look>,
    skipped: Vec<usize>,
}

impl Held {
    fn check_reused(&self, app: &App, look: Look, (color, prepass): &(BTreeSet<usize>, BTreeSet<usize>)) {
        assert!(color.iter().all(|id| self.looks.get(id) == Some(&look)), "{look:?} used {color:?} after warming {:?}", self.looks);
        for &id in color.iter().chain(prepass) {
            let before = self.skipped.get(id).unwrap_or_else(|| panic!("{look:?} first asked for #{id} after the load hold"));
            assert_eq!(pipeline(app, id).skipped_phase_items(), *before, "{look:?} skipped draws of #{id} after the load hold");
        }
    }
}

fn settle_under_the_hold(app: &mut App, stride: u64, props: &[Entity], wanted: &[Look]) -> Held {
    run_until_compiled(app, |app| {
        let frame = distant_frame(app, props);
        let looks = fading_looks(app, stride);
        if frame.is_some() && wanted.iter().all(|look| looks.values().any(|made| made == look)) {
            Ok(())
        } else {
            Err(format!("wanted {wanted:?} for stride {stride}, warmed {looks:?}, frame {frame:?}"))
        }
    });
    let looks = fading_looks(app, stride);
    let skipped = app.sub_app(RenderApp).world().resource::<PipelineCache>().pipelines().map(CachedPipeline::skipped_phase_items).collect();
    Held { looks, skipped }
}

fn colored_cutout_prepass(render: &RenderPipelineDescriptor, graphics: Graphics) -> bool {
    render.vertex.buffers.first().is_some_and(|buffer| buffer.array_stride == 48)
        && ["PREPASS_PIPELINE", VERTEX_COLORS, MAY_DISCARD].iter().all(|&name| fragment_defines(render, name))
        && fragment_defines(render, DITHER) == (graphics == Graphics::Modern)
        && depth_write(render) == Some(true)
}

fn distant_frame(app: &mut App, props: &[Entity]) -> Option<[Option<usize>; 3]> {
    for &prop in props {
        let (color, prepass) = pipelines_of(app, prop);
        assert!(color.is_empty() && prepass.is_empty(), "a distant prop was queued for drawing");
    }
    let frame = main_channels(app, VISIBLE);
    assert!(frame.is_none_or(|channels| channels == [None; 3]), "a distant prop is on the screen: {frame:?}");
    frame
}

fn approach(app: &mut App, eye: Entity) {
    let world = app.world_mut();
    world.insert_resource(LoadHold(false));
    world.resource::<CompilingPipelines>().set_shown(true);
    world.get_mut::<SceneView>(eye).expect("the scene view").position = Vec3::Z * NEAR;
}

fn check_colored_cutout(app: &App, graphics: Graphics, color: &BTreeSet<usize>, prepass: &BTreeSet<usize>) {
    let modern = graphics == Graphics::Modern;
    let format = if modern { TextureFormat::Rgba16Float } else { TextureFormat::Rgba8UnormSrgb };
    for &id in color {
        let render = render_descriptor(app, id);
        let buffer = render.vertex.buffers.first().expect("a vertex buffer");
        let attributes: Vec<_> = buffer.attributes.iter().map(|attribute| (attribute.shader_location, attribute.offset)).collect();
        assert_eq!((buffer.array_stride, attributes), (48, vec![(0, 0), (1, 12), (2, 24), (5, 32)]), "{graphics:?} #{id}");
        let target = render.fragment.as_ref().and_then(|fragment| fragment.targets.first()?.as_ref()).expect("a colour target");
        assert_eq!((target.format, target.blend, render.primitive.cull_mode), (format, None, None), "{graphics:?} #{id}");
        for name in [VERTEX_COLORS, MAY_DISCARD] {
            assert!(fragment_defines(render, name), "{graphics:?} #{id} lacks {name}");
        }
        for name in [DITHER, "NORMAL_PREPASS", "POOL_MIRROR"] {
            assert_eq!(fragment_defines(render, name), modern, "{graphics:?} #{id}: {name}");
        }
        assert_eq!(fragment_defines(render, "SCREEN_SUN"), modern && fragment_defines(render, "BINDLESS"), "{graphics:?} #{id}: SCREEN_SUN");
        assert_eq!(depth_write(render), Some(false), "{graphics:?} #{id} writes the depth its prepass already wrote");
    }
    for &id in prepass {
        assert!(colored_cutout_prepass(render_descriptor(app, id), graphics), "{graphics:?} prepass #{id}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn distant_props_reuse_the_pipelines_made_under_the_load_screen() {
    let plain = common::quad(120.0, 0.0, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_UV_1).with_removed_attribute(Mesh::ATTRIBUTE_COLOR);
    let stride = plain.get_vertex_size();
    let wanted = [Look::Opaque, Look::Cutout, Look::Premultiplied];
    let (mut app, eye, props) = distant_props(plain, wanted);
    let held = settle_under_the_hold(&mut app, stride, &props, &wanted);
    approach(&mut app, eye);
    run_until_compiled(&mut app, |app| {
        let used = props.map(|prop| pipelines_of(app, prop));
        for (used, look) in used.iter().zip(wanted) {
            held.check_reused(app, look, used);
        }
        let frame = main_channels(app, VISIBLE);
        if frame == Some([0, 1, 2].map(Some)) && used.iter().all(|(color, _)| !color.is_empty()) { Ok(()) } else { Err(format!("drawn {frame:?}, pipelines {used:?}")) }
    });
}

#[test]
#[ignore = "needs a GPU"]
fn colored_cutouts_keep_the_load_screens_pipelines_across_graphics_switches() {
    let colored = common::quad(120.0, 0.0, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_UV_1);
    let stride = colored.get_vertex_size();
    let (mut app, eye, [prop]) = distant_props(colored, [Look::Cutout]);
    let held = settle_under_the_hold(&mut app, stride, &[prop], &[Look::Cutout]);
    let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
    let warmed = cache.pipelines().any(|pipeline| {
        matches!(&pipeline.descriptor, PipelineDescriptor::RenderPipelineDescriptor(render) if colored_cutout_prepass(render, Graphics::Modern))
    });
    assert!(warmed, "the load hold made no cutout prepass for stride {stride}");
    approach(&mut app, eye);

    let mut first_modern = None;
    for (place, graphics) in [Graphics::Modern, Graphics::Classic, Graphics::Modern].into_iter().enumerate() {
        let world = app.world_mut();
        world.insert_resource(graphics.settings());
        world.get_mut::<Transform>(prop).expect("the prop's place").translation.x = PLACES[place];
        let mut used = Default::default();
        run_until_compiled(&mut app, |app| {
            used = pipelines_of(app, prop);
            if graphics == Graphics::Modern {
                held.check_reused(app, Look::Cutout, &used);
            }
            let frame = main_channels(app, BRIGHTER_THAN_BLOOM);
            if frame == Some([0, 1, 2].map(|at| (at == place).then_some(GREEN))) && !used.0.is_empty() && !used.1.is_empty() {
                Ok(())
            } else {
                Err(format!("{graphics:?} at place {place}: main channels {frame:?}, pipelines {used:?}"))
            }
        });
        check_colored_cutout(&app, graphics, &used.0, &used.1);
        if graphics == Graphics::Modern {
            assert_eq!(first_modern.get_or_insert_with(|| used.clone()), &used, "Modern came back with other pipelines");
        }
    }
}
