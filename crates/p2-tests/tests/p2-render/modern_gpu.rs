mod common;
#[path = "common/alpha_bitmap.rs"]
mod alpha_bitmap;

use p2_render::lighting::actor_light::ActorLightRecord;
use p2_render::modern::ModernFlags;
use p2_render::post::debug_view::DebugView;
use std::sync::Arc;

use bevy::app::App;
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Camera, Camera3d};
use bevy::color::LinearRgba;
use bevy::ecs::world::World;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::math::{Quat, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::prelude::Transform;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::view::{DebandDither, Msaa, Tonemapping};
use bevy::math::Vec4;
use p2_render::lighting::actor_light::{ActorLitMaterial, HardwareLightUniform, HardwareLighting, SkinnedLighting};
use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
use bevy::light::AmbientLight;
use p2_handoff::ObjectId;
use p2_assets::LightMap;
use p2_host::settings::{MODERN_AO, MODERN_CONTACT_SHADOWS, MODERN_GRAPHICS, Settings};
use p2_render::lighting::lamps::grid::{ShadowSurface, Sides};
use p2_render::world::lightmapped::{BakedLight, LightmappedMaterial, LightmappedPlugin};
use p2_math::Rotator;
use p2_render_cpu::{LightEffect, MeshLight};
use p2_render::lighting::actor_light::LightEnvironment;
use p2_render::lighting::lamps::LampsPlugin;
use p2_render::world::view::{FollowActor, MOVER_LAYER, SUN_VIEW_LAYER, SceneView, ShownScene};
use p2_render::world::world_pass::{WorldCamera, WorldPassPlugin};
use rustc_hash::FxHashMap;

const SUN_LESS: f32 = 0.3;
const SUN_TERM: f32 = 0.2;

const SIZE: u32 = 64;
const CASTER_HALF: f32 = 3.0;
const CASTER_HEIGHT: f32 = 5.0;

const CLEAR: u8 = 43;

fn quad(half: f32, z: f32, light: f32) -> Mesh {
    common::quad(half, z, [light, light, light, 1.0])
}

#[derive(Clone, Copy, PartialEq)]
enum Ground {
    StaticMesh,
    RaisedSheet(DebugView),
    Indoor,
    Actor,
    Bsp(SunRoof),
}

const SUNLIGHT: i32 = 5;

#[derive(Clone, Copy, PartialEq)]
enum SunRoof {
    Open,
    OverNearHalf,
}

fn near_half_roof() -> Vec<[[f32; 3]; 3]> {
    let corner = |x: f32, z: f32| [x, 10.0, z];
    vec![[corner(2.0, -40.0), corner(40.0, -40.0), corner(40.0, 40.0)], [corner(2.0, -40.0), corner(40.0, 40.0), corner(2.0, 40.0)]]
}

fn spawn_bsp_ground(world: &mut World, base: StandardMaterial, placed: Transform) {
    let extension = BakedLight::default();
    let material = world.resource_mut::<Assets<LightmappedMaterial>>().add(LightmappedMaterial { base, extension });
    let grid = |x: f32, z: f32| [0.0, (x + 30.0) / 16.0, (z + 30.0) / 16.0, 2.0];
    let mut charted = quad(30.0, 0.0, 1.0);
    charted.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![grid(-30.0, 30.0), grid(30.0, 30.0), grid(30.0, -30.0), grid(-30.0, -30.0)]);
    let charted = world.resource_mut::<Assets<Mesh>>().add(charted);
    world.spawn((Mesh3d(charted), MeshMaterial3d(material), placed));
}

fn ground_light_map() -> LightMap {
    let mut world_to_light_map = [0.0; 16];
    (world_to_light_map[0], world_to_light_map[5], world_to_light_map[12], world_to_light_map[13]) = (1.0 / 7.5, 1.0 / 7.5, 4.0, 4.0);
    LightMap { texture: 0, surface: 0, zone: 0, offset: [0; 2], size: [8, 8], world_to_light_map, base: [-30.0, -30.0, 0.0], axis_x: [7.5, 0.0, 0.0], axis_y: [0.0, 7.5, 0.0], bitmaps: Vec::new() }
}

fn ground_chart() -> ShadowSurface {
    ShadowSurface { origin: [-30.0, 0.0, -30.0], u: [1.0, 0.0, 0.0], v: [0.0, 0.0, 1.0], normal: [0.0, 1.0, 0.0], size: [5, 5], sides: Sides::One }
}

fn ground_under_and_beside(modern: bool, ground_kind: Ground) -> (u8, u8) {
    ground_with_flag(if modern { 1 } else { 0 }, ground_kind)
}

fn ground_with_flag(flag: u32, ground_kind: Ground) -> (u8, u8) {
    let last = ground_picture(flag, ground_kind, SIZE);
    under_and_beside(&last)
}

fn under_and_beside(frame: &[u8]) -> (u8, u8) {
    let red = |at| frame[((at * SIZE + at) * 4) as usize];
    (red(SIZE / 2), red(4))
}

fn spawn_raised_sheet(world: &mut World, mesh: Handle<Mesh>, facing_up: Transform) {
    let sheet = alpha_bitmap::section(world, mesh, vec![([4; 2], alpha_bitmap::block(0xf800, 0xff).to_vec())]);
    let base = sheet.layers.lit(StandardMaterial {
        base_color_texture: sheet.texture,
        alpha_mode: sheet.alpha_mode,
        ..Default::default()
    });
    let material = MeshLitMaterial { base, extension: DynamicLit::new(&sheet.layers) };
    let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(material);
    let strip = facing_up.with_translation(Vec3::Y * (CASTER_HEIGHT + 3.0)).with_scale(Vec3::new(0.03, 1.0, 1.0));
    world.spawn((Mesh3d(sheet.mesh), MeshMaterial3d(material), strip));
}

fn ground_picture(flag: u32, ground_kind: Ground, size: u32) -> Vec<u8> {
    let (mut app, _) = ground_scene(flag, ground_kind, size);
    settled_ground(&mut app, size)
}

fn ground_scene(flag: u32, ground_kind: Ground, size: u32) -> (App, Handle<StandardMaterial>) {
    let actor = ground_kind == Ground::Actor;
    let seen = RenderLayers::from_layers(&[0, SUN_VIEW_LAYER]);
    let mut app = App::new();
    common::headless_renderer(&mut app);
    app.add_plugins((p2_render::world::mesh_light::MeshLightPlugin, p2_render::lighting::actor_light::ActorLightPlugin, LightmappedPlugin, LampsPlugin, WorldPassPlugin));
    let bsp = matches!(ground_kind, Ground::Bsp(_));
    let occlusion = ground_kind == Ground::RaisedSheet(DebugView::Occlusion);
    app.insert_resource(Settings::read(|query| match query {
        MODERN_GRAPHICS => "True".to_owned(),
        MODERN_AO if occlusion => "3".to_owned(),
        MODERN_CONTACT_SHADOWS if occlusion => "0".to_owned(),
        _ => String::new(),
    }));
    let mut flags = ModernFlags { bits: flag, ..Default::default() };
    if let Ground::RaisedSheet(view) = ground_kind {
        const DEBUG_VIEW_SHIFT: u32 = 12;
        flags.key.debug_views = view != DebugView::Off;
        flags.bits |= (view as u32) << DEBUG_VIEW_SHIFT;
    }
    app.insert_resource(flags);
    let mut lights = FxHashMap::default();
    if bsp {
        let down = Rotator { pitch: -16384, yaw: 0, roll: 0 };
        lights.insert(SUNLIGHT, MeshLight { effect: LightEffect::Sunlight, brightness: 128.0, rotation: down, ..MeshLight::default() });
    }
    let environment = LightEnvironment::new(lights, vec![[0.0; 3]], 1.0);
    let shadow_surfaces: Arc<[ShadowSurface]> = if bsp { Arc::new([ground_chart()]) } else { Arc::new([]) };
    app.insert_resource(ShownScene { lighting: Some(Arc::new(environment)), shadow_surfaces, ..ShownScene::default() });
    let level_casters = match ground_kind {
        Ground::StaticMesh | Ground::RaisedSheet(DebugView::Off) => common::roof(CASTER_HALF, CASTER_HEIGHT).to_vec(),
        Ground::Bsp(SunRoof::OverNearHalf) => near_half_roof(),
        _ => Vec::new(),
    };
    let mut level = common::level_casting(&level_casters);
    if bsp
        && let Some(collision) = level.0.as_mut().and_then(Arc::get_mut)
    {
        collision.model.light_maps = vec![ground_light_map()];
    }
    app.insert_resource(level);
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    let target = common::CapturedFrame::target(world, size);
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        target,
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::from_xyz(0.0, 20.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z),
        seen.clone(),
        AmbientLight { brightness: 0.0, ..AmbientLight::default() },
        (WorldCamera, SceneView::default(), DepthPrepass, NormalPrepass),
    ));
    let facing_up = Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2));
    let baked = if ground_kind == Ground::Indoor { SUN_LESS } else { SUN_LESS + SUN_TERM };
    let ground = world.resource_mut::<Assets<Mesh>>().add(quad(30.0, 0.0, (2.0 * baked).powf(2.2)));
    let extension = DynamicLit::default();
    let texels: Vec<u8> = (0..16).flat_map(|i| { let v = 160 + (i % 3) as u8 * 8; [v, v, v, 255] }).collect();
    let texture = world.resource_mut::<Assets<Image>>().add(Image::new(
        Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
        TextureDimension::D2,
        texels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ));
    if matches!(ground_kind, Ground::RaisedSheet(_)) {
        spawn_raised_sheet(world, ground.clone(), facing_up);
    }
    let base = StandardMaterial { base_color_texture: Some(texture), ..StandardMaterial::default() };
    if actor {
        let mut lighting = SkinnedLighting { ambient: Vec3::splat(0.1), count: 1, ..Default::default() };
        lighting.lights[0] = HardwareLightUniform {
            position: Vec4::new(0.0, 0.0, 0.0, 1e6),
            direction: Vec3::NEG_Y,
            kind: 2,
            color: Vec4::new(0.5, 0.5, 0.5, 0.0),
            attenuation: Vec4::new(1.0, 0.0, 0.0, 0.0),
        };
        let material = world.resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base, extension: HardwareLighting::default() });
        world.spawn((Mesh3d(ground), MeshMaterial3d(material), ActorLightRecord { lighting, ..Default::default() }, facing_up, seen));
    } else if bsp {
        spawn_bsp_ground(world, base, facing_up);
    } else {
        let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base, extension });
        if occlusion {
            let ridge = facing_up.with_translation(Vec3::Y * 3.0).with_scale(Vec3::new(1.0, 0.045, 1.0));
            world.spawn((Mesh3d(ground.clone()), MeshMaterial3d(material.clone()), ridge));
        }
        world.spawn((Mesh3d(ground), MeshMaterial3d(material), facing_up));
    }
    let caster = world.resource_mut::<Assets<Mesh>>().add(quad(CASTER_HALF, 0.0, 1.0));
    let plain = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    let over = facing_up.with_translation(Vec3::new(0.0, CASTER_HEIGHT, 0.0));
    match ground_kind {
        Ground::StaticMesh | Ground::RaisedSheet(_) => {}
        Ground::Actor | Ground::Bsp(_) => {
            let actor = FollowActor { actor: ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
            world.spawn((Mesh3d(caster), MeshMaterial3d(plain.clone()), over, RenderLayers::layer(MOVER_LAYER), actor));
        }
        Ground::Indoor => {
            world.spawn((Mesh3d(caster), MeshMaterial3d(plain.clone()), over, RenderLayers::layer(3)));
        }
    }
    world.spawn(common::modern_sun(LinearRgba::rgb(SUN_TERM, SUN_TERM, SUN_TERM), Vec3::NEG_Y));
    (app, plain)
}

fn settled_ground(app: &mut App, size: u32) -> Vec<u8> {
    let red = |frame: &[u8], x: u32, y: u32| frame[((y * size + x) * 4) as usize];
    let mut ready = 0;
    let start = std::time::Instant::now();
    loop {
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "ground never settled after {ready} ready frames: {}", common::stuck_pipelines(app));
        common::update_and_wait(app);
        let frame = common::CapturedFrame::take(app.world_mut());
        if common::compiling(app) {
            ready = 0;
        } else if let Some(frame) = frame && [4, size - 5].iter().any(|&at| ![0, CLEAR].contains(&red(&frame, at, at))) {
            ready += 1;
            if ready > common::ATLAS_FRAMES {
                return frame;
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_static_mesh_takes_the_suns_shadow_from_the_cube_atlas() {
    let (under, beside) = ground_with_flag(7, Ground::StaticMesh);
    assert!(beside > 0, "the ground did not draw");
    assert!(under + 10 < beside, "no atlas sun shadow on a static mesh: under {under}, beside {beside}");
}

#[test]
#[ignore = "needs a GPU"]
fn the_sun_shadow_on_the_ground_stops_at_a_blended_sheet_above_the_roof() {
    let frame = ground_picture(5, Ground::RaisedSheet(DebugView::Off), SIZE);
    let pixel = |x: u32, y: u32| {
        let start = ((y * SIZE + x) * 4) as usize;
        (frame[start], frame[start + 1])
    };
    let middle = SIZE / 2;
    let floor = middle + 8;
    let (shaded, _) = pixel(floor, middle);
    let (lit, _) = pixel(floor, 4);
    assert!(lit.saturating_sub(shaded) > 10, "missing shadow on exposed ground: {shaded} vs {lit}");
    let (over_shadow, _) = pixel(middle, middle);
    let (over_light, green) = pixel(middle, 4);
    assert!(over_light.saturating_sub(green) > 30, "the red sheet did not draw: {over_light}, {green}");
    assert!(over_shadow.abs_diff(over_light) <= 2, "ground shadow crossed the sheet: {over_shadow} vs {over_light}");
}

#[test]
#[ignore = "needs a GPU with bindless textures"]
fn ground_occlusion_stops_at_a_blended_sheet_above_the_ridge() {
    let frame = ground_picture(5, Ground::RaisedSheet(DebugView::Occlusion), SIZE);
    let visibility = |x: u32, y: u32| frame[((y * SIZE + x) * 4) as usize];
    let middle = SIZE / 2;
    let clear = visibility(middle + 8, 4);
    assert!(clear >= 250, "unobstructed ground visibility: {clear}");
    for y in [middle - 8, middle + 8] {
        for x in [middle - 8, middle + 8] {
            let floor = visibility(x, y);
            assert!(clear.saturating_sub(floor) > 20, "no occlusion beside the ridge at ({x}, {y}): {floor}");
        }
        for x in middle - 2..=middle + 2 {
            let sheet = visibility(x, y);
            assert!(clear.abs_diff(sheet) <= 2, "ground occlusion crossed the sheet at ({x}, {y}): {sheet} vs {clear}");
        }
    }
}

#[test]
#[ignore = "needs a GPU; writes a picture to look at"]
fn the_suns_shadow_from_the_cube_atlas_picture() {
    let frame = ground_picture(7, Ground::StaticMesh, 512);
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sun_atlas.rgba");
    std::fs::write(&path, &frame).expect("the picture written");
    eprintln!("PICTURE {} 512x512", path.display());
}

#[test]
#[ignore = "needs a GPU"]
fn retail_path_has_no_shadow() {
    let (under, beside) = ground_under_and_beside(false, Ground::StaticMesh);
    assert!(beside > 0, "the ground did not draw");
    assert!(under.abs_diff(beside) <= 2, "a shadow with the modern graphics off: under {under}, beside {beside}");
}

#[test]
#[ignore = "needs a GPU"]
fn modern_sunlit_ground_is_neither_black_nor_blown_out() {
    let (under, beside) = ground_with_flag(5, Ground::StaticMesh);
    assert!((20..250).contains(&beside), "sunlit ground out of range: {beside}");
    assert!(under < beside, "the shadow is not darker than the sunlit ground: under {under}, beside {beside}");
}

#[test]
#[ignore = "needs a GPU"]
fn an_actor_takes_a_movers_sun_shadow() {
    let (under, beside) = ground_under_and_beside(true, Ground::Actor);
    assert!(beside > 0, "the model did not draw");
    assert!(under + 10 < beside, "no sun shadow on the actor: under {under}, beside {beside}");
}

#[test]
#[ignore = "needs a GPU"]
fn stationary_cutout_recasts_after_threshold_image_and_pixel_changes() {
    let (mut app, caster) = ground_scene(1, Ground::Actor, SIZE);
    let masks = [128, 255].map(|alpha| {
        app.world_mut().resource_mut::<Assets<Image>>().add(Image::new(
            Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            TextureDimension::D2, vec![255, 255, 255, alpha], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default(),
        ))
    });
    for (index, cutoff, pixels, shadow) in [
        (0, 0.25, None, true),
        (0, 0.75, None, false),
        (1, 0.75, None, true),
        (1, 0.75, Some(0), false),
        (1, 0.75, Some(255), true),
    ] {
        let mask: &Handle<Image> = &masks[index];
        if let Some(alpha) = pixels {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            images.get_mut(mask).unwrap().data.as_mut().unwrap()[3] = alpha;
        } else {
            let mut materials = app.world_mut().resource_mut::<Assets<StandardMaterial>>();
            let mut base = materials.get_mut(&caster).unwrap();
            base.base_color_texture = Some(mask.clone());
            base.alpha_mode = AlphaMode::Mask(cutoff);
        }
        let (under, beside) = under_and_beside(&settled_ground(&mut app, SIZE));
        let correct = if shadow { under.saturating_add(10) < beside } else { under.abs_diff(beside) <= 2 };
        assert!(beside > 20 && correct, "mask {index} cutoff {cutoff} pixel update {pixels:?}: expected shadow {shadow}, under {under}, beside {beside}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_mesh_off_the_caster_layer_casts_no_shadow() {
    let (under, beside) = ground_under_and_beside(true, Ground::Indoor);
    assert!(under.abs_diff(beside) <= 2, "a shadow from a mesh that does not cast: under {under}, beside {beside}");
}

#[test]
#[ignore = "needs a GPU"]
fn gloss_adds_light_and_never_takes_it() {
    let (_, glossy) = ground_with_flag(1, Ground::StaticMesh);
    let (_, matte) = ground_with_flag(5, Ground::StaticMesh);
    assert!(glossy >= matte, "gloss darkened the ground: gloss {glossy}, no gloss {matte}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_bsp_ground_takes_a_movers_sun_shadow_and_its_baked_shadow() {
    let (under, beside) = ground_under_and_beside(true, Ground::Bsp(SunRoof::Open));
    assert!(beside > 20, "the sun does not light the BSP ground: {beside}");
    assert!(under + 10 < beside, "no sun shadow on the BSP ground: under {under}, beside {beside}");
    let (_, roofed) = ground_under_and_beside(true, Ground::Bsp(SunRoof::OverNearHalf));
    assert!(roofed + 10 < beside, "the roof's baked sun shadow does not reach the BSP ground: {roofed} under it against {beside}");
}
