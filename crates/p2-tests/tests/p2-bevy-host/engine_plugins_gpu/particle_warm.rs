use std::collections::BTreeSet;

use bevy::app::{App, PluginGroup, Update};
use bevy::asset::{Assets, Handle};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::ecs::prelude::{Entity, IntoScheduleConfigs, Res, ResMut, Resource};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{Material, MeshMaterial3d, SpecializedMaterialPipelineCache};
use bevy::render::RenderApp;
use bevy::render::render_resource::{
    BlendComponent, BlendFactor, BlendOperation, BlendState, CachedPipeline, CompareFunction, PipelineCache, PipelineDescriptor, RenderPipelineDescriptor, TextureFormat,
};
use bevy::render::sync_world::MainEntity;
use bevy::shader::ShaderRef;
use p2_bevy_host::P2EnginePlugins;
use p2_bevy_host::play::PlaySystems;
use p2_host::settings::{MODERN_GRAPHICS, MSAA, Settings};
use p2_particles::{DrawStyle, EmitterProperties};
use p2_render::effects::particle_material::{ParticleMaterial, want_particles};
use p2_render::gpu::compiling::{CompilingPipelines, LoadHold};
use p2_render::hud::menu_background::MenuBackground;

use super::{common, run_until_compiled, started_engine};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Output {
    format: TextureFormat,
    samples: u32,
}

pub(super) const CLASSIC: Output = Output { format: TextureFormat::Rgba8UnormSrgb, samples: 1 };
const CLASSIC_4X: Output = Output { samples: 4, ..CLASSIC };
pub(super) const MODERN: Output = Output { format: TextureFormat::Rgba16Float, samples: 1 };
const SCENE_DEPTH: &str = "DEPTH_PREPASS";
pub(super) const FOG: &str = "DISTANCE_FOG";
const QUIET_FRAMES: usize = 10;

#[derive(Resource)]
pub(super) enum Screen {
    Loading,
    Playing,
}

enum SwitchBack {
    DuringLoad,
    InMenu,
}

pub(super) fn follow_loading(screen: Res<Screen>, mut hold: ResMut<LoadHold>, pipelines: Res<CompilingPipelines>) {
    hold.0 = matches!(*screen, Screen::Loading);
    pipelines.set_shown(!hold.0);
}

pub(super) fn graphics(output: Output) -> Settings {
    Settings::read(|query| match query {
        MODERN_GRAPHICS if output == MODERN => "True".to_owned(),
        MSAA => output.samples.to_string(),
        _ => String::new(),
    })
}

#[derive(Clone, Copy, Debug)]
enum Look {
    FirstMap,
    SecondMap,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Views {
    scene: usize,
    plain: usize,
    plain_fogged: usize,
}

impl Look {
    fn emitter(self) -> EmitterProperties {
        EmitterProperties { draw_style: DrawStyle::Darken, z_test: matches!(self, Self::FirstMap), z_write: true, ..Default::default() }
    }

    fn is_drawn_by(self, render: &RenderPipelineDescriptor) -> bool {
        let compare = match self {
            Self::FirstMap => CompareFunction::GreaterEqual,
            Self::SecondMap => CompareFunction::Always,
        };
        let darken = BlendState {
            color: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::OneMinusSrc, operation: BlendOperation::Add },
            alpha: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add },
        };
        let blend = render.fragment.as_ref().and_then(|fragment| fragment.targets.first()?.as_ref()?.blend);
        blend == Some(darken) && render.depth_stencil.as_ref().is_some_and(|depth| (depth.depth_compare, depth.depth_write_enabled) == (Some(compare), Some(true)))
    }

    fn made(self, app: &App, output: Output) -> Views {
        let mut views = Views::default();
        for (_, render) in made_for::<ParticleMaterial>(app, output).filter(|(_, render)| self.is_drawn_by(render)) {
            let defines = |name: &'static str| render.fragment.as_ref().is_some_and(|fragment| fragment.shader_defs.contains(&name.into()));
            let count = match (defines(SCENE_DEPTH), defines(FOG)) {
                (true, _) => &mut views.scene,
                (false, false) => &mut views.plain,
                (false, true) => &mut views.plain_fogged,
            };
            *count += 1;
        }
        views
    }

    fn warmed(self, app: &App, output: Output) -> Result<(), String> {
        let made = self.made(app, output);
        if made.scene > 0 && made.plain > 0 && made.plain_fogged > 0 {
            Ok(())
        } else {
            Err(format!("the load screen made {made:?} of {self:?} for {output:?}"))
        }
    }
}

pub(super) fn pipelines(app: &App) -> impl Iterator<Item = &CachedPipeline> {
    app.sub_app(RenderApp).world().resource::<PipelineCache>().pipelines()
}

pub(super) fn made_for<M: Material>(app: &App, output: Output) -> impl Iterator<Item = (usize, &RenderPipelineDescriptor)> {
    let ShaderRef::Handle(shader) = M::fragment_shader() else { panic!("the material names no shader handle") };
    pipelines(app).enumerate().filter_map(move |(id, pipeline)| {
        let PipelineDescriptor::RenderPipelineDescriptor(render) = &pipeline.descriptor else { return None };
        let fragment = render.fragment.as_ref().filter(|fragment| fragment.shader == shader)?;
        (fragment.targets.first()?.as_ref()?.format == output.format && render.multisample.count == output.samples).then_some((id, render.as_ref()))
    })
}

pub(super) fn settle(app: &mut App, mut check: impl FnMut(&App) -> Result<(), String>) {
    let (mut made, mut quiet) = (0, 0);
    run_until_compiled(app, |app| {
        let now = pipelines(app).count();
        quiet = if now == made { quiet + 1 } else { 0 };
        made = now;
        check(app)?;
        if quiet >= QUIET_FRAMES { Ok(()) } else { Err(format!("no new pipeline for only {quiet} frames")) }
    });
}

fn shoot(app: &mut App, look: Look) -> Entity {
    let world = app.world_mut();
    let sprite = [Mesh::ATTRIBUTE_NORMAL, Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_UV_1, Mesh::ATTRIBUTE_COLOR]
        .into_iter()
        .fold(common::quad(0.0, 0.0, [1.0; 4]), Mesh::with_removed_attribute);
    let mesh = world.resource_mut::<Assets<Mesh>>().add(sprite);
    let material = world.resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::new(Handle::default(), &look.emitter()));
    world.spawn((Mesh3d(mesh), MeshMaterial3d(material), NoFrustumCulling)).id()
}

pub(super) fn used_by(app: &App, draw: Entity) -> BTreeSet<usize> {
    let views = app.sub_app(RenderApp).world().resource::<SpecializedMaterialPipelineCache>();
    views.values().filter_map(|view| view.get(&MainEntity::from(draw))).map(|id| id.id()).collect()
}

pub(super) fn switch_in_menu<M: Material>(app: &mut App, target: Output) {
    const WORLD: u64 = 1;
    let before = made_for::<M>(app, target).count();
    app.insert_resource(MenuBackground::Preparing);
    settle(app, |_| Ok(()));
    assert_eq!(made_for::<M>(app, target).count(), before, "the menu warmed {target:?} before switching");
    app.insert_resource(MenuBackground::Capture { world: WORLD });
    app.update();
    assert_eq!(made_for::<M>(app, target).count(), before, "taking the background copy warmed {target:?}");
    app.insert_resource(MenuBackground::Hold { world: WORLD }).insert_resource(graphics(target));
    settle(app, |_| Ok(()));
}

fn check_transition(previous: Output, current: Output, switch: SwitchBack) {
    let mut app = started_engine(P2EnginePlugins.build());
    app.insert_resource(graphics(previous)).insert_resource(Screen::Loading).add_systems(Update, follow_loading.after(PlaySystems::Tick));
    super::capture_game_view(app.world_mut());

    want_particles([&Look::FirstMap.emitter()]);
    settle(&mut app, |app| Look::FirstMap.warmed(app, previous));
    assert_eq!(made_for::<ParticleMaterial>(&app, current).count(), 0, "the {previous:?} load screen made {current:?} particle pipelines");

    app.insert_resource(Screen::Playing);
    settle(&mut app, |_| Ok(()));
    if matches!(switch, SwitchBack::InMenu) {
        switch_in_menu::<ParticleMaterial>(&mut app, current);
        Look::FirstMap.warmed(&app, current).expect("the first menu switch needs a layout even without a live emitter");
        app.insert_resource(MenuBackground::Live);
    } else {
        app.insert_resource(graphics(current));
    }
    settle(&mut app, |_| Ok(()));
    for output in [previous, current] {
        assert_eq!(Look::SecondMap.made(&app, output), Views::default(), "something else makes these pipelines for {output:?}");
    }
    let before = made_for::<ParticleMaterial>(&app, previous).count();

    want_particles([&Look::SecondMap.emitter()]);
    app.insert_resource(Screen::Loading);
    settle(&mut app, |app| Look::SecondMap.warmed(app, current));
    assert_eq!(made_for::<ParticleMaterial>(&app, previous).count(), before, "loading {current:?} made pipelines for {previous:?}");
    app.insert_resource(Screen::Playing);
    settle(&mut app, |_| Ok(()));
    assert_eq!(made_for::<ParticleMaterial>(&app, previous).count(), before, "revealing {current:?} deferred work for {previous:?} to play");

    match switch {
        SwitchBack::DuringLoad => {
            app.insert_resource(Screen::Loading);
            settle(&mut app, |app| Look::SecondMap.warmed(app, current));
            assert_eq!(made_for::<ParticleMaterial>(&app, previous).count(), before, "re-entering the load screen revived {previous:?}");
            app.insert_resource(graphics(previous));
            settle(&mut app, |_| Ok(()));
        }
        SwitchBack::InMenu => switch_in_menu::<ParticleMaterial>(&mut app, previous),
    }
    Look::SecondMap.warmed(&app, previous).expect("returning to a known output left the new shot cold");

    let held: Vec<usize> = pipelines(&app).map(CachedPipeline::skipped_phase_items).collect();
    app.insert_resource(Screen::Playing).insert_resource(MenuBackground::Live);
    let shot = shoot(&mut app, Look::SecondMap);
    let mut sprites = app.world_mut().query::<(Entity, &MeshMaterial3d<ParticleMaterial>)>();
    for output in [previous, current] {
        app.insert_resource(graphics(output));
        settle(&mut app, |app| {
            let used = used_by(app, shot);
            for &id in &used {
                let skipped = pipelines(app).nth(id).map(CachedPipeline::skipped_phase_items);
                assert_eq!(skipped.as_ref(), held.get(id), "the first {output:?} shot waited for #{id}, skips now and under the load screen");
            }
            let drawn: BTreeSet<usize> = made_for::<ParticleMaterial>(app, output).filter(|(id, render)| used.contains(id) && Look::SecondMap.is_drawn_by(render)).map(|(id, _)| id).collect();
            if !used.is_empty() && drawn == used { Ok(()) } else { Err(format!("the {output:?} shot uses {used:?}, of which {drawn:?} draw its look")) }
        });
        let live: Vec<_> = sprites.iter(app.world()).map(|(entity, _)| entity).collect();
        assert_eq!(live, [shot], "a warm-up sprite survived into play");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_classic_load_after_modern_warms_new_particles_only_for_classic() {
    check_transition(MODERN, CLASSIC, SwitchBack::DuringLoad);
}

#[test]
#[ignore = "needs a GPU"]
fn a_modern_load_after_classic_warms_new_particles_only_for_modern() {
    check_transition(CLASSIC, MODERN, SwitchBack::DuringLoad);
}

#[test]
#[ignore = "needs a GPU"]
fn changing_msaa_in_classic_warms_particles_only_for_the_current_sample_count() {
    check_transition(CLASSIC, CLASSIC_4X, SwitchBack::DuringLoad);
}

#[test]
#[ignore = "needs a GPU"]
fn switching_back_in_the_menu_prepares_the_new_maps_first_shot() {
    check_transition(MODERN, CLASSIC, SwitchBack::InMenu);
    check_transition(CLASSIC, MODERN, SwitchBack::InMenu);
}
