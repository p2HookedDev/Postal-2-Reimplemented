use std::collections::BTreeMap;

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
use bevy::render::render_resource::{BlendState, Face, PipelineCache, PipelineDescriptor};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Opaque,
    Cutout,
    Premultiplied,
}

fn fading_looks(app: &App, stride: u64) -> BTreeMap<usize, Look> {
    let ShaderRef::Handle(shader) = DynamicLit::fragment_shader() else { panic!("the mesh material names no shader handle") };
    let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
    cache.pipelines().enumerate().filter_map(|(id, pipeline)| {
        let PipelineDescriptor::RenderPipelineDescriptor(render) = &pipeline.descriptor else { return None };
        let fragment = render.fragment.as_ref().filter(|fragment| fragment.shader == shader)?;
        let defines = |name: &'static str| fragment.shader_defs.contains(&ShaderDefVal::from(name));
        if render.vertex.buffers.first()?.array_stride != stride || !defines("VISIBILITY_RANGE_DITHER") {
            return None;
        }
        let target = fragment.targets.first()?.as_ref()?;
        let look = match (target.blend, render.primitive.cull_mode, defines("MAY_DISCARD")) {
            (None, Some(Face::Back), false) => Look::Opaque,
            (None, None, true) => Look::Cutout,
            (Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING), Some(Face::Back), false) => Look::Premultiplied,
            other => panic!("unexpected fading pipeline {id}: {other:?}"),
        };
        Some((id, look))
    }).collect()
}

fn pipelines_of(app: &App, prop: Entity) -> (Vec<usize>, Vec<usize>) {
    let world = app.sub_app(RenderApp).world();
    let prop = MainEntity::from(prop);
    let color = world.resource::<SpecializedMaterialPipelineCache>().values().filter_map(|view| view.get(&prop)).map(|id| id.id());
    let prepass = world.resource::<SpecializedPrepassMaterialPipelineCache>().values().filter_map(|view| view.get(&prop)).map(|(_, id, _)| id.id());
    (color.collect(), prepass.collect())
}

fn drawn(app: &mut App) -> Option<[bool; 3]> {
    let world = app.world_mut();
    let frame = common::CapturedFrame::take(world)?;
    let (camera, eye) = world.query_filtered::<(&Camera, &GlobalTransform), With<SceneView>>().single(world).expect("one scene camera");
    Some([0, 1, 2].map(|channel| {
        let at = camera.world_to_viewport(eye, Vec3::X * PLACES[channel]).expect("the prop is on the screen").as_uvec2();
        let pixel = &frame[((at.y * SIZE + at.x) * 4) as usize..][..3];
        pixel[channel] > 60 && (0..3).all(|other| other == channel || pixel[other] < pixel[channel] / 2)
    }))
}

#[test]
#[ignore = "needs a GPU"]
fn distant_props_reuse_the_pipelines_made_under_the_load_screen() {
    let mut app = started_engine(P2RenderPlugins.build());
    let plain = common::quad(120.0, 0.0, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_UV_1).with_removed_attribute(Mesh::ATTRIBUTE_COLOR);
    let stride = plain.get_vertex_size();
    let actor = ObjectId::from_index(1);

    let world = app.world_mut();
    world.insert_resource(Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() }));
    world.insert_resource(LoadHold(true));
    world.resource_mut::<MainView>().viewport = Some((UVec2::ZERO, UVec2::splat(SIZE)));
    let mut facts = world.resource_mut::<FrameFacts>();
    (facts.in_play, facts.eye_to_view_target) = (true, Some(0.0));
    facts.cull_distances.insert(actor, CULL_DISTANCE);
    let target = common::CapturedFrame::target(world, SIZE);
    let eye = world.query_filtered::<Entity, With<SceneView>>().single(world).expect("one scene camera");
    world.entity_mut(eye).insert((target, SceneView { position: Vec3::Z * FAR, ..Default::default() }));
    run_until_compiled(&mut app, |app| drawn(app).map(|_| ()).ok_or_else(|| "no frame of the empty scene".to_owned()));
    assert!(fading_looks(&app, stride).is_empty(), "something else makes these pipelines");

    let world = app.world_mut();
    let mesh = world.resource_mut::<Assets<Mesh>>().add(plain);
    let root = world.spawn((ActorModel(actor), Transform::default(), Visibility::default())).id();
    let looks = [
        (Color::srgb(1.0, 0.0, 0.0), AlphaMode::Opaque, false),
        (Color::srgb(0.0, 1.0, 0.0), AlphaMode::Mask(0.5), true),
        (Color::srgba(0.0, 0.0, 1.0, 0.5), AlphaMode::Premultiplied, false),
    ];
    let props = [0, 1, 2].map(|index| {
        let (base_color, alpha_mode, double_sided) = looks[index];
        let mut base = StandardMaterial { base_color, alpha_mode, double_sided, unlit: true, ..Default::default() };
        if double_sided {
            base.cull_mode = None;
        }
        let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base, extension: DynamicLit::default() });
        let at = Transform::from_xyz(PLACES[index], 0.0, 0.0);
        world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material), at, ChildOf(root))).id()
    });
    let wanted = [Look::Opaque, Look::Cutout, Look::Premultiplied];
    run_until_compiled(&mut app, |app| {
        for prop in props {
            let (color, prepass) = pipelines_of(app, prop);
            assert!(color.is_empty() && prepass.is_empty(), "a distant prop was queued for drawing");
        }
        let frame = drawn(app);
        assert!(frame.is_none_or(|drawn| drawn == [false; 3]), "a distant prop is on the screen: {frame:?}");
        let warmed = fading_looks(app, stride);
        if frame.is_some() && wanted.iter().all(|look| warmed.values().any(|entry| entry == look)) {
            Ok(())
        } else {
            Err(format!("warmed {warmed:?}, frame {frame:?}"))
        }
    });

    let warmed = fading_looks(&app, stride);
    let known = app.sub_app(RenderApp).world().resource::<PipelineCache>().pipelines().count();
    let world = app.world_mut();
    world.insert_resource(LoadHold(false));
    world.resource::<CompilingPipelines>().set_shown(true);
    world.get_mut::<SceneView>(eye).expect("the scene view").position = Vec3::Z * NEAR;
    run_until_compiled(&mut app, |app| {
        let used = props.map(|prop| pipelines_of(app, prop));
        for ((color, prepass), look) in used.iter().zip(wanted) {
            assert!(color.iter().all(|id| warmed.get(id) == Some(&look)), "{look:?} used {color:?} after warming {warmed:?}");
            assert!(prepass.iter().all(|&id| id < known), "{look:?} needed a new prepass after #{known}: {prepass:?}");
        }
        let frame = drawn(app);
        if frame == Some([true; 3]) && used.iter().all(|(color, _)| !color.is_empty()) { Ok(()) } else { Err(format!("drawn {frame:?}, pipelines {used:?}")) }
    });
}
