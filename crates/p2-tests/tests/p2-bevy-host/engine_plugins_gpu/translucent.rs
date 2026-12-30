use std::collections::BTreeSet;
use std::f32::consts::PI;
use std::sync::Arc;

use bevy::app::{App, PluginGroup, Update};
use bevy::asset::Assets;
use bevy::camera::visibility::{ViewVisibility, Visibility};
use bevy::ecs::prelude::{DetectChanges, Entity, IntoScheduleConfigs, World};
use bevy::image::Image;
use bevy::math::{Quat, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::MeshMaterial3d;
use bevy::prelude::Transform;
use bevy::render::RenderApp;
use bevy::render::material_bind_groups::material_uses_bindless_resources;
use bevy::render::render_resource::{BlendState, CachedPipeline, Face, PollType, RenderPipelineDescriptor};
use bevy::render::renderer::RenderDevice;
use p2_assets::{Blending, RenderState};
use p2_bevy_host::P2EnginePlugins;
use p2_bevy_host::play::PlaySystems;
use p2_host::settings::Settings;
use p2_render::hud::menu_background::MenuBackground;
use p2_render::world::lightmapped::LightmappedMaterial;
use p2_render::world::placements::FixedPlacements;
use p2_render::world::scene::{MaterialImages, ModelView, Scene, SceneChange, SectionSource, SectionView};
use p2_render::world::view::SceneView;

use super::particle_warm::{CLASSIC, FOG, MODERN, Output, Screen, follow_loading, graphics, made_for, pipelines, settle, switch_in_menu, used_by};
use super::{SIZE, common, started_engine};

const STRIDE: u64 = 56;
const UNCOLORED_STRIDE: u64 = 40;
const LIT: u8 = 100;
// Brighter light reaches the Modern tone curve's shoulder, which bleeds the walls' colour into the other channels.
const BAKED: [u8; 4] = [100, 100, 100, 255];
const PICTURES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    FrontWall,
    BackWall,
    PaneOverBackWall,
}

impl Shown {
    fn at(centre: [u8; 3]) -> Option<Self> {
        match centre.map(|channel| channel > LIT) {
            [false, true, false] => Some(Self::FrontWall),
            [false, false, true] => Some(Self::BackWall),
            [true, false, true] => Some(Self::PaneOverBackWall),
            _ => None,
        }
    }
}

fn section(world: &mut World, mesh: Mesh, texel: [u8; 4], blending: Option<Blending>) -> SectionView {
    assert_eq!(mesh.get_vertex_size(), STRIDE);
    let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
    let mut images = world.resource_mut::<Assets<Image>>();
    let image = images.add(Image { data: Some(texel.to_vec()), ..Default::default() });
    let lightmap = Some(images.add(Image { data: Some(BAKED.to_vec()), ..Default::default() }));
    let state = RenderState { blending, ..Default::default() };
    SectionView { lightmap, source: SectionSource::LevelBsp, ..SectionView::textured(mesh, Some(MaterialImages { image, state, ..Default::default() })) }
}

fn model(section: SectionView, place: Transform) -> ModelView {
    ModelView { sections: vec![section], instances: vec![place], zone: None, casts: false }
}

fn behind() -> Transform {
    Transform::from_rotation(Quat::from_rotation_y(PI))
}

fn walls(world: &mut World) -> Vec<ModelView> {
    let [front, back] = [[0, 255, 0, 255], [0, 0, 255, 255]].map(|texel| section(world, common::quad(300.0, -500.0, [1.0; 4]), texel, None));
    vec![model(front, Transform::IDENTITY), model(back, behind())]
}

fn show(world: &mut World, models: Vec<ModelView>) {
    let scene = Scene {
        models,
        placements: FixedPlacements::default(),
        center: Vec3::ZERO,
        sky: None,
        start: None,
        collision: None,
        fogs: Vec::new(),
        actors: Vec::new(),
        attachments: Vec::new(),
        lighting: None,
        light_bakes: None,
        antiportals: Vec::new(),
        light_maps: Vec::new(),
        shadow_surfaces: Arc::default(),
        child_scenes: Vec::new(),
    };
    world.write_message(SceneChange::Show(Box::new(scene)));
}

fn blend(render: &RenderPipelineDescriptor) -> Option<BlendState> {
    render.fragment.as_ref()?.targets.first()?.as_ref()?.blend
}

fn panes(app: &App, output: Output, stride: u64) -> BTreeSet<usize> {
    let colored = stride == STRIDE;
    let bindless = material_uses_bindless_resources::<LightmappedMaterial>(app.sub_app(RenderApp).world().resource::<RenderDevice>());
    let draws_pane = |render: &RenderPipelineDescriptor| {
        let defines = |name: &'static str| render.fragment.as_ref().is_some_and(|fragment| fragment.shader_defs.contains(&name.into()));
        blend(render) == Some(BlendState::ALPHA_BLENDING)
            && render.vertex.buffers.first().is_some_and(|buffer| buffer.array_stride == stride)
            && render.primitive.cull_mode == Some(Face::Back)
            && render.depth_stencil.as_ref().is_some_and(|depth| depth.depth_write_enabled == Some(false))
            && ["LIGHTMAP", "VERTEX_UVS_B", FOG, "P2_SEE_THROUGH"].into_iter().all(defines)
            && defines("VERTEX_COLORS") == colored
            && defines("CACHED_LAMPS") == (bindless && colored)
            && ["SCREEN_SUN", "SCREEN_PROBED"].into_iter().all(|name| defines(name) == (bindless && output == MODERN))
    };
    made_for::<LightmappedMaterial>(app, output).filter(|(_, render)| draws_pane(render)).map(|(id, _)| id).collect()
}

fn next_centre(app: &mut App) -> Option<[u8; 3]> {
    app.update();
    let device = app.sub_app(RenderApp).world().resource::<RenderDevice>();
    device.poll(PollType::wait_indefinitely()).expect("the GPU finishes the frame");
    let frame = common::CapturedFrame::take(app.world_mut())?;
    let start = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
    Some([frame[start], frame[start + 1], frame[start + 2]])
}

fn played_in_classic() -> (App, Entity) {
    let mut app = started_engine(P2EnginePlugins.build());
    app.insert_resource(graphics(CLASSIC)).insert_resource(Screen::Loading).add_systems(Update, follow_loading.after(PlaySystems::Tick));
    super::capture_game_view(app.world_mut());
    let pane = section(app.world_mut(), common::quad(100.0, -400.0, [1.0; 4]), [255, 0, 0, 128], Some(Blending::Alpha));
    let mut models = walls(app.world_mut());
    models.push(model(pane.clone(), behind()));
    show(app.world_mut(), models);
    settle(&mut app, |app| if panes(app, CLASSIC, STRIDE).is_empty() { Err("the load screen made no Classic pane pipeline".to_owned()) } else { Ok(()) });

    app.insert_resource(Screen::Playing);
    settle(&mut app, |_| Ok(()));
    assert_eq!(made_for::<LightmappedMaterial>(&app, MODERN).count(), 0, "Classic made lightmapped pipelines for Modern");
    let world = app.world_mut();
    let mut draws = world.query::<(Entity, &Mesh3d, &ViewVisibility)>();
    let (pane, _, visible) = draws.iter(world).find(|(_, mesh, _)| mesh.0 == pane.mesh).expect("the scene builder spawned the pane");
    assert!(!visible.get(), "the pane must start outside the view");
    (app, pane)
}

fn lightmapped_draws(app: &mut App) -> usize {
    let world = app.world_mut();
    world.query::<&MeshMaterial3d<LightmappedMaterial>>().iter(world).count()
}

fn blended(app: &App, output: Output) -> usize {
    made_for::<LightmappedMaterial>(app, output).filter(|(_, render)| blend(render).is_some()).count()
}

fn turn_to_pane(app: &mut App, pane: Entity, output: Output, stride: u64) {
    let before: Vec<_> = (0..PICTURES).filter_map(|_| next_centre(app)).collect();
    let shown = before.last().and_then(|&centre| Shown::at(centre));
    assert_eq!(shown, Some(Shown::FrontWall), "{output:?} before the turn: centre colours {before:?}");
    let held: Vec<usize> = pipelines(app).map(CachedPipeline::skipped_phase_items).collect();
    let walls: Vec<usize> = made_for::<LightmappedMaterial>(app, output).filter(|(_, render)| blend(render).is_none()).map(|(id, _)| id).collect();
    assert!(!walls.is_empty(), "the visible wall has no {output:?} pipeline");

    let world = app.world_mut();
    world.query::<&mut SceneView>().single_mut(world).expect("one scene camera").rotation = Quat::from_rotation_y(PI);
    let mut after = Vec::new();
    for update in 1..=PICTURES {
        let centre = next_centre(app);
        let (used, intended) = (used_by(app, pane), panes(app, output, stride));
        for &id in &used {
            let skipped = pipelines(app).nth(id).map(CachedPipeline::skipped_phase_items);
            assert_eq!(
                skipped.as_ref(),
                held.get(id),
                "{output:?} after the turn, update {update}: the pane waited for #{id}, skips now and before the turn; intended variants {intended:?}, opaque walls {walls:?}"
            );
        }
        let Some(centre) = centre else { continue };
        after.push(centre);
        match Shown::at(centre) {
            Some(Shown::FrontWall) => {}
            Some(Shown::PaneOverBackWall) => {
                assert!(!used.is_empty() && used.is_subset(&intended), "{output:?} after the turn, update {update}: the pane uses {used:?}, intended {intended:?}");
                return;
            }
            wrong => panic!("{output:?} after the turn, update {update}: shows {wrong:?}, centre colours {after:?}; the pane uses {used:?}, intended {intended:?}"),
        }
    }
    panic!("{output:?} after the turn: {PICTURES} updates brought no picture of the new view, centre colours {after:?}, before the turn {before:?}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_translucent_surface_first_seen_after_switching_to_modern_is_ready() {
    let (mut app, pane) = played_in_classic();
    app.world_mut().entity_mut(pane).insert(Visibility::Hidden);
    let (draws, classic_panes) = (lightmapped_draws(&mut app), panes(&app, CLASSIC, STRIDE));
    switch_in_menu::<LightmappedMaterial>(&mut app, MODERN);
    assert_eq!(lightmapped_draws(&mut app), draws, "the switch added draws to the scene");
    let ready = panes(&app, MODERN, STRIDE);
    assert!(!ready.is_empty(), "the switch prepared no pane pipeline");
    assert!(used_by(&app, pane).is_disjoint(&ready), "the hidden pane was drawn to prepare it");

    app.world_mut().entity_mut(pane).insert(Visibility::Inherited);
    app.insert_resource(MenuBackground::Live);
    settle(&mut app, |_| Ok(()));
    let made = [CLASSIC, MODERN].map(|output| made_for::<LightmappedMaterial>(&app, output).count());
    turn_to_pane(&mut app, pane, MODERN, STRIDE);
    assert_eq!([CLASSIC, MODERN].map(|output| made_for::<LightmappedMaterial>(&app, output).count()), made, "entering the Modern view made pipelines");
    assert_eq!(panes(&app, MODERN, STRIDE), ready, "the menu prepared other pane pipelines than the view uses");

    switch_in_menu::<LightmappedMaterial>(&mut app, CLASSIC);
    assert_eq!(panes(&app, CLASSIC, STRIDE), classic_panes, "switching back made new Classic pane pipelines");
}

fn check_first_extracted_at_the_switch(stride: u64, replace: impl FnOnce(&mut World, Entity)) {
    const WORLD: u64 = 1;
    let (mut app, pane) = played_in_classic();
    app.insert_resource(MenuBackground::Capture { world: WORLD });
    app.update();

    replace(app.world_mut(), pane);
    app.world_mut().entity_mut(pane).insert(Visibility::Hidden);
    app.insert_resource(MenuBackground::Hold { world: WORLD }).insert_resource(graphics(MODERN));
    let last_changes = |app: &App| (app.world().resource_ref::<Settings>().last_changed(), app.world().resource_ref::<MenuBackground>().last_changed());
    let switched = last_changes(&app);
    settle(&mut app, |_| Ok(()));
    assert_eq!(last_changes(&app), switched, "a later write can hide the missed surface");
    let ready = panes(&app, MODERN, stride);
    assert!(!ready.is_empty(), "the switch prepared no pipeline for the new asset");

    app.world_mut().entity_mut(pane).insert(Visibility::Inherited);
    app.insert_resource(MenuBackground::Live);
    settle(&mut app, |_| Ok(()));
    turn_to_pane(&mut app, pane, MODERN, stride);
    assert_eq!(panes(&app, MODERN, stride), ready, "the menu prepared other pane pipelines than the view uses");
}

#[test]
#[ignore = "needs a GPU"]
fn a_translucent_surface_whose_mesh_arrives_with_the_switch_is_ready() {
    check_first_extracted_at_the_switch(UNCOLORED_STRIDE, |world, pane| {
        let uncolored = common::quad(100.0, -400.0, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_COLOR);
        assert_eq!(uncolored.get_vertex_size(), UNCOLORED_STRIDE);
        let mesh = world.resource_mut::<Assets<Mesh>>().add(uncolored);
        world.entity_mut(pane).insert(Mesh3d(mesh));
    });
}

#[test]
#[ignore = "needs a GPU"]
fn a_translucent_surface_whose_material_arrives_with_the_switch_is_ready() {
    check_first_extracted_at_the_switch(STRIDE, |world, pane| {
        let drawn = world.get::<MeshMaterial3d<LightmappedMaterial>>(pane).expect("the pane is lightmapped").0.clone();
        let mut materials = world.resource_mut::<Assets<LightmappedMaterial>>();
        let copy = materials.get(&drawn).expect("the pane's material is loaded").clone();
        let material = materials.add(copy);
        world.entity_mut(pane).insert(MeshMaterial3d(material));
    });
}

#[test]
#[ignore = "needs a GPU"]
fn a_switch_prepares_no_translucent_surface_of_a_replaced_map() {
    let (mut app, _) = played_in_classic();
    let walls = walls(app.world_mut());
    show(app.world_mut(), walls);
    settle(&mut app, |_| Ok(()));
    let draws = lightmapped_draws(&mut app);
    switch_in_menu::<LightmappedMaterial>(&mut app, MODERN);
    assert!(made_for::<LightmappedMaterial>(&app, MODERN).count() > 0, "the visible wall has no Modern pipeline");
    assert_eq!(blended(&app, MODERN), 0, "the switch prepared a surface the map does not have");
    assert_eq!(lightmapped_draws(&mut app), draws, "the switch added draws to the scene");
}

#[test]
#[ignore = "needs a GPU"]
fn a_classic_load_prepares_an_unseen_translucent_surface_only_for_classic() {
    let (mut app, pane) = played_in_classic();
    turn_to_pane(&mut app, pane, CLASSIC, STRIDE);
    assert_eq!(made_for::<LightmappedMaterial>(&app, MODERN).count(), 0, "entering the Classic view made Modern pipelines");
}
