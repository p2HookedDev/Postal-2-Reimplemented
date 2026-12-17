pub(crate) mod atlas;
mod bake;
pub(crate) mod bake_cache;
pub(super) mod book;
mod book_binding;
mod brightness;
mod cells;
mod cube_atlas;
mod decal_bins;
pub mod grid;
mod atlas_draw;
mod mover_pick;
mod movers;
mod resting;
mod screen_ao;
mod screen_texture;
mod sky;
mod sky_light;
mod states;
mod sun_leaves;
mod sun_screen;
mod sun_squares;
pub(crate) use sky_light::sky_light_on;
pub(crate) use sun_squares::sun_caster_reach;
pub use bake::{LightBakes, LoadBake, bakes_at_load};
pub(crate) use bake::{bake_for_load, is_lamp, scene_place, set_load_light_levels};
pub(crate) use book_binding::{AddedMaterials, AtlasSizeSystems, MaterialAtlas, MaterialSlot, follow_atlas};

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use bevy::app::{App, Plugin, PostUpdate, Startup, Update};
use bevy::asset::{AssetEventSystems, Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::camera::{Camera, Projection};
use bevy::ecs::prelude::{Commands, Component, Entity, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy::image::{Image, ImageSampler};
use bevy::math::{UVec2, Vec3};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::renderer::RenderDevice;
use bevy::render::storage::ShaderBuffer;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use bevy::transform::components::Transform;
use p2_assets::Model;
use p2_render_cpu::MeshLight;

use crate::world::components::{MOVER_LAYER, RESTING_PROP_LAYER, SUN_VIEW_LAYER, SceneView};
use p2_host::settings::{ModernLevel, Settings};
use crate::world::level_collision::LevelCollision;
use crate::world::view::SeenWithin;
use crate::world::scene::ZoneCulled;
use crate::lighting::actor_light::{LightEnvironment, reaches_sky};
use crate::world::lightmapped::BakedLight;
use crate::modern::linear_light;
use crate::gpu::compiling::CompilingPipelines;
use crate::world::view::ShownScene;
use atlas::{LampBake, new_atlas};
use states::{LampStates, write_lamp_states};
use bake::{LampJobResult, cached_lamp_job, on_threads};
pub(crate) use book::LampBuffers;
pub(crate) use book_binding::{LampBound, LampReadsBound, LampReads, add_fallback, follow_lamp_reads, lamp_bound};
pub(crate) use brightness::{LampBrightness, LampClock};
pub use brightness::LampSolo;
use brightness::LampBrightnessPlugin;
use decal_bins::DecalBinsPlugin;
use screen_ao::ScreenAoPlugin;
use screen_texture::ScreenTexturePlugin;
use sky_light::SkyLightPlugin;
use sun_leaves::SunLeavesPlugin;
pub use movers::MoverCasts;
use movers::MoverCastsPlugin;
use sky::{SkyBake, bake_sky};
use crate::lighting::lamps::atlas::world_triangles;
use crate::lighting::lamps::book_binding::follow_atlas_binding;

pub const LAMP_SHADOW_SPAN: &str = "lamp_shadows";
const MOST_ATLAS_WIDTH: u32 = 16384;
const MOST_ATLAS_HEIGHT: u32 = 32768;
const LARGEST_TILE_SIDE: u32 = 2048;

const LAMP_SEEN_RADII: f32 = 30.0;
pub(crate) fn place(light: &MeshLight, origin: Vec3) -> Transform {
    let (at, spot) = scene_place(light, origin);
    let at = Transform::from_translation(at);
    spot.map_or(at, |along| at.looking_to(along, Vec3::Y))
}

fn scene_eye(cameras: &Query<(&Transform, &Projection, &Camera), With<SceneView>>) -> Option<Vec3> {
    let Some((eye, Projection::Perspective(_), camera)) = cameras.iter().next() else { return None };
    camera.physical_viewport_size().filter(|size| size.y > 0).map(|_| eye.translation)
}

static MOST_ATLAS_SIDE: AtomicU32 = AtomicU32::new(u32::MAX);

fn atlas_side(level: u8) -> u32 {
    let side = match level {
        0 => 0,
        1 | 2 => 4096,
        _ => 8192,
    };
    side.min(MOST_ATLAS_SIDE.load(Ordering::Relaxed))
}

#[derive(Component)]
pub struct Lamp;

#[derive(Component)]
pub(crate) struct Placed {
    number: u32,
    strength: f32,
    pub(crate) color: Vec3,
    pub(crate) falloff: LampFalloff,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LampFalloff {
    pub(crate) range: f32,
    pub(crate) spot: Option<(Vec3, f32)>,
}

impl LampFalloff {
    pub(crate) fn of(light: &MeshLight, origin: Vec3) -> (Vec3, Self) {
        let (at, spot) = scene_place(light, origin);
        (at, Self { range: light.world_radius(), spot: spot.map(|along| (along, light.cone_sine())) })
    }

    fn light(&self, distance: f32, cosine: impl FnOnce(Vec3) -> f32) -> f32 {
        if distance >= self.range {
            return 0.0;
        }
        let x = distance / self.range;
        let cone = self.spot.map_or(1.0, |(along, sine)| {
            let share = ((cosine(along) - sine) / (1.0 - sine).max(1e-4)).clamp(0.0, 1.0);
            share * share
        });
        (1.0 - x * x * (3.0 - 2.0 * x)) * cone
    }

    pub(crate) fn at_point(&self, to_point: Vec3) -> f32 {
        self.light(to_point.length(), |along| along.dot(to_point.normalize_or_zero()))
    }

    pub(crate) fn at_box(&self, low: Vec3, high: Vec3) -> f32 {
        self.light(Vec3::ZERO.clamp(low, high).length(), |along| {
            let (middle, around) = (0.5 * (low + high), 0.5 * (high - low).length());
            let far = middle.length();
            if far <= around {
                return 1.0;
            }
            ((along.dot(middle) / far).clamp(-1.0, 1.0).acos() - (around / far).asin()).max(0.0).cos()
        })
    }
}

pub(crate) fn lamp_sum<'a>(lamps: impl IntoIterator<Item = (Vec3, &'a Placed)>, point: Vec3, reaches: impl Fn(Vec3) -> bool) -> Vec3 {
    let lit = lamps.into_iter().map(|(at, placed)| (at, placed.color * placed.falloff.at_point(point - at)));
    lit.filter(|&(at, light)| light != Vec3::ZERO && reaches(at)).map(|(_, light)| light).sum()
}

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(crate) struct LampAtlas {
    image: Option<Handle<Image>>,
    bake: Option<Arc<LampBake>>,
    side: u32,
    book: Option<LampBuffers>,
    lamps: usize,
    light_scale: f32,
    pub(super) largest_tile: u32,
    pub(super) lamp_zones: Arc<[[u32; 8]]>,
}

impl LampAtlas {
    pub(crate) fn lamp_reads(&self) -> LampReads {
        let (lists, states) = self.book.as_ref().map(|book| (book.lists.clone(), book.states.clone())).unwrap_or_default();
        LampReads { lists, states, atlas: self.wanted() }
    }
}

#[derive(Resource, Default)]
pub(crate) struct LampSky {
    pub(crate) image: Option<Handle<Image>>,
}

#[derive(Default)]
struct LampJob {
    key: Option<(usize, usize, u32)>,
    task: Option<Task<LampJobResult>>,
    ready: Option<LampJobResult>,
    sky: Option<(std::thread::JoinHandle<SkyBake>, Arc<AtomicBool>)>,
}

fn lamp_zone(light: &MeshLight, model: &Model, lit_zones: &[u8]) -> ZoneCulled {
    let (center, radius) = (<[f32; 3]>::from(light.location), light.world_radius());
    let (min, max) = (center.map(|axis| axis - radius), center.map(|axis| axis + radius));
    let zones = if lit_zones.is_empty() { p2_collision::box_zones(model, min.into(), max.into()) } else { lit_zones.to_vec() };
    ZoneCulled { zones, min, max, only_from: None }
}

fn spawn_lamp(commands: &mut Commands, index: usize, light: &MeshLight, environment: &LightEnvironment, origin: Vec3, zone: ZoneCulled) {
    let [r, g, b] = linear_light(light.color(environment.level_brightness));
    let placed = Placed { number: index as u32, strength: r + g + b, color: Vec3::new(r, g, b), falloff: LampFalloff::of(light, origin).1 };
    let seen = (Lamp, placed, place(light, origin), Visibility::default(), RenderLayers::from_layers(&[SUN_VIEW_LAYER, MOVER_LAYER, RESTING_PROP_LAYER]), zone, SeenWithin(light.world_radius() * LAMP_SEEN_RADII));
    commands.spawn(seen);
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn follow_lamps(
    settings: Res<Settings>,
    shown: Option<Res<ShownScene>>,
    level: Option<Res<LevelCollision>>,
    mut atlas: ResMut<LampAtlas>,
    mut sky: ResMut<LampSky>,
    mut job: Local<LampJob>,
    mut images: ResMut<Assets<Image>>,
    mut shader_buffers: ResMut<Assets<ShaderBuffer>>,
    mut commands: Commands,
    mut lamp_clock: ResMut<LampClock>,
    lamps: Query<Entity, With<Lamp>>,
    compiling: Option<Res<CompilingPipelines>>,
) {
    let modern = settings.modern_graphics();
    let side = atlas_side(settings.modern_level(ModernLevel::ShadowQuality));
    let environment = shown.as_deref().and_then(|shown| shown.lighting.clone()).filter(|_| modern);
    let collision = level.as_ref().and_then(|level| level.0.clone());
    let key = environment.as_ref().zip(collision.as_ref()).map(|(environment, collision)| (Arc::as_ptr(environment).addr(), Arc::as_ptr(collision).addr(), side));
    if job.key != key {
        job.key = key;
        job.task = None;
        job.ready = None;
        lamp_clock.stop();
        if let Some((_, cancel)) = job.sky.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        *sky = LampSky::default();
        atlas.bake = None;
        atlas.book = None;
        atlas.lamp_zones = Arc::default();
        let side = key.map_or(0, |(_, _, side)| side);
        atlas.side = side;
        for entity in &lamps {
            commands.entity(entity).despawn();
        }
        if let (Some(environment), Some(collision), Some(shown)) = (environment.clone(), collision.clone(), shown.as_deref()) {
            let (origin, surfaces, sky_zone) = (shown.origin, shown.shadow_surfaces.clone(), shown.sky_zone);
            job.ready = shown.light_bakes.as_ref().and_then(|bakes| bakes.lamps.take(&side));
            if job.ready.is_none() {
                job.task = Some(AsyncComputeTaskPool::get().spawn(async move {
                    let (world, sunlit) = if side > 0 { world_triangles(&collision, origin, sky_zone) } else { (Vec::new(), 0) };
                    cached_lamp_job(&environment, &collision, (&world, sunlit), &surfaces, origin, side).0
                }));
            }
        }
    }
    let light_scale = light_size_scale(settings.modern_level(ModernLevel::ShadowSoftness));
    if atlas.light_scale != light_scale {
        atlas.light_scale = light_scale;
    }
    let finished = job.sky.take_if(|(thread, _)| thread.is_finished());
    let sky_bake = finished.and_then(|(thread, _)| thread.join().inspect_err(|_| bevy::log::warn_once!("the sky bake stopped with a panic: lamps get no sky light this map")).ok());
    if let Some(SkyBake { size: [width, height], texels }) = sky_bake {
        let mut image = Image::new(Extent3d { width, height, depth_or_array_layers: 1 }, TextureDimension::D2, texels, TextureFormat::R8Unorm, RenderAssetUsages::RENDER_WORLD);
        image.sampler = ImageSampler::linear();
        sky.image = Some(images.add(image));
    }
    if let Some(compiling) = &compiling {
        compiling.set_bake_work(usize::from(job.task.is_some() || job.ready.is_some() || job.sky.is_some()));
    }
    if job.ready.is_none() && !job.task.as_ref().is_some_and(Task::is_finished) {
        return;
    }
    let (Some(environment), Some(shown), Some(model)) = (environment, shown.as_deref(), level.as_ref().and_then(|level| level.model())) else { return };
    let Some(LampJobResult { lights, zones: map, bake, book: data, listed, patches }) = job.ready.take().or_else(|| job.task.take().map(block_on)) else { return };
    if let Some(collision) = collision.filter(|_| !patches.is_empty()) {
        let surfaces = shown.shadow_surfaces.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let solid = {
            let (collision, cancel) = (collision.clone(), cancel.clone());
            move |at: Vec3| cancel.load(Ordering::Relaxed) || p2_collision::point_solid(&collision.model, p2_bevy_assets::from_bevy(at).into())
        };
        let (keyed, stopped) = (collision.clone(), cancel.clone());
        let open = move |from: Vec3, way: Vec3| reaches_sky(&collision, p2_bevy_assets::from_bevy(from).into(), p2_bevy_assets::from_bevy(way).into());
        let traced = move || {
            let place = bake_cache::folder().map(|folder| (folder, bake_cache::sky_key(&keyed, &surfaces, &patches, bake_cache::code_stamp())));
            if let Some(cached) = place.as_ref().and_then(|(folder, key)| bake_cache::load::<SkyBake>(folder, *key)) {
                return cached;
            }
            let baked = bake_sky(&surfaces, &patches, open, solid);
            if let Some((folder, key)) = place.filter(|_| !stopped.load(Ordering::Relaxed))
                && let Err(error) = bake_cache::save(&folder, key, &baked)
            {
                bevy::log::warn_once!("the sky bake cache was not saved in {}: {error}", folder.display());
            }
            baked
        };
        job.sky = std::thread::Builder::new().name("sky bake".into()).spawn(traced).ok().map(|thread| (thread, cancel));
    }
    for (index, (light, zones)) in lights.iter().zip(&map).enumerate() {
        spawn_lamp(&mut commands, index, light, &environment, shown.origin, lamp_zone(light, model, zones));
    }
    lamp_clock.start(&lights, shown.origin);
    if !map.is_empty() {
        let zones: usize = map.iter().map(Vec::len).sum();
        let unknown = map.iter().filter(|zones| zones.is_empty()).count();
        bevy::log::info!("modern lamps: {}, {:.1} zones a lamp on average, {unknown} inside solid with no zone known; {listed}", map.len(), zones as f32 / map.len() as f32);
    }
    let side = atlas.side;
    let most = MOST_ATLAS_SIDE.load(Ordering::Relaxed);
    atlas.largest_tile = (side / 4).clamp(cube_atlas::SMALLEST_SIDE, LARGEST_TILE_SIDE);
    atlas.book = Some(LampBuffers::of(&data, &mut shader_buffers));
    atlas.lamp_zones = Arc::from(data.zone_masks.as_slice());
    atlas.lamps = map.len();
    let size = UVec2::new((2 * side).min(most).min(MOST_ATLAS_WIDTH), (4 * side).min(most).min(MOST_ATLAS_HEIGHT));
    let kept = atlas.image.take().filter(|image| images.get(image).is_some_and(|image| image.size() == size));
    atlas.image = bake.is_some().then(|| kept.unwrap_or_else(|| new_atlas(&mut images, size.to_array(), TextureFormat::R16Float)));
    atlas.bake = bake.map(|mut bake| {
        bake.keep_book(data.header, &data.records, &data.lists[data.header.cells_start as usize..]);
        Arc::new(bake)
    });
}

const SOFTER_LIGHT_SIZE: f32 = 2.0;

fn light_size_scale(softness: u8) -> f32 {
    [0.0, 1.0, SOFTER_LIGHT_SIZE][usize::from(softness.min(2))]
}

pub struct LampsPlugin;

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LampSystems {
    Spawn,
    Brightness,
}

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LampRenderSystems {
    Atlas,
    States,
}

impl Plugin for LampsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LampAtlas>();
        app.init_resource::<LampSky>();
        app.add_systems(Startup, add_fallback);
        app.configure_sets(Update, (LampSystems::Spawn, LampSystems::Brightness).chain().in_set(crate::RenderFollowSystems));
        app.add_systems(Update, follow_lamps.in_set(LampSystems::Spawn));
        follow_atlas::<LampAtlas>(app);
        app.add_systems(PostUpdate, follow_atlas_binding::<LampSky, BakedLight>.after(AtlasSizeSystems).before(AssetEventSystems));
        app.add_plugins((ExtractResourcePlugin::<LampAtlas>::default(), LampBrightnessPlugin, MoverCastsPlugin));
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        app.add_plugins((DecalBinsPlugin, ScreenTexturePlugin, SunLeavesPlugin, ScreenAoPlugin, SkyLightPlugin, sun_screen::SunScreenPlugin));
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.configure_sets(Render, (LampRenderSystems::Atlas, LampRenderSystems::States).chain().in_set(RenderSystems::PrepareResources));
            render.init_resource::<LampStates>();
            render.add_systems(Render, write_lamp_states.in_set(LampRenderSystems::States));
        }
    }

    fn finish(&self, app: &mut App) {
        if let Some(device) = app.world().get_resource::<RenderDevice>() {
            MOST_ATLAS_SIDE.store(1 << device.limits().max_texture_dimension_2d.ilog2(), Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::bake::lamp_record;
    use p2_render_cpu::LightEffect;
    use crate::gpu::shaders::shader_const;

    #[test]
    fn the_lamp_sum_adds_the_lamps_in_range_by_their_falloff() {
        let placed = |color: Vec3, spot| Placed { number: 0, strength: color.element_sum(), color, falloff: LampFalloff { range: 100.0, spot } };
        let (red, blue, down) = (placed(Vec3::X, None), placed(Vec3::Z, None), placed(Vec3::Y, Some((Vec3::NEG_Y, 0.5))));
        let lamps = [(Vec3::ZERO, &red), (Vec3::new(500.0, 0.0, 0.0), &blue), (Vec3::new(0.0, 100.0, 0.0), &down)];
        let open = |_: Vec3| true;
        assert_eq!(lamp_sum(lamps.iter().copied(), Vec3::ZERO, open), Vec3::X);
        let half = lamp_sum(lamps.iter().copied(), Vec3::new(50.0, 0.0, 0.0), open);
        assert!((half - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-6, "{half}");
        let under = lamp_sum(lamps.iter().copied(), Vec3::new(0.0, 50.0, 0.0), open);
        assert!((under - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-6, "{under}");
        assert_eq!(lamp_sum(lamps.iter().copied(), Vec3::new(0.0, 0.0, 300.0), open), Vec3::ZERO);
        let walled = lamp_sum(lamps.iter().copied(), Vec3::new(0.0, 50.0, 0.0), |at: Vec3| at != Vec3::ZERO);
        assert!((walled - Vec3::new(0.0, 0.5, 0.0)).length() < 1e-6, "{walled}");
    }

    #[test]
    fn a_lamp_falls_off_as_half_the_retail_point_light_curve() {
        let light = MeshLight { radius: 7.0, ..MeshLight::default() };
        let range = light.world_radius();
        for step in 1..10 {
            let distance = range * step as f32 / 10.0;
            let retail = light.sample_intensity(p2_math::Vector::new(distance, 0.0, 0.0), p2_math::Vector::new(-1.0, 0.0, 0.0));
            let lamp = LampFalloff { range, spot: None }.at_point(Vec3::new(distance, 0.0, 0.0));
            assert!((2.0 * lamp - retail).abs() < 1e-5, "{distance}: {lamp} {retail}");
        }
    }

    #[test]
    fn a_spot_is_placed_looking_along_its_rotation_and_a_point_light_unturned() {
        let origin = Vec3::new(5.0, -2.0, 1.0);
        let point = MeshLight { location: p2_math::Vector::new(10.0, 20.0, 30.0), rotation: p2_math::Rotator { pitch: -8000, yaw: 12000, roll: 0 }, ..MeshLight::default() };
        let spot = MeshLight { effect: LightEffect::Spotlight, ..point };
        let at = Vec3::from(p2_bevy_assets::to_bevy(point.location)) + origin;
        assert_eq!(place(&point, origin), Transform::from_translation(at));
        let along = Vec3::from(p2_bevy_assets::to_bevy(spot.rotation.vector())).normalize();
        let placed = place(&spot, origin);
        assert!(placed.translation == at && placed.forward().as_vec3().distance(along) < 1e-5, "{placed:?}");
    }

    #[test]
    fn a_box_as_small_as_a_point_gets_the_points_light_and_a_box_the_most_of_its_points() {
        let spot = LampFalloff { range: 500.0, spot: Some((Vec3::new(0.3, -0.9, 0.1).normalize(), 0.6)) };
        for falloff in [LampFalloff { spot: None, ..spot }, spot] {
            for point in [Vec3::new(40.0, -300.0, 20.0), Vec3::new(200.0, -100.0, -50.0), Vec3::new(0.0, 450.0, 0.0), Vec3::new(600.0, 0.0, 0.0)] {
                assert!((falloff.at_box(point, point) - falloff.at_point(point)).abs() < 1e-5, "{point}");
                let (low, high) = (point - Vec3::splat(30.0), point + Vec3::splat(30.0));
                let most = (0..27).map(|at| falloff.at_point(low + Vec3::new((at % 3) as f32, (at / 3 % 3) as f32, (at / 9) as f32) * 30.0)).fold(0.0, f32::max);
                assert!(falloff.at_box(low, high) >= most, "{point}");
            }
        }
        let down = LampFalloff { range: 1000.0, spot: Some((Vec3::NEG_Y, 0.8)) };
        let (low, high) = (Vec3::new(60.0, -120.0, -20.0), Vec3::new(140.0, -40.0, 20.0));
        assert!(down.at_point((low + high) * 0.5) == 0.0 && down.at_box(low, high) > 0.0, "the cone misses the box's middle but meets its edge");
    }

    #[test]
    fn the_lamp_level_sets_the_atlas_side() {
        let table: Vec<u32> = (0..=4).map(atlas_side).collect();
        assert_eq!(table, [0, 4096, 4096, 8192, 8192]);
        assert_eq!(atlas_side(9), atlas_side(4));
    }

    #[test]
    fn the_shader_reads_the_lamp_size_level_where_the_material_writes_it() {
        assert_eq!(shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/lamp_loop.wesl")), "LAMP_SIZE_SHIFT"), f64::from(crate::world::material_class::LEVEL_SHIFT_LAMP_SIZE));
    }

    #[test]
    fn a_lamps_record_holds_its_place_radius_and_colour() {
        let light = MeshLight { location: p2_math::Vector::new(100.0, 200.0, 300.0), radius: 64.0, ..MeshLight::default() };
        let record = lamp_record(&light, 1.0, Vec3::new(1.0, 2.0, 3.0), None);
        let at = Vec3::from(p2_bevy_assets::to_bevy(light.location)) + Vec3::new(1.0, 2.0, 3.0);
        assert_eq!((record.position, record.radius), (at, light.world_radius()));
        assert_eq!(record.color, Vec3::from(linear_light(light.color(1.0))));
        assert_eq!(record.source_size, light.world_radius() * crate::lighting::lamp_size::LAMP_SOURCE_SHARE);
        assert_eq!((record.spot_axis, record.spot_scale, record.spot_offset), (Vec3::ZERO, 0.0, 0.0));
        let crowned = lamp_record(&MeshLight { corona: 160.0, ..light }, 1.0, Vec3::ZERO, Some(30.0));
        assert_eq!(crowned.source_size, crate::lighting::lamp_size::lamp_size(light.world_radius(), Some(160.0), None));
        assert_eq!((record.shadow_size, crowned.shadow_size), (crate::lighting::lamp_size::shadow_size(light.world_radius(), light.brightness, 0.0, None), 30.0));
    }

    #[test]
    fn a_spots_record_holds_its_direction_and_cone() {
        let light = MeshLight { effect: LightEffect::Spotlight, cone: 128, ..MeshLight::default() };
        let record = lamp_record(&light, 1.0, Vec3::ZERO, None);
        assert_eq!(record.radius, light.world_radius());
        let along = Vec3::from(p2_bevy_assets::to_bevy(light.rotation.vector())).normalize();
        assert!(record.spot_axis.distance(along) < 1e-5);
        assert!((record.spot_scale - 2.0).abs() < 1e-5 && (record.spot_offset + 1.0).abs() < 1e-5, "{} {}", record.spot_scale, record.spot_offset);
    }

    #[test]
    fn suns_dynamic_and_special_lights_are_not_lamps() {
        assert!(is_lamp(&MeshLight::default()));
        assert!(!is_lamp(&MeshLight { dynamic: true, ..MeshLight::default() }));
        assert!(!is_lamp(&MeshLight { special_lit: true, ..MeshLight::default() }));
        assert!(!is_lamp(&MeshLight { effect: LightEffect::Sunlight, ..MeshLight::default() }));
        assert!(!is_lamp(&MeshLight { brightness: 0.0, ..MeshLight::default() }));
    }
}
