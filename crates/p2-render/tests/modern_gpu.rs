mod common;

use std::sync::{Arc, Mutex};

use bevy::app::App;
use bevy::asset::{Assets, RenderAssetUsages};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Camera, Camera3d, RenderTarget};
use bevy::color::LinearRgba;
use bevy::ecs::observer::On;
use bevy::ecs::world::World;
use bevy::image::Image;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::math::{Quat, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::prelude::Transform;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::render::view::{DebandDither, Msaa, Tonemapping};
use bevy::math::Vec4;
use p2_render::lighting::actor_light::{ActorLitMaterial, HardwareLightUniform, HardwareLighting, SkinnedLighting};
use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
use bevy::light::AmbientLight;
use p2_handoff::ObjectId;
use p2_assets::LightMap;
use p2_host::settings::{MODERN_GRAPHICS, Settings};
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

/// The ground, and what stands between it and the sun: a level caster over a static mesh, a mover over an actor, and over
/// the indoor ground a mesh that is neither, so it casts no sun shadow.
#[derive(Clone, Copy, PartialEq)]
enum Ground {
    StaticMesh,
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

fn spawn_bsp_ground(world: &mut World, base: StandardMaterial, flag: f32, placed: Transform) {
    let mut extension = BakedLight::default();
    extension.layers.detail.z = flag;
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
    ground_with_flag(if modern { 1.0 } else { 0.0 }, ground_kind)
}

fn ground_with_flag(flag: f32, ground_kind: Ground) -> (u8, u8) {
    let last = ground_picture(flag, ground_kind, SIZE);
    (last[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize], last[((4 * SIZE + 4) * 4) as usize])
}

fn ground_picture(flag: f32, ground_kind: Ground, size: u32) -> Vec<u8> {
    let actor = ground_kind == Ground::Actor;
    let seen = RenderLayers::from_layers(&[0, SUN_VIEW_LAYER]);
    let mut app = App::new();
    common::headless_renderer(&mut app);
    app.add_plugins((p2_render::world::mesh_light::MeshLightPlugin, p2_render::lighting::actor_light::ActorLightPlugin, LightmappedPlugin, LampsPlugin, WorldPassPlugin));
    let bsp = matches!(ground_kind, Ground::Bsp(_));
    app.insert_resource(Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() }));
    let mut lights = FxHashMap::default();
    if bsp {
        let down = Rotator { pitch: -16384, yaw: 0, roll: 0 };
        lights.insert(SUNLIGHT, MeshLight { effect: LightEffect::Sunlight, brightness: 128.0, rotation: down, ..MeshLight::default() });
    }
    let environment = LightEnvironment::new(lights, vec![[0.0; 3]], 1.0);
    let shadow_surfaces: Arc<[ShadowSurface]> = if bsp { Arc::new([ground_chart()]) } else { Arc::new([]) };
    app.insert_resource(ShownScene { lighting: Some(Arc::new(environment)), shadow_surfaces, ..ShownScene::default() });
    let level_casters = match ground_kind {
        Ground::StaticMesh => common::roof(CASTER_HALF, CASTER_HEIGHT).to_vec(),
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
    let mut target = Image::new_target_texture(size, size, TextureFormat::Rgba8UnormSrgb, None);
    target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = world.resource_mut::<Assets<Image>>().add(target);
    let frames = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let store = frames.clone();
    world.spawn(Readback::texture(target.clone())).observe(move |event: On<ReadbackComplete>| {
        store.lock().expect("lock").push(event.data.clone());
    });
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.into()),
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
    let mut extension = DynamicLit::default();
    extension.layers.detail.z = flag;
    let texels: Vec<u8> = (0..16).flat_map(|i| { let v = 160 + (i % 3) as u8 * 8; [v, v, v, 255] }).collect();
    let texture = world.resource_mut::<Assets<Image>>().add(Image::new(
        Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
        TextureDimension::D2,
        texels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ));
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
        let mut extension = HardwareLighting { lighting, ..Default::default() };
        extension.layers.detail.z = flag;
        let material = world.resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base, extension });
        world.spawn((Mesh3d(ground), MeshMaterial3d(material), facing_up, seen));
    } else if bsp {
        spawn_bsp_ground(world, base, flag, facing_up);
    } else {
        let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base, extension });
        world.spawn((Mesh3d(ground), MeshMaterial3d(material), facing_up));
    }
    let caster = world.resource_mut::<Assets<Mesh>>().add(quad(CASTER_HALF, 0.0, 1.0));
    let plain = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    let over = facing_up.with_translation(Vec3::new(0.0, CASTER_HEIGHT, 0.0));
    match ground_kind {
        Ground::StaticMesh => {}
        Ground::Actor | Ground::Bsp(_) => {
            let actor = FollowActor { actor: ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
            world.spawn((Mesh3d(caster), MeshMaterial3d(plain), over, RenderLayers::layer(MOVER_LAYER), actor));
        }
        Ground::Indoor => {
            world.spawn((Mesh3d(caster), MeshMaterial3d(plain), over, RenderLayers::layer(3)));
        }
    }
    world.spawn(common::pool_sun(LinearRgba::rgb(SUN_TERM, SUN_TERM, SUN_TERM), Vec3::NEG_Y));
    let red = |frame: &[u8], x: u32, y: u32| frame[((y * size + x) * 4) as usize];
    let mut shown = None;
    let start = std::time::Instant::now();
    for frame in 0.. {
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "never settled: compiling {}", common::compiling(&app));
        common::update_and_wait(&mut app);
        let frames = frames.lock().expect("lock");
        // Either corner: the BSP control roofs the near one.
        let drawn = |last: &[u8]| [4, size - 5].iter().any(|&at| ![0, CLEAR].contains(&red(last, at, at)));
        if shown.is_none() && frames.last().is_some_and(|last| drawn(last)) {
            shown = Some(frame);
        }
        if shown.is_some_and(|shown| frame > shown + common::POOL_FRAMES) && !common::compiling(&app) {
            break;
        }
    }
    let frames = frames.lock().expect("lock");
    let last = frames.last().expect("no frame read back");
    let pixel = |x: u32, y: u32| &last[((y * size + x) * 4) as usize..((y * size + x) * 4 + 4) as usize];
    assert!(shown.is_some(), "the ground never drew: pixel (4, 4) {:?}, centre {:?}", pixel(4, 4), pixel(size / 2, size / 2));
    last.clone()
}

#[test]
#[ignore = "needs a GPU"]
fn a_static_mesh_takes_the_suns_shadow_from_the_cube_atlas() {
    let (under, beside) = ground_with_flag(7.0, Ground::StaticMesh);
    assert!(beside > 0, "the ground did not draw");
    assert!(under + 10 < beside, "no atlas sun shadow on a static mesh: under {under}, beside {beside}");
}

#[test]
#[ignore = "needs a GPU; writes a picture to look at"]
fn the_suns_shadow_from_the_cube_atlas_picture() {
    let frame = ground_picture(7.0, Ground::StaticMesh, 512);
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
    let (under, beside) = ground_with_flag(5.0, Ground::StaticMesh);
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
fn a_mesh_off_the_caster_layer_casts_no_shadow() {
    let (under, beside) = ground_under_and_beside(true, Ground::Indoor);
    assert!(under.abs_diff(beside) <= 2, "a shadow from a mesh that does not cast: under {under}, beside {beside}");
}

#[test]
#[ignore = "needs a GPU"]
fn gloss_adds_light_and_never_takes_it() {
    let (_, glossy) = ground_with_flag(1.0, Ground::StaticMesh);
    let (_, matte) = ground_with_flag(5.0, Ground::StaticMesh);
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
