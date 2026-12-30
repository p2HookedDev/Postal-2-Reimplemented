mod common;

use p2_render::modern::ModernFlags;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::app::{App, Update};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Camera, Camera3d, ClearColorConfig};
use bevy::color::Color;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::diagnostic::DiagnosticsStore;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::With;
use bevy::ecs::world::World;
use bevy::image::Image;
use bevy::light::{AmbientLight, CascadeShadowConfigBuilder, DirectionalLight};
use bevy::math::{Mat4, Vec3};
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{Mesh, Mesh3d, VertexAttributeValues};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::material::AlphaMode;
use bevy::prelude::Transform;
use bevy::render::diagnostic::RenderDiagnosticsPlugin;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::view::{DebandDither, Msaa, Tonemapping};
use p2_assets::{BspNode, LightMap, Model, Zone};
use p2_collision::MeshSet;
use p2_host::settings::{MODERN_GRAPHICS, MODERN_INDIRECT, MODERN_SHADOW_QUALITY, MODERN_SHADOW_SOFTNESS, Settings};
use p2_render::world::level_collision::{LevelCollision, StaticCollision};
use p2_render::world::view::{FollowActor, MOVER_LAYER, SUN_VIEW_LAYER, SceneView, ShownScene};
use p2_render::lighting::actor_light::LightEnvironment;
use p2_render::lighting::lamps::grid::{ShadowSurface, Sides};
use p2_render::lighting::lamps::{Lamp, LampsPlugin};
use p2_render::world::lightmapped::{BakedLight, LightmappedMaterial, LightmappedPlugin};
use p2_render::world::mesh_light::{DynamicLit, MeshLightPlugin, MeshLitMaterial};
use p2_render::world::placements::retire_fixed;
use p2_render::world::world_pass::{WorldCamera, WorldPassPlugin};
use p2_render::modern::view_ambient;
use p2_handoff::ObjectId;
use p2_math::Vector;
use p2_render_cpu::MeshLight;
use rustc_hash::FxHashMap;

const SIZE: u32 = 64;
const MIN_SCENE_TIME: Duration = Duration::from_millis(700);

struct Room {
    lamp_shadows: &'static str,
    lamp: Vec3,
    lamp_radius: f32,
    casters: Vec<[[f32; 3]; 3]>,
    camera_z: f32,
    ground_half: f32,
    ambients: [f32; 2],
    view: u32,
    mover: Option<(f32, f32, Hung)>,
    fill: Option<Vec3>,
    bsp: bool,
    sheet: bool,
    hard: bool,
}

#[derive(Clone, Copy)]
enum Hung {
    ByItsPlace,
    ByAJoint,
}

fn unreal(point: [f32; 3]) -> [f32; 3] {
    p2_bevy_assets::to_bevy(point)
}

fn zones_split_below_the_eye(eye_zone: u8, floor_zone: u8) -> Model {
    let node = BspNode {
        plane: [0.0, 1.0, 0.0, 200.0],
        node_flags: 0,
        vert_pool: 0,
        surface: 0,
        back: None,
        front: None,
        coplanar: None,
        collision_bound: None,
        render_bound: None,
        zones: [floor_zone, eye_zone],
        num_vertices: 0,
        leaves: [-1, -1],
        section: None,
        first_vertex: 0,
        light_map: None,
    };
    Model { nodes: vec![node], zones: vec![Zone { actor: 0, connectivity: [0; 4], last_render_time: 0.0 }; 3], root_outside: true, ..Model::default() }
}

fn floor_light_map() -> LightMap {
    let mut world_to_light_map = [0.0; 16];
    (world_to_light_map[0], world_to_light_map[9], world_to_light_map[12], world_to_light_map[13]) = (0.01, 0.01, 4.0, 4.0);
    LightMap { texture: 0, surface: 0, zone: 1, offset: [0; 2], size: [8, 8], world_to_light_map, base: [-400.0, 0.0, -400.0], axis_x: [100.0, 0.0, 0.0], axis_y: [0.0, 0.0, 100.0], bitmaps: Vec::new() }
}

fn floor_chart(half: f32) -> ShadowSurface {
    let side = (2.0 * half / 16.0) as u32 + 1;
    ShadowSurface { origin: [-half, -half, 0.0], u: [1.0, 0.0, 0.0], v: [0.0, 1.0, 0.0], normal: [0.0, 0.0, 1.0], size: [side; 2], sides: Sides::One }
}

enum Ground {
    Lit(Handle<MeshLitMaterial>),
    Bsp(Handle<LightmappedMaterial>),
}

fn ready(app: &mut App, room: &Room, ground: &Ground) -> bool {
    let world = app.world_mut();
    let lamps = world.query_filtered::<(), With<Lamp>>().iter(world).count();
    let bound = match ground {
        Ground::Lit(ground) => world.resource::<Assets<MeshLitMaterial>>().get(ground).map(|material| material.base.occlusion_texture.is_some()),
        Ground::Bsp(ground) => world.resource::<Assets<LightmappedMaterial>>().get(ground).map(|material| material.base.occlusion_texture.is_some()),
    };
    lamps > 0 && bound.is_some_and(|bound| room.lamp_shadows == "0" || bound)
}

fn spawn_floor(world: &mut World, room: &Room, base: StandardMaterial, mesh: Handle<Mesh>, ground: &Handle<MeshLitMaterial>) -> Ground {
    if !room.bsp {
        world.spawn((Mesh3d(mesh), MeshMaterial3d(ground.clone()), Transform::default()));
        return Ground::Lit(ground.clone());
    }
    world.insert_resource(ModernFlags { bits: 7, ..Default::default() });
    let material = world.resource_mut::<Assets<LightmappedMaterial>>().add(LightmappedMaterial { base, extension: BakedLight::default() });
    let half = room.ground_half;
    let corner = |x: f32, y: f32| [0.0, (x + half) / 16.0, (y + half) / 16.0, 2.0];
    let mut floor = common::quad(half, 0.0, [1.0; 4]);
    floor.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![corner(-half, -half), corner(half, -half), corner(half, half), corner(-half, half)]);
    let floor = world.resource_mut::<Assets<Mesh>>().add(floor);
    world.spawn((Mesh3d(floor), MeshMaterial3d(material.clone()), Transform::default()));
    Ground::Bsp(material)
}

static ONE_SCENE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn room_scene(room: &Room) -> (ShownScene, Model) {
    let lamp = MeshLight { location: Vector::from(unreal(room.lamp.to_array())), brightness: 128.0, radius: room.lamp_radius, ..MeshLight::default() };
    let mut lights = FxHashMap::default();
    lights.insert(0, lamp);
    if let Some(at) = room.fill {
        lights.insert(1, MeshLight { location: Vector::from(unreal(at.to_array())), ..lamp });
    }
    let mut shown = ShownScene::default();
    let [eye, floor] = room.ambients;
    shown.lighting = Some(Arc::new(LightEnvironment::new(lights, vec![[0.0; 3], [floor; 3], [eye; 3]], 1.0)));
    let mut model = zones_split_below_the_eye(2, 1);
    if room.bsp {
        shown.shadow_surfaces = Arc::new([floor_chart(room.ground_half)]);
        model.light_maps = vec![floor_light_map()];
    }
    (shown, model)
}

struct Drawn {
    frame: Vec<u8>,
}

fn render(room: &Room) -> Drawn {
    render_with_ao(room, None)
}

fn room_settings(room: &Room, ao: Option<u8>) -> Settings {
    use p2_host::settings::{MODERN_AO, MODERN_CONTACT_SHADOWS};
    Settings::read(|query| match query {
        MODERN_GRAPHICS => "True".to_owned(),
        MODERN_SHADOW_QUALITY => room.lamp_shadows.to_owned(),
        MODERN_INDIRECT => "0".to_owned(),
        MODERN_AO => ao.map_or_else(String::new, |level| level.to_string()),
        MODERN_CONTACT_SHADOWS if ao.is_some() => "2".to_owned(),
        MODERN_SHADOW_SOFTNESS => if room.hard { "0" } else { "1" }.to_owned(),
        _ => String::new(),
    })
}

fn render_with_ao(room: &Room, ao: Option<u8>) -> Drawn {
    use p2_host::frame_stats::{Stat, current};
    let _turn = ONE_SCENE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = (current(Stat::AoViews), current(Stat::AoDispatches));
    let frame = settle(&mut stage(room, ao), room);
    if let Some(level) = ao {
        let views = current(Stat::AoViews) - before.0;
        assert!(views > 0, "the AO pass did not run");
        assert_eq!(current(Stat::AoDispatches) - before.1, views * if level == 0 { 2 } else { 3 });
    }
    Drawn { frame }
}

struct Stage {
    app: App,
    floor: Ground,
}

fn stage(room: &Room, ao: Option<u8>) -> Stage {
    let mut app = App::new();
    common::headless_renderer(&mut app);
    app.add_plugins((MeshLightPlugin, LightmappedPlugin, LampsPlugin, WorldPassPlugin, RenderDiagnosticsPlugin));
    app.add_systems(Update, view_ambient);
    app.insert_resource(room_settings(room, ao));
    let (shown, model) = room_scene(room);
    app.insert_resource(shown);
    let collision = StaticCollision {
        model,
        terrains: Vec::new(),
        meshes: Vec::new(),
        mesh_set: MeshSet::default(),
        solid_meshes: Vec::new(),
        solid_set: MeshSet::default(),
        lamp_casters: room.casters.iter().map(|triangle| triangle.map(unreal)).collect(),
        bsp_opaque: Default::default(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    };
    app.insert_resource(LevelCollision(Some(Arc::new(collision))));
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    let target = common::CapturedFrame::target(world, room.view);
    world.spawn((
        Camera3d::default(),
        Camera { clear_color: ClearColorConfig::Custom(Color::srgb(0.0, 0.0, 1.0)), ..Camera::default() },
        target,
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::from_xyz(0.0, 0.0, room.camera_z).looking_at(Vec3::ZERO, Vec3::Y),
        RenderLayers::from_layers(&[0, SUN_VIEW_LAYER]),
        SceneView { position: Vec3::new(0.0, 0.0, room.camera_z), ..SceneView::default() },
        AmbientLight { brightness: 0.0, ..AmbientLight::default() },
        (WorldCamera, DepthPrepass, NormalPrepass),
    ));
    let mesh = world.resource_mut::<Assets<Mesh>>().add(common::quad(room.ground_half, 0.0, [1.0; 4]));
    world.insert_resource(ModernFlags { bits: 7, ..Default::default() });
    let extension = DynamicLit::default();
    let texture = world.resource_mut::<Assets<Image>>().add(Image::new(
        Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
        TextureDimension::D2,
        vec![255; 64],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ));
    let base = StandardMaterial { base_color_texture: Some(texture), ..StandardMaterial::default() };
    let ground = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base: base.clone(), extension });
    let floor = spawn_floor(world, room, base.clone(), mesh, &ground);
    if room.sheet {
        let extension = DynamicLit::default();
        let base = StandardMaterial { base_color: Color::srgba(1.0, 1.0, 1.0, 0.5), alpha_mode: AlphaMode::Blend, ..base };
        let sheet = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base, extension });
        let quad = world.resource_mut::<Assets<Mesh>>().add(common::quad(room.ground_half, 0.5, [1.0; 4]));
        world.spawn((Mesh3d(quad), MeshMaterial3d(sheet), Transform::default()));
    }
    if let Some((half, height, hung)) = room.mover {
        let mut mesh = common::quad(half, 0.0, [1.0; 4]);
        let corners = mesh.count_vertices();
        let actor = FollowActor { actor: ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
        let cast = RenderLayers::layer(MOVER_LAYER);
        match hung {
            Hung::ByItsPlace => {
                let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
                world.spawn((Mesh3d(mesh), MeshMaterial3d(ground), Transform::from_xyz(0.0, 0.0, height), cast, actor));
            }
            Hung::ByAJoint => {
                mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; corners]));
                mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0f32, 0.0, 0.0, 0.0]; corners]);
                let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
                let joint = world.spawn(Transform::from_xyz(0.0, 0.0, height)).id();
                let inverse_bindposes = world.resource_mut::<Assets<SkinnedMeshInverseBindposes>>().add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
                world.spawn((Mesh3d(mesh), MeshMaterial3d(ground), Transform::default(), cast, actor, SkinnedMesh { inverse_bindposes, joints: vec![joint] }));
            }
        }
    }
    let no_sun = DirectionalLight { color: Color::BLACK, illuminance: 1.0, shadow_maps_enabled: false, affects_lightmapped_mesh_diffuse: false, ..DirectionalLight::default() };
    let cascades = CascadeShadowConfigBuilder { overlap_proportion: 0.1, ..CascadeShadowConfigBuilder::default() }.build();
    world.spawn((no_sun, cascades, Transform::default().looking_to(Vec3::NEG_Z, Vec3::Y), RenderLayers::from_layers(&[SUN_VIEW_LAYER, MOVER_LAYER])));
    Stage { app, floor }
}

fn settle(Stage { app, floor }: &mut Stage, room: &Room) -> Vec<u8> {
    let start = Instant::now();
    let mut readbacks = 0;
    loop {
        common::update_and_wait(app);
        let frame = common::CapturedFrame::take(app.world_mut());
        let centre = frame.as_ref().map(|pixels| {
            let at = ((room.view / 2 * room.view + room.view / 2) * 4) as usize;
            [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
        });
        let is_ready = ready(app, room, floor);
        let timed = room.lamp_shadows == "0" || app.world().resource::<DiagnosticsStore>().iter().any(|diagnostic| {
            diagnostic.path().as_str() == "render/lamp_shadows/elapsed_gpu" && diagnostic.measurement().is_some_and(|latest| latest.time >= start)
        });
        let compiling = common::compiling(app);
        assert!(start.elapsed() < Duration::from_secs(60), "the scene never settled: centre {centre:?}, ready {is_ready}, lamp shadows timed {timed}, compiling {compiling}");

        if compiling || !is_ready || !timed || centre.is_none_or(|[r, _, b, _]| r != b) {
            readbacks = 0;
            continue;
        }
        if readbacks > 40 && start.elapsed() > MIN_SCENE_TIME && let Some(pixels) = frame {
            return pixels;
        }
        readbacks += 1;
    }
}

fn red(frame: &[u8], x: u32, y: u32) -> u32 {
    u32::from(frame[((y * SIZE + x) * 4) as usize])
}

#[test]
#[ignore = "needs a GPU"]
fn contact_only_skips_pyramid_and_ao_restores_it() {
    for level in [0, 2] {
        let room = blocked_floor("1");
        render_with_ao(&room, Some(level));
    }
}

fn blocked_floor(lamp_shadows: &'static str) -> Room {
    let (near, far, height) = (-10.0, -400.0, 50.0);
    Room {
        lamp_shadows,
        lamp: Vec3::new(0.0, 0.0, 100.0),
        lamp_radius: 11.0,
        casters: vec![
            [[far, far, height], [near, far, height], [near, -far, height]],
            [[far, far, height], [near, -far, height], [far, -far, height]],
        ],
        camera_z: 400.0,
        ground_half: 400.0,
        ambients: [0.0; 2],
        view: SIZE,
        mover: None, fill: None, bsp: false, sheet: false, hard: false,
    }
}

fn blocked_floor_seen_close() -> Room {
    let (near, far, height, floor) = (-10.0, -400.0, 150.0, 400.0);
    Room {
        lamp_shadows: "3",
        lamp: Vec3::new(0.0, 0.0, 200.0),
        lamp_radius: 20.0,
        casters: vec![
            [[far, far, height], [near, far, height], [near, -far, height]],
            [[far, far, height], [near, -far, height], [far, -far, height]],
            [[-floor, -floor, 0.0], [floor, -floor, 0.0], [floor, floor, 0.0]],
            [[-floor, -floor, 0.0], [floor, floor, 0.0], [-floor, floor, 0.0]],
        ],
        camera_z: 140.0,
        ground_half: 400.0,
        ambients: [0.0; 2],
        view: 512,
        mover: None, fill: None, bsp: false, sheet: false, hard: false,
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_lamp_lights_the_floor_and_its_atlas_shadows_the_blocked_side() {
    let frame = render(&blocked_floor("3")).frame;
    let (under, open, blocked) = (red(&frame, SIZE / 2, SIZE / 2), red(&frame, 48, SIZE / 2), red(&frame, 15, SIZE / 2));
    assert!(under > 40, "the floor under the lamp is not lit: {under}");
    assert!(blocked + 30 < open, "no atlas shadow behind the blocker: blocked {blocked}, open {open}, under {under}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_retired_fixed_prop_gives_the_floor_its_lamp_light_back() {
    const PROP: ObjectId = ObjectId::from_index(1);
    let _turn = ONE_SCENE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let room = Room { casters: Vec::new(), ..blocked_floor("3") };
    let mut stage = stage(&room, None);
    let world = stage.app.world_mut();
    let corners = [[0.0, 0.0, -800.0], [0.0, 0.0, 800.0], [-800.0, 0.0, 0.0]];
    let location = unreal([-10.0, 0.0, 50.0]).into();
    let parts = common::placed_panels(world, "retired-plate-lamp", corners, &[(PROP, location, 1.0)]);
    world.insert_resource(parts.placements);
    let mut level = world.resource_mut::<LevelCollision>();
    let collision = level.0.as_mut().and_then(Arc::get_mut).expect("a level nothing shares yet");
    (collision.lamp_casters, collision.fixtures) = (parts.lamp_casters, parts.fixtures);

    let look = |stage: &mut Stage| {
        let frame = settle(stage, &room);
        let world = stage.app.world_mut();
        let lamps: Vec<_> = world.query_filtered::<Entity, With<Lamp>>().iter(world).collect();
        ([15, 48].map(|x| red(&frame, x, SIZE / 2)), lamps)
    };
    let ([blocked, open], lamps) = look(&mut stage);
    assert_eq!(lamps.len(), 1);
    assert!(blocked + 30 < open, "the standing prop casts no lamp shadow: blocked {blocked}, open {open}");

    retire_fixed(stage.app.world_mut(), [PROP]);
    let ([freed, beside], kept) = look(&mut stage);
    assert!(beside.abs_diff(open) <= 2, "the open side changed from {open} to {beside}");
    assert!(freed.abs_diff(beside) <= 3, "the retired prop still blocks its lamp: {freed} against {beside} on the open side");
    assert_eq!(kept, lamps, "the lamps were spawned again");
}

#[test]
#[ignore = "needs a GPU"]
fn a_floor_seen_close_is_shaded_on_the_blocked_side() {
    let room = blocked_floor_seen_close();
    let frame = render(&room).frame;
    let red = |x: u32| u32::from(frame[((room.view / 2 * room.view + x) * 4) as usize]);
    let (under, open, blocked) = (red(room.view / 2), red(140), red(20));
    assert!(under > 40, "the floor under the lamp is not lit: {under}");
    assert!(blocked + 30 < open, "no shadow behind the blocker: blocked {blocked}, open {open}, under {under}");
}

fn linear_centre(frame: &[u8]) -> f32 {
    let byte = f32::from(frame[((256 * 512 + 256) * 4) as usize]) / 255.0;
    if byte <= 0.04045 { byte / 12.92 } else { ((byte + 0.055) / 1.055).powf(2.4) }
}

fn floor_under_a_mover(mover: Option<(f32, f32, Hung)>) -> Room {
    let floor = 400.0;
    Room {
        lamp_shadows: "3",
        lamp: Vec3::new(0.0, 0.0, 200.0),
        lamp_radius: 20.0,
        casters: vec![[[-floor, -floor, 0.0], [floor, -floor, 0.0], [floor, floor, 0.0]], [[-floor, -floor, 0.0], [floor, floor, 0.0], [-floor, floor, 0.0]]],
        camera_z: 140.0,
        ground_half: 400.0,
        ambients: [0.0; 2],
        view: 512,
        mover,
        fill: None,
        bsp: false,
        sheet: false,
        hard: false,
    }
}

fn a_mover_shades_only_the_floor_under_it(hung: Hung) {
    let middle_row = |frame: &[u8], x: u32| u32::from(frame[((256 * 512 + x) * 4) as usize]);
    let open = render(&floor_under_a_mover(None)).frame;
    let shaded = render(&floor_under_a_mover(Some((20.0, 100.0, hung)))).frame;
    let (under, beside) = (middle_row(&shaded, 256), middle_row(&shaded, 480));
    assert!(middle_row(&open, 256) > 40, "the floor under the lamp is not lit: {}", middle_row(&open, 256));
    assert!(under + 30 < middle_row(&open, 256), "the mover casts no shadow under it: {under} against {} without it", middle_row(&open, 256));
    assert!(beside.abs_diff(middle_row(&open, 480)) <= 3, "the mover's shadow reaches the open floor: {beside} against {}", middle_row(&open, 480));
}

#[test]
#[ignore = "needs a GPU"]
fn a_mover_shades_the_floor_under_it_through_its_lamps_cube_atlas_faces() {
    a_mover_shades_only_the_floor_under_it(Hung::ByItsPlace);
}

#[test]
#[ignore = "needs a GPU"]
fn a_skinned_mover_casts_into_its_lamps_cube_atlas_faces_from_where_its_joint_holds_it() {
    a_mover_shades_only_the_floor_under_it(Hung::ByAJoint);
}

#[test]
#[ignore = "needs a GPU"]
fn a_mover_near_the_floor_leaves_the_ambient_light_under_it_to_ssao() {
    for eye in [140.0, 1300.0] {
        let under = |height: f32| {
            let mut room = floor_under_a_mover(Some((20.0, height, Hung::ByItsPlace)));
            (room.ambients, room.camera_z) = ([0.5; 2], eye);
            linear_centre(&render(&room).frame)
        };
        let (far, near) = (under(100.0), under(12.0));
        assert!(far > 0.02, "the ambient light does not reach the floor seen from {eye}: {far}");
        assert!((near - far).abs() <= 0.02 * far, "a mover near the floor changes the ambient under it, seen from {eye}: {near} against {far}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_shadow_takes_its_lamps_share_of_the_light_and_no_more() {
    let aside = Vec3::new(150.0, 0.0, 200.0);
    let mover = Some((20.0, 100.0, Hung::ByItsPlace));
    let alone = linear_centre(&render(&floor_under_a_mover(None)).frame);
    let other = linear_centre(&render(&Room { lamp: aside, ..floor_under_a_mover(None) }).frame);
    let both = linear_centre(&render(&Room { fill: Some(aside), ..floor_under_a_mover(None) }).frame);
    let shaded = linear_centre(&render(&Room { fill: Some(aside), ..floor_under_a_mover(mover) }).frame);
    let share = other / (alone.sqrt() + other.sqrt()).powi(2);
    let linear = other / (alone + other);
    assert!(alone > 0.02 && other > 0.01 && linear - share > 0.1, "the lamps do not tell the two rules apart: {alone}, {other}");
    assert!((shaded / both - share).abs() < 0.07, "the floor under the mover keeps {} of its light, its other lamp's share in display light is {share} (in linear light: {linear})", shaded / both);
}

#[test]
#[ignore = "needs a GPU"]
fn a_lamp_a_wall_hides_adds_no_light_to_what_another_lamp_lights() {
    let aside = Vec3::new(150.0, 0.0, 200.0);
    let (low, high, height) = ([55.0, -20.0], [95.0, 20.0], 100.0);
    let hiding = [[[low[0], low[1], height], [high[0], low[1], height], [high[0], high[1], height]], [[low[0], low[1], height], [high[0], high[1], height], [low[0], high[1], height]]];
    let walled = |fill: Option<Vec3>| {
        let mut room = Room { fill, ..floor_under_a_mover(None) };
        room.casters.extend(hiding);
        room
    };
    let alone = linear_centre(&render(&walled(None)).frame);
    let open = linear_centre(&render(&Room { fill: Some(aside), ..floor_under_a_mover(None) }).frame);
    let hidden = linear_centre(&render(&walled(Some(aside))).frame);
    assert!(alone > 0.02 && open > 1.3 * alone, "the second lamp adds too little to tell: alone {alone}, both {open}");
    assert!((hidden / alone - 1.0).abs() < 0.05, "a lamp behind a wall changes the floor's light: {hidden} against {alone} without it ({open} with it in the open)");
}

#[test]
#[ignore = "needs a GPU"]
fn a_see_through_sheet_on_the_floor_takes_the_floors_lamp_shadow() {
    let frame = render(&Room { sheet: true, ..blocked_floor("3") }).frame;
    let (open, blocked) = (red(&frame, 48, SIZE / 2), red(&frame, 15, SIZE / 2));
    assert!(open > 40, "the sheet over the open floor is not lit: {open}");
    assert!(blocked + 30 < open, "no lamp shadow on the sheet: blocked {blocked}, open {open}");
}

#[test]
#[ignore = "needs a GPU"]
fn without_lamp_shadows_the_blocked_side_is_as_bright_as_the_open_side() {
    let frame = render(&blocked_floor("0")).frame;
    let (open, blocked) = (red(&frame, 48, SIZE / 2), red(&frame, 15, SIZE / 2));
    assert!(open > 20, "the open floor is not lit: {open}");
    assert!(blocked.abs_diff(open) <= 3, "a lamp shadow with lamp shadows off: blocked {blocked}, open {open}");
}

fn bsp_floor(lamp_shadows: &'static str) -> Room {
    Room { bsp: true, ..blocked_floor(lamp_shadows) }
}

fn check_bsp_shadow(frame: &[u8]) {
    let (blocked, open) = (red(frame, 15, SIZE / 2), red(frame, 48, SIZE / 2));
    assert!(open > 20, "the open half of the floor is dark: {open}");
    assert!(blocked + 20 < open, "no shadow behind the blocker: blocked {blocked}, open {open}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_late_floor_shader_needs_a_fresh_readback_after_the_queue_empties() {
    use bevy::ecs::prelude::ResMut;
    use bevy::pbr::MaterialExtension;
    use bevy::shader::{Shader, ShaderRef};

    let _turn = ONE_SCENE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let room = bsp_floor("3");
    let mut scene = stage(&room, None);
    let world = scene.app.world_mut();
    world.query_filtered::<&mut Camera, With<SceneView>>().single_mut(world).expect("one scene camera").clear_color = ClearColorConfig::Custom(Color::BLACK);
    let ShaderRef::Handle(handle) = BakedLight::fragment_shader() else { panic!("no floor shader handle") };
    let mut held = world.resource_mut::<Assets<Shader>>().remove(handle.id());
    assert!(held.is_some());
    let start = Instant::now();
    scene.app.add_systems(Update, move |mut shaders: ResMut<Assets<Shader>>| {
        if start.elapsed() >= MIN_SCENE_TIME && let Some(shader) = held.take() {
            shaders.insert(handle.id(), shader).expect("put the floor shader back");
        }
    });
    check_bsp_shadow(&settle(&mut scene, &room));
}

#[test]
#[ignore = "needs a GPU"]
fn a_bsp_floor_takes_its_lamps_shadow_from_the_atlas() {
    check_bsp_shadow(&render(&bsp_floor("3")).frame);
    let off = render(&bsp_floor("0")).frame;
    let (blocked, open) = (red(&off, 15, SIZE / 2), red(&off, 48, SIZE / 2));
    assert!(open > 20 && open.abs_diff(blocked) <= 3, "with lamp shadows off the floor still shades: blocked {blocked} against {open}");
}
fn posts() -> Vec<[[f32; 3]; 3]> {
    let mut casters = Vec::new();
    for (x, y) in (-6..=6).flat_map(|x| (-6..=6).map(move |y| (60.0 * x as f32, 60.0 * y as f32))) {
        for [dx, dy] in [[5.0, 0.0], [0.0, 5.0]] {
            let [a, b, c, d] = [[x - dx, y - dy, 0.0], [x + dx, y + dy, 0.0], [x + dx, y + dy, 40.0], [x - dx, y - dy, 40.0]];
            casters.extend([[a, b, c], [a, c, d]]);
        }
    }
    casters
}

#[test]
#[ignore = "needs a GPU"]
fn a_mover_shades_a_bsp_floor_under_it() {
    let middle_row = |frame: &[u8], x: u32| u32::from(frame[((256 * 512 + x) * 4) as usize]);
    let bsp = |mover| Room { lamp: Vec3::new(0.0, 0.0, 190.0), bsp: true, ..floor_under_a_mover(mover) };
    let open = render(&bsp(None)).frame;
    let shaded = render(&bsp(Some((20.0, 100.0, Hung::ByItsPlace)))).frame;
    let (under, beside) = (middle_row(&shaded, 256), middle_row(&shaded, 480));
    assert!(middle_row(&open, 256) > 40, "the BSP floor under the lamp is not lit: {}", middle_row(&open, 256));
    assert!(under + 30 < middle_row(&open, 256), "the mover casts no shadow on the BSP floor: {under} against {} without it", middle_row(&open, 256));
    assert!(beside.abs_diff(middle_row(&open, 480)) <= 3, "the mover's shadow reaches the open floor: {beside} against {}", middle_row(&open, 480));
}

fn canopy() -> Vec<[[f32; 3]; 3]> {
    let mut seed = 7u32;
    let mut next = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    let mut casters = Vec::new();
    for _ in 0..1500 {
        let (x, y, side) = (-300.0 + 600.0 * next(), -300.0 + 600.0 * next(), 3.0 + 4.0 * next());
        let [a, b, c, d] = [[x - side, y - side, 120.0], [x + side, y - side, 120.0], [x + side, y + side, 120.0], [x - side, y + side, 120.0]];
        casters.extend([[a, b, c], [a, c, d]]);
    }
    casters
}

#[test]
#[ignore = "needs a GPU; writes a picture to look at"]
fn a_canopy_dapples_the_floor_picture() {
    let room = Room { casters: canopy(), lamp: Vec3::new(0.0, 0.0, 250.0), view: 1024, ..blocked_floor("4") };
    let frame = render(&room).frame;
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("canopy_floor.rgba");
    std::fs::write(&path, &frame).expect("the picture written");
    eprintln!("PICTURE {} {}x{}", path.display(), room.view, room.view);
}

#[test]
#[ignore = "needs a GPU; writes a picture to look at"]
fn posts_in_grazing_light_picture() {
    let room = Room { casters: posts(), lamp: Vec3::new(150.0, 0.0, 25.0), view: 1024, hard: true, ..blocked_floor("4") };
    let frame = render(&room).frame;
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("posts_grazing.rgba");
    std::fs::write(&path, &frame).expect("the picture written");
    eprintln!("PICTURE {} {}x{}", path.display(), room.view, room.view);
}

#[test]
#[ignore = "needs a GPU; writes a picture to look at"]
fn soft_posts_from_the_cube_atlas_picture() {
    let room = Room { casters: posts(), lamp: Vec3::new(150.0, 0.0, 25.0), view: 1024, ..blocked_floor("4") };
    let frame = render(&room).frame;
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("posts_soft_atlas.rgba");
    std::fs::write(&path, &frame).expect("the picture written");
    eprintln!("PICTURE {} {}x{}", path.display(), room.view, room.view);
}
