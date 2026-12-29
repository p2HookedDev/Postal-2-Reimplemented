use bevy::app::{App, PostUpdate, Update};
use bevy::asset::Assets;
use bevy::camera::visibility::{RenderLayers, Visibility, VisibilityRange};
use bevy::color::Color;
use bevy::core_pipeline::prepass::NormalPrepass;
use bevy::diagnostic::FrameCount;
use bevy::ecs::prelude::{ChildOf, Entity, IntoScheduleConfigs, Res, ResMut, With, World};
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::math::{Mat4, Vec3};
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{Mesh, Mesh3d, VertexAttributeValues};
use bevy::pbr::{MeshMaterial3d, SpecializedMaterialPipelineCache, StandardMaterial};
use bevy::prelude::Transform;
use bevy::render::RenderApp;
use bevy::render::render_resource::{CachedPipelineState, CachedRenderPipelineId, PipelineCache, PipelineDescriptor, RenderPipelineDescriptor, TextureFormat};
use bevy::render::sync_world::MainEntity;
use p2_bevy_host::play::PlaySystems;
use p2_handoff::{ObjectId, SlotPlan};
use p2_host::settings::{MODERN_AO, MODERN_CONTACT_SHADOWS, MODERN_FADE_IN, MODERN_INDIRECT, MODERN_REFLECTIONS, Settings};
use p2_render::gpu::compiling::CompilingPipelines;
use p2_render::hud::menu_background::MenuBackground;
use p2_render::lighting::actor_light::{ActorLightRecord, ActorLitMaterial, HardwareLighting, SkinnedLighting};
use p2_render::world::frame_facts::{FrameFacts, HudView};
use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
use p2_render::world::view::{ActorModel, FIRST_OVERLAY_LAYER, SceneView, SceneViewSystems};

use super::super::carried::{DEPTH_LABEL, without_discard};
use super::super::{hold_shader, release_shader};
use super::{CLASSIC, MODERN, common, display, hud_app, hud_pipeline, marker, objects, other, readback, run_until_compiled};

const OFFSET: f32 = 170.0;
const WORLD: u64 = 1;

#[derive(Clone, Copy, Debug)]
enum Item {
    Plain,
    Skinned(AlphaMode),
}

struct Scene {
    prop: Entity,
    item: Entity,
    pose: Entity,
}

fn skinned_item(world: &mut World, alpha_mode: AlphaMode) -> (Entity, Entity) {
    let mut section = common::quad(100.0, -400.0, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_UV_1).with_removed_attribute(Mesh::ATTRIBUTE_COLOR);
    section.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; 4]));
    section.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0f32, 0.0, 0.0, 0.0]; 4]);
    assert_eq!(section.get_vertex_size(), 56);
    let mesh = world.resource_mut::<Assets<Mesh>>().add(section);
    let joint = world.spawn(Transform::from_xyz(0.0, OFFSET, 0.0)).id();
    let inverse_bindposes = world.resource_mut::<Assets<SkinnedMeshInverseBindposes>>().add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
    let base = StandardMaterial { base_color: Color::srgb(0.0, 0.0, 1.0), alpha_mode, ..Default::default() };
    let extension = HardwareLighting { overlay: true, ..Default::default() };
    let material = world.resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base, extension });
    let lighting = SkinnedLighting { ambient: Vec3::ONE, ..Default::default() };
    let record = ActorLightRecord { lighting, overlay: 1, ..Default::default() };
    let skin = SkinnedMesh { inverse_bindposes, joints: vec![joint] };
    let item = world.spawn((Mesh3d(mesh), MeshMaterial3d(material), Transform::IDENTITY, RenderLayers::layer(FIRST_OVERLAY_LAYER), skin, record)).id();
    (item, joint)
}

fn add_scene(app: &mut App, kind: Item) -> Scene {
    let world = app.world_mut();
    let mesh = common::quad(100.0, -400.0, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_UV_1);
    let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
    let green = StandardMaterial {
        base_color: Color::srgb(0.0, 1.0, 0.0),
        unlit: true,
        alpha_mode: AlphaMode::Mask(0.5),
        cull_mode: None,
        double_sided: true,
        ..Default::default()
    };
    let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base: green, extension: DynamicLit::default() });
    let prop = world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material), Transform::from_xyz(-OFFSET, 0.0, 0.0))).id();
    world.resource_mut::<HudView>().overlays = vec![SlotPlan { fov: 90.0, clear_z: true }];
    let (item, pose) = match kind {
        Item::Plain => {
            let blue = StandardMaterial { base_color: Color::srgb(0.0, 0.0, 1.0), unlit: true, ..Default::default() };
            let handle = world.resource_mut::<Assets<StandardMaterial>>().add(blue);
            let item = world.spawn((Mesh3d(mesh), MeshMaterial3d(handle), Transform::from_xyz(0.0, OFFSET, 0.0), RenderLayers::layer(FIRST_OVERLAY_LAYER))).id();
            (item, item)
        }
        Item::Skinned(alpha) => skinned_item(world, alpha),
    };
    Scene { prop, item, pose }
}

fn settled(app: &mut App) -> u32 {
    let mut last = 0;
    run_until_compiled(app, |app| {
        let picture = readback(app).ok_or_else(|| "no picture".to_owned())?;
        last = marker(app, &picture)?;
        let seen = objects(&picture);
        if seen == [true, false, true, false] { Ok(()) } else { Err(format!("prop left/right and actor above/below {seen:?}")) }
    });
    last
}

const LEFT: [bool; 2] = [true, false];
const RIGHT: [bool; 2] = [false, true];

fn next_picture(app: &mut App, last: &mut u32, moved: u32) -> [bool; 2] {
    app.update();
    check_picture(app, last, moved)
}

fn check_picture(app: &mut App, last: &mut u32, moved: u32) -> [bool; 2] {
    let picture = readback(app).expect("a fresh readback");
    let shown = marker(app, &picture).expect("one live menu marker with the selected gamma");
    assert_eq!(shown, *last + 1);
    *last = shown;
    let [left, right, above, below] = objects(&picture);
    assert_ne!(left, right, "missing or doubled prop on frame {shown}");
    assert_eq!([above, below], [shown < moved, shown >= moved], "a carried slot was lost or replayed on frame {shown}");
    [left, right]
}

#[derive(Clone, Copy, Debug)]
enum Release {
    Compiled,
    CloseMenu,
    ChangeWorld,
}

fn switch(start: TextureFormat, release: Release) {
    let mut app = hud_app(start);
    let scene = add_scene(&mut app, Item::Plain);
    let destination = other(start);
    app.world_mut().insert_resource(display(destination, 4));
    settled(&mut app);
    app.world_mut().insert_resource(display(start, 4));
    let mut last = settled(&mut app);
    assert_eq!(hud_pipeline(&mut app).1, start);

    app.world_mut().insert_resource(MenuBackground::Capture { world: WORLD });
    assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);
    let late = hold_shader(&mut app);
    let moved = switch_and_move(&mut app, &scene, display(destination, 4));
    for _ in 0..8 {
        assert_eq!(next_picture(&mut app, &mut last, moved), LEFT, "{start:?} did not keep its background while compiling");
    }
    assert!(last >= moved);
    assert_eq!(hud_pipeline(&mut app).1, destination);
    let exit = match release {
        Release::Compiled => None,
        Release::CloseMenu => Some(MenuBackground::Live),
        Release::ChangeWorld => {
            app.world_mut().insert_resource(MenuBackground::Capture { world: WORLD });
            assert_eq!(next_picture(&mut app, &mut last, moved), LEFT);
            app.world_mut().insert_resource(display(start, 4));
            app.world_mut().insert_resource(MenuBackground::Hold { world: WORLD });
            for _ in 0..4 {
                assert_eq!(next_picture(&mut app, &mut last, moved), LEFT);
            }
            assert_eq!(hud_pipeline(&mut app).1, start);
            Some(MenuBackground::Hold { world: WORLD + 1 })
        }
    };
    if let Some(request) = exit {
        app.world_mut().insert_resource(request);
        let released = app.world().resource::<FrameCount>().0;
        for _ in 0..4 {
            let at = next_picture(&mut app, &mut last, moved);
            if last >= released {
                assert_eq!(at, RIGHT, "{release:?} left a stale image while a shader was pending");
            }
        }
        assert!(last >= released);
    }
    release_shader(&mut app, late);
    wait_for_scene(&mut app, last, moved);
}

fn switch_and_move(app: &mut App, scene: &Scene, destination: Settings) -> u32 {
    let moved = app.world().resource::<FrameCount>().0;
    app.world_mut().get_mut::<Transform>(scene.prop).unwrap().translation.x = OFFSET;
    app.world_mut().get_mut::<Transform>(scene.pose).unwrap().translation.y = -OFFSET;
    app.world_mut().insert_resource(destination);
    app.world_mut().insert_resource(MenuBackground::Hold { world: WORLD });
    moved
}

fn wait_for_scene(app: &mut App, mut last: u32, moved: u32) {
    run_until_compiled(app, |app| {
        if check_picture(app, &mut last, moved) == RIGHT { Ok(()) } else { Err("the ready scene stayed covered".to_owned()) }
    });
}

#[test]
#[ignore = "needs a GPU"]
fn the_menu_keeps_only_the_world_until_the_new_mode_is_ready() {
    switch(CLASSIC, Release::Compiled);
    switch(MODERN, Release::Compiled);
}

#[test]
#[ignore = "needs a GPU"]
fn closing_the_menu_releases_the_world_even_if_a_shader_is_pending() {
    switch(MODERN, Release::CloseMenu);
}

#[test]
#[ignore = "needs a GPU"]
fn a_rapid_switch_keeps_the_picture_only_for_the_same_world() {
    switch(CLASSIC, Release::ChangeWorld);
}

fn pipeline_count(app: &App) -> usize {
    app.sub_app(RenderApp).world().resource::<PipelineCache>().pipelines().count()
}

fn item_pipeline(app: &App, item: Entity) -> CachedRenderPipelineId {
    let views = app.sub_app(RenderApp).world().resource::<SpecializedMaterialPipelineCache>();
    let mut draws = views.values().filter_map(|view| view.get(&MainEntity::from(item)));
    let &id = draws.next().expect("a carried mesh in the HUD view");
    assert!(draws.next().is_none());
    id
}

#[test]
#[ignore = "needs a GPU"]
fn a_standard_material_keeps_its_real_normal_map_variant() {
    let mut app = hud_app(CLASSIC);
    let scene = add_scene(&mut app, Item::Plain);
    settled(&mut app);
    let plain = item_pipeline(&app, scene.item);
    let handle = app.world().get::<MeshMaterial3d<StandardMaterial>>(scene.item).unwrap().0.clone();
    let normal = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
    app.world_mut().resource_mut::<Assets<StandardMaterial>>().get_mut(&handle).unwrap().normal_map_texture = Some(normal);
    settled(&mut app);
    let mapped = item_pipeline(&app, scene.item);
    assert_ne!(mapped, plain);
    let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
    let has_normal = |id| {
        let color = cache.get_render_pipeline_descriptor(id);
        color.fragment.as_ref().unwrap().shader_defs.contains(&"STANDARD_MATERIAL_NORMAL_MAP".into())
    };
    assert!(!has_normal(plain));
    assert!(has_normal(mapped));
    app.world_mut().resource_mut::<Assets<StandardMaterial>>().get_mut(&handle).unwrap().normal_map_texture = None;
    settled(&mut app);
    assert_eq!(item_pipeline(&app, scene.item), plain);
}

fn check_prepared(app: &App, item: Entity, kind: Item, interval: std::ops::Range<usize>, format: TextureFormat, samples: u32) {
    let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
    let id = item_pipeline(app, item);
    let color = cache.get_render_pipeline_descriptor(id);
    assert_eq!(super::target_format(color), Some(format));
    assert_eq!(color.multisample.count, samples);
    assert!(interval.contains(&id.id()), "{kind:?} used pipeline {id:?} for {format:?}, expected it in {interval:?}");
    if matches!(kind, Item::Plain | Item::Skinned(AlphaMode::Opaque)) {
        let depth = RenderPipelineDescriptor { label: Some(DEPTH_LABEL.into()), fragment: None, ..color.clone() };
        let found = cache.pipelines().take(interval.end).any(|p| matches!(&p.descriptor, PipelineDescriptor::RenderPipelineDescriptor(d) if **d == depth));
        assert!(found, "missing early depth for {kind:?} before switching to {format:?}");
    }
}

fn check_first_change(app: &mut App, scene: &Scene, kind: Item, settings: Settings) {
    let destination = if settings.modern_graphics() { MODERN } else { CLASSIC };
    let samples = settings.msaa_samples();
    let mut last = settled(app);
    let late = hold_shader(app);
    assert_eq!(next_picture(app, &mut last, u32::MAX), LEFT);
    app.add_systems(PostUpdate, |ready: Res<CompilingPipelines>| ready.set_shown(true));
    for _ in 0..8 {
        assert_eq!(next_picture(app, &mut last, u32::MAX), LEFT);
    }
    let blocked = pipeline_count(app);
    release_shader(app, late);
    for _ in 0..8 {
        assert_eq!(next_picture(app, &mut last, u32::MAX), LEFT);
    }
    last = settled(app);
    let prepared = pipeline_count(app);
    app.world_mut().insert_resource(MenuBackground::Capture { world: WORLD });
    assert_eq!(next_picture(app, &mut last, u32::MAX), LEFT);
    let moved = switch_and_move(app, scene, settings);
    wait_for_scene(app, last, moved);
    assert_eq!(hud_pipeline(app).1, destination);
    check_prepared(app, scene.item, kind, blocked..prepared, destination, samples);
}

fn first_change(start: TextureFormat, classic_samples: u32, kind: Item) {
    let mut app = hud_app(start);
    app.world_mut().insert_resource(display(start, classic_samples));
    let scene = add_scene(&mut app, kind);
    check_first_change(&mut app, &scene, kind, display(other(start), classic_samples));
}

fn fading_only(format: TextureFormat, samples: u32) -> Settings {
    let base = display(format, samples);
    Settings::read(|query| match query {
        MODERN_AO | MODERN_CONTACT_SHADOWS | MODERN_INDIRECT | MODERN_REFLECTIONS => "0".to_owned(),
        MODERN_FADE_IN => "4".to_owned(),
        _ => base.text(query).to_owned(),
    })
}

#[test]
#[ignore = "needs a GPU"]
fn a_fading_prop_can_supply_the_only_normal_binding_for_a_carried_item() {
    for samples in [1, 4] {
        let kind = Item::Skinned(AlphaMode::Opaque);
        let mut app = hud_app(CLASSIC);
        app.world_mut().insert_resource(fading_only(CLASSIC, samples));
        let scene = add_scene(&mut app, kind);
        let actor = ObjectId::from_index(1);
        let world = app.world_mut();
        let root = world.spawn((ActorModel(actor), Transform::default(), Visibility::default())).id();
        world.entity_mut(scene.prop).insert(ChildOf(root));
        let cull = move |mut facts: ResMut<FrameFacts>| {
            facts.in_play = true;
            facts.eye_to_view_target = Some(0.0);
            facts.cull_distances.insert(actor, 1000.0);
        };
        app.add_systems(Update, cull.after(PlaySystems::Tick).before(SceneViewSystems::Zones));
        check_first_change(&mut app, &scene, kind, fading_only(MODERN, samples));
        let world = app.world_mut();
        let eye = world.query_filtered::<Entity, With<SceneView>>().single(world).unwrap();
        assert!(world.get::<NormalPrepass>(eye).is_some());
        assert!(world.get::<VisibilityRange>(scene.prop).is_some());
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_skinned_slot_stays_live_on_the_first_mode_change() {
    for start in [CLASSIC, MODERN] {
        first_change(start, 4, Item::Skinned(AlphaMode::Opaque));
        first_change(start, 1, Item::Skinned(AlphaMode::Mask(0.5)));
        first_change(start, 4, Item::Skinned(AlphaMode::AlphaToCoverage));
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_plain_slot_stays_live_on_the_first_mode_change() {
    for start in [CLASSIC, MODERN] {
        first_change(start, 4, Item::Plain);
    }
}

fn capture_during_preparation(unrelated: bool) {
    let mut app = hud_app(CLASSIC);
    app.world_mut().insert_resource(display(CLASSIC, 4));
    let scene = add_scene(&mut app, Item::Skinned(AlphaMode::Opaque));
    let mut last = settled(&mut app);
    let late = unrelated.then(|| hold_shader(&mut app));
    app.add_systems(PostUpdate, |ready: Res<CompilingPipelines>| ready.set_shown(true));
    assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);

    app.world_mut().insert_resource(MenuBackground::Capture { world: WORLD });
    assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);
    let late = late.unwrap_or_else(|| hold_shader(&mut app));
    let moved = switch_and_move(&mut app, &scene, display(CLASSIC, 4));
    for _ in 0..8 {
        let seen = next_picture(&mut app, &mut last, moved);
        let held = !unrelated || last < moved;
        assert_eq!(seen, if held { LEFT } else { RIGHT }, "unrelated shader pending at capture {unrelated}, frame {last}");
    }
    assert!(last >= moved);
    release_shader(&mut app, late);
    wait_for_scene(&mut app, last, moved);
}

#[test]
#[ignore = "needs a GPU"]
fn only_the_optional_carried_work_can_be_ignored_at_capture() {
    capture_during_preparation(true);
    capture_during_preparation(false);
}

fn early_switch(start: TextureFormat) {
    let mut app = hud_app(start);
    app.world_mut().insert_resource(display(start, 4));
    let scene = add_scene(&mut app, Item::Skinned(AlphaMode::Opaque));
    let mut last = settled(&mut app);
    let waiting = |app: &App| app.world().resource::<CompilingPipelines>().other_mode_pending();
    assert!(waiting(&app), "no alternate pipeline has been prepared before reveal");
    let late = hold_shader(&mut app);
    assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);
    assert!(app.world().resource::<CompilingPipelines>().count() > 0);
    app.add_systems(PostUpdate, |ready: Res<CompilingPipelines>| ready.set_shown(true));
    for _ in 0..4 {
        assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);
        assert!(waiting(&app));
    }

    let hidden = app.world().resource::<FrameCount>().0;
    let visible = hidden + 3;
    let moving = visible + 1;
    let check = |app: &mut App, last: &mut u32, stop: u32| {
        let above = |n: u32| !(moving..stop).contains(&n) || n.is_multiple_of(2);
        let frame = app.world().resource::<FrameCount>().0;
        app.world_mut().get_mut::<Transform>(scene.pose).unwrap().translation.y = if above(frame) { OFFSET } else { -OFFSET };
        app.update();
        let picture = readback(app).expect("a fresh readback");
        let current = marker(app, &picture).unwrap();
        assert_eq!(current, *last + 1);
        *last = current;
        let shown = !(hidden..visible).contains(&current);
        assert_eq!(objects(&picture), [true, false, shown && above(current), shown && !above(current)], "picture {current}");
    };
    app.world_mut().entity_mut(scene.item).insert(Visibility::Hidden);
    for _ in hidden..visible {
        check(&mut app, &mut last, u32::MAX);
        assert!(!waiting(&app), "hidden items must not delay a mode change");
    }
    app.world_mut().entity_mut(scene.item).insert(Visibility::Inherited);
    check(&mut app, &mut last, u32::MAX);
    assert!(waiting(&app));

    release_shader(&mut app, late);
    let began = std::time::Instant::now();
    let mut available = rustc_hash::FxHashMap::default();
    while waiting(&app) {
        check(&mut app, &mut last, u32::MAX);
        let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
        for (index, pipeline) in cache.pipelines().enumerate() {
            if matches!(pipeline.state, CachedPipelineState::Ok(_)) {
                available.entry(index).or_insert(last);
            }
        }
        assert!(began.elapsed() < super::super::COMPILE_TIMEOUT, "the alternate colour never became ready");
    }
    let released = last;
    let stop = app.world().resource::<FrameCount>().0;
    app.world_mut().insert_resource(MenuBackground::Capture { world: WORLD });
    check(&mut app, &mut last, stop);
    let moved = switch_and_move(&mut app, &scene, display(other(start), 4));
    wait_for_scene(&mut app, last, moved);
    assert_eq!(hud_pipeline(&mut app).1, other(start));
    let used = item_pipeline(&app, scene.item);
    let &at = available.get(&used.id()).expect("the colour used after the switch was ready before capture");
    assert!(released <= at + 1, "colour was ready at {at}, the wait ended at {released}");
}

#[test]
#[ignore = "needs a GPU"]
fn only_a_visible_item_waiting_for_colour_can_delay_an_early_switch() {
    early_switch(CLASSIC);
    early_switch(MODERN);
}

#[derive(Clone, Copy, Debug)]
enum Backlog {
    Idle,
    Compute,
    Mask,
}

fn requested_colour(start: TextureFormat, backlog: Backlog) {
    let mut app = hud_app(start);
    app.world_mut().insert_resource(display(start, 4));
    let scene = add_scene(&mut app, Item::Skinned(AlphaMode::Opaque));
    let mut last = settled(&mut app);
    let late = matches!(backlog, Backlog::Compute).then(|| hold_shader(&mut app));
    assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);
    let status = app.world().resource::<CompilingPipelines>().clone();
    assert!(status.other_mode_pending());
    assert_eq!(status.count() > 0, late.is_some());
    app.add_systems(PostUpdate, |ready: Res<CompilingPipelines>| ready.set_shown(true));
    if matches!(backlog, Backlog::Mask) {
        let index = pipeline_count(&app);
        assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);
        let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
        let mask = cache.pipelines().nth(index).expect("a speculative mask before the click");
        let PipelineDescriptor::RenderPipelineDescriptor(desc) = &mask.descriptor else { panic!("expected a render pipeline") };
        let opaque = cache.get_render_pipeline_descriptor(item_pipeline(&app, scene.item));
        assert_ne!(&**desc, opaque);
        assert_eq!(&without_discard((**desc).clone()), opaque);
        assert_eq!(pipeline_count(&app), index + 1, "only the mask may start before the click");
    }
    let first = pipeline_count(&app);
    app.world_mut().insert_resource(MenuBackground::Preparing);
    assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);
    assert_eq!(pipeline_count(&app), first + 1, "the requested colour must start on the first update, {backlog:?}");
    let began = std::time::Instant::now();
    while status.other_mode_pending() {
        assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);
        assert!(began.elapsed() < super::super::COMPILE_TIMEOUT, "the alternate colour stayed blocked");
    }
    assert_eq!(pipeline_count(&app), first + 1, "no speculative masked or depth draw during the wait");
    if let Some(late) = late {
        assert!(status.count() > 0, "the unrelated job is still pending");
        release_shader(&mut app, late);
        last = settled(&mut app);
    }
    app.world_mut().insert_resource(MenuBackground::Capture { world: WORLD });
    assert_eq!(next_picture(&mut app, &mut last, u32::MAX), LEFT);
    let moved = switch_and_move(&mut app, &scene, display(other(start), 4));
    wait_for_scene(&mut app, last, moved);
    assert_eq!(item_pipeline(&app, scene.item).id(), first, "first request must be the colour actually drawn");
}

#[test]
#[ignore = "needs a GPU"]
fn a_requested_colour_goes_first_even_with_an_unrelated_shader_pending() {
    for start in [CLASSIC, MODERN] {
        requested_colour(start, Backlog::Compute);
        requested_colour(start, Backlog::Idle);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_requested_colour_starts_on_the_update_after_the_mask() {
    for start in [CLASSIC, MODERN] {
        requested_colour(start, Backlog::Mask);
    }
}
