pub(crate) mod atlas;
pub(crate) mod bake_cache;
pub(super) mod book;
mod book_binding;
mod brightness;
mod cells;
mod decal_bins;
pub mod grid;
mod lamp_screen;
mod mover_pass;
mod mover_pick;
mod movers;
mod page_bounds;
mod page_pool;
mod resting;
mod retail_shadows;
mod pages;
mod screen_ao;
mod shadow_mask;
mod sky;
mod sky_light;
mod sun_leaves;
mod sun_squares;
pub(crate) use sky_light::sky_light_on;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use bevy::app::{App, Plugin, PostUpdate, Startup, Update};
use bevy::asset::{Asset, AssetEvent, AssetEventSystems, Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::camera::{Camera, Projection};
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::message::{MessageCursor, Messages};
use bevy::ecs::prelude::{Commands, Component, Entity, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy::image::{Image, ImageSampler};
use bevy::math::{UVec2, Vec3};
use bevy::pbr::{ExtendedMaterial, MaterialExtension, StandardMaterial};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::renderer::RenderDevice;
use bevy::render::storage::ShaderBuffer;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use bevy::transform::components::Transform;
use p2_assets::Model;
use p2_render_cpu::{LightEffect, MeshLight};

use crate::world::components::{MOVER_LAYER, RESTING_PROP_LAYER, SUN_VIEW_LAYER, SceneView};
use p2_host::settings::{MODERN_RETAIL_SHADOWS, ModernLevel, Settings};
use crate::world::level_collision::{LevelCollision, StaticCollision};
use crate::world::view::SeenWithin;
use crate::world::scene::ZoneCulled;
use crate::lighting::actor_light::{HardwareLighting, LightEnvironment, reaches_sky};
use crate::world::blended::OpaqueDecals;
use crate::world::lightmapped::BakedLight;
use crate::world::mesh_light::DynamicLit;
use crate::modern::linear_light;
use crate::world::terrain_material::{TerrainLayer, TerrainLayers};
use crate::world::view::ShownScene;
use atlas::{ATLAS_UNITS, LampBake, LampStates, lamp_bake, new_atlas, world_masked, world_triangles, write_lamp_states};
use mover_pass::StaticCastersReady;
use book::{BookData, LampRecord, PoolParams, screen_buffers};
pub(crate) use book::LampBuffers;
pub(crate) use book_binding::{LampBound, PoolBound, PoolReads, add_fallback, follow_pool, lamp_bound};
pub(crate) use brightness::{LampBrightness, LampClock};
pub use brightness::LampSolo;
use brightness::LampBrightnessPlugin;
use decal_bins::DecalBinsPlugin;
use screen_ao::ScreenAoPlugin;
use shadow_mask::ShadowMaskPlugin;
use sky_light::SkyLightPlugin;
use sun_leaves::SunLeavesPlugin;
use cells::{CellLamp, book_data, lamp_cells, level_bounds};
pub use movers::MoverCasts;
pub use page_pool::{PoolCounts, PoolTally};
use movers::MoverCastsPlugin;
use grid::{PatchBox, ShadowSurface, cut, patch_box};
use retail_shadows::{RetailLight, RetailShadows};
use sky::{SkyBake, bake_sky};

pub const LAMP_SHADOW_SPAN: &str = "lamp_shadows";

/// Constants here mirror `lamp_tiles.wesl` and `lamp_loop.wesl`.
const LAMP_SEEN_RADII: f32 = 30.0;
const SHADOWED_CELL: f32 = 128.0;
const UNSHADOWED_CELL: f32 = 512.0;
const ITEMS_PER_BATCH: usize = 8;

pub(crate) fn in_bake_pool<R: Send>(work: impl FnOnce() -> R + Send) -> R {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    let pool = POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(1, |threads| (threads.get() / 2).max(1));
        rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|index| format!("light bake {index}")).build().ok()
    });
    match pool {
        Some(pool) => pool.install(work),
        None => work(),
    }
}

fn on_threads<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    use rayon::prelude::*;
    in_bake_pool(|| (0..count).into_par_iter().with_min_len(ITEMS_PER_BATCH).map(work).collect())
}

fn lamp_record(light: &MeshLight, level_brightness: f32, origin: Vec3, fixture: Option<f32>) -> LampRecord {
    let (position, spot) = scene_place(light, origin);
    let record = LampRecord {
        position,
        radius: light.world_radius(),
        color: Vec3::from(linear_light(light.color(level_brightness))),
        source_size: crate::lighting::lamp_size::lamp_size(light.world_radius(), Some(light.corona), None),
        shadow_size: crate::lighting::lamp_size::shadow_size(light.world_radius(), light.brightness, light.corona, fixture),
        ..LampRecord::default()
    };
    let Some(spot_axis) = spot else { return record };
    let spot_scale = 1.0 / (1.0 - light.cone_sine()).max(1e-4);
    LampRecord { spot_axis, spot_scale, spot_offset: -light.cone_sine() * spot_scale, ..record }
}

pub(crate) fn scene_place(light: &MeshLight, origin: Vec3) -> (Vec3, Option<Vec3>) {
    let spot = matches!(light.effect, LightEffect::StaticSpot | LightEffect::Spotlight).then(|| Vec3::from(p2_bevy_assets::to_bevy(light.rotation.vector())).normalize_or_zero());
    (Vec3::from(p2_bevy_assets::to_bevy(light.location)) + origin, spot)
}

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

#[derive(Clone, Copy, Debug, PartialEq)]
struct LampQuality {
    atlas_side: u32,
    texel_pixels: f32,
}

fn lamp_quality(level: u8) -> LampQuality {
    let (atlas_side, texel_pixels) = match level {
        0 => (0, 2.0),
        1 => (4096, 2.0),
        2 => (4096, 1.5),
        3 => (8192, 1.0),
        _ => (8192, 0.75),
    };
    LampQuality { atlas_side: atlas_side.min(MOST_ATLAS_SIDE.load(Ordering::Relaxed)), texel_pixels }
}

pub(crate) fn is_lamp(light: &MeshLight) -> bool {
    !light.dynamic && !light.special_lit && light.effect != LightEffect::Sunlight && light.color(1.0).iter().sum::<f32>() > 0.0
}

fn map_lamps(environment: &LightEnvironment) -> (Vec<MeshLight>, Vec<i32>) {
    let mut lamps: Vec<(i32, MeshLight)> = environment.lights.iter().filter(|(_, light)| is_lamp(light)).map(|(&key, &light)| (key, light)).collect();
    lamps.sort_by(|(a_key, a), (b_key, b)| <[f32; 3]>::from(a.location).partial_cmp(&<[f32; 3]>::from(b.location)).unwrap_or(std::cmp::Ordering::Equal).then(a_key.cmp(b_key)));
    lamps.into_iter().map(|(key, light)| (light, key)).unzip()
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

    /// A spot's cone meets the box's bounding sphere.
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
pub struct LampAtlas {
    image: Option<Handle<Image>>,
    bake: Option<Arc<LampBake>>,
    side: u32,
    book: Option<LampBuffers>,
    lamps: usize,
    /// The main camera's size the lamp screen buffers were made for.
    screen: UVec2,
    /// Pixels a page texel may span, which the states turn into the pool's footprint for the main view.
    texel_pixels: f32,
    pool: PoolParams,
    pool_side: u32,
    pool_rows: u32,
    pages: Option<Arc<pages::PageLayout>>,
}

impl LampAtlas {
    pub(super) fn pool_on(&self) -> bool {
        self.pool_side > 0 && self.pages.is_some()
    }

    pub(super) fn pool_slots(&self) -> u32 {
        (self.pool_side / pages::PAGE_TEXELS) * (self.pool_rows / pages::PAGE_TEXELS)
    }

    pub(super) fn static_slots(&self) -> u32 {
        let slots = self.pool_slots();
        slots - pages::overlay_slots(slots)
    }

    pub(crate) fn pool_reads(&self) -> PoolReads {
        let (lists, states) = self.book.as_ref().map(|book| (book.lists.clone(), book.states.clone())).unwrap_or_default();
        PoolReads { lists, states, atlas: self.wanted() }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct LampJobResult {
    #[serde(skip)]
    lights: Vec<MeshLight>,
    zones: Vec<Vec<u8>>,
    bake: Option<LampBake>,
    book: BookData,
    listed: String,
    patches: Vec<(u32, [u32; 2])>,
    retail: RetailShadows,
}

#[derive(Resource, Default)]
pub struct LampSky {
    pub image: Option<Handle<Image>>,
}

/// The editor's own lamp shadows on the BSP light maps, as `RetailShadows` packs them.
#[derive(Resource, Default)]
pub struct LampRetail {
    pub image: Option<Handle<Image>>,
}

#[derive(Default)]
struct LampJob {
    key: Option<(usize, usize, u32, bool)>,
    task: Option<Task<LampJobResult>>,
    ready: Option<LampJobResult>,
    sky: Option<(std::thread::JoinHandle<SkyBake>, Arc<AtomicBool>)>,
}

const PATCH_ZONE_LIFT: f32 = 4.0;

fn patch_zones(model: &Model, patch: &PatchBox, origin: Vec3) -> [u8; 2] {
    let middle = 0.5 * (Vec3::from(patch.low) + Vec3::from(patch.high)) - origin;
    let zone = |side: f32| p2_collision::point_zone(model, p2_math::Vector::from(p2_bevy_assets::from_bevy((middle + Vec3::from(patch.normal) * (side * PATCH_ZONE_LIFT)).to_array())));
    let front = zone(1.0);
    [front, if patch.sides == grid::Sides::One { front } else { zone(-1.0) }]
}

fn lamp_job(environment: &LightEnvironment, collision: &StaticCollision, (triangles, sunlit): (&[[[f32; 3]; 3]], usize), surfaces: &[ShadowSurface], origin: Vec3, side: u32) -> LampJobResult {
    let (lamps, keys) = map_lamps(environment);
    let fixtures: Vec<_> = lamps.iter().map(|light| crate::lighting::lamp_size::fixture_of(light.location.into(), &collision.fixtures)).collect();
    let owners = crate::lighting::lamp_size::shadow_owners(&lamps.iter().zip(&fixtures).map(|(light, fixture)| (light.location.into(), light.color(1.0).iter().sum(), fixture.map(|(index, _)| index))).collect::<Vec<_>>());
    let reaches = crate::lighting::lamp_size::shadow_reaches(&lamps.iter().map(MeshLight::world_radius).collect::<Vec<_>>(), &owners);
    let records: Vec<_> = lamps
        .iter()
        .enumerate()
        .map(|(index, light)| {
            let record = lamp_record(light, environment.level_brightness, origin, fixtures[index].map(|(_, size)| size));
            LampRecord { shadow_reach: reaches[index], shadow_owner: owners[index], ..record }
        })
        .collect();
    let spheres: Vec<_> = (0u32..).zip(&records).map(|(lamp, record)| (record.shadow_owner == lamp).then_some((record.position.to_array(), record.shadow_reach))).collect();
    let bake = (side > 0).then(|| lamp_bake(triangles, sunlit, &world_masked(collision, origin), &spheres));
    let surfaces: Vec<_> = surfaces.iter().filter(|_| bake.is_some()).map(|surface| ShadowSurface { origin: (Vec3::from(surface.origin) + origin).to_array(), ..surface.clone() }).collect();
    let (firsts, patches) = cut(&surfaces);
    let zones = on_threads(lamps.len(), |lamp| p2_collision::light_zones(&collision.model, lamps[lamp].location, lamps[lamp].world_radius()));
    let boxes: Vec<PatchBox> = patches.iter().map(|&(surface, corner)| patch_box(&surfaces[surface as usize], corner)).collect();
    let faced = on_threads(boxes.len(), |patch| patch_zones(&collision.model, &boxes[patch], origin));
    let cells = {
        let solid: Vec<_> = bake.iter().flat_map(LampBake::solid_casters).collect();
        let cell_lamps: Vec<_> = records.iter().enumerate().map(|(lamp, record)| CellLamp::of(record, side / ATLAS_UNITS, solid.get(lamp).and_then(Option::as_deref))).collect();
        let vertices = bake.as_ref().map_or(&[][..], |bake| &bake.vertices);
        let level = bake.is_some().then(|| level_bounds(vertices, &boxes));
        lamp_cells(vertices, &cell_lamps, if side > 0 { SHADOWED_CELL } else { UNSHADOWED_CELL }, level)
    };
    let lit = cells.lamps.starts.windows(2).filter(|pair| pair[1] > pair[0]).count().max(1);
    let listed = format!(
        "cells of {} units, {:.1} lamps a lit cell, {} of the {} lamp and cell pairs in reach kept; {} patches",
        cells.cell,
        cells.lamps.items.len() as f32 / lit as f32,
        cells.lamps.items.len(),
        cells.in_reach,
        patches.len()
    );
    let retail = match side {
        0 => RetailShadows::default(),
        _ => {
            let lamp_of: rustc_hash::FxHashMap<i32, u32> = keys.iter().zip(0u32..).map(|(&key, lamp)| (key, lamp)).collect();
            let light_of = |light| match (lamp_of.get(&light), environment.lights.get(&light)) {
                (Some(&lamp), _) => RetailLight::Lamp(lamp),
                (None, Some(sun)) if sun.effect == LightEffect::Sunlight && !sun.dynamic => RetailLight::Sun,
                _ => RetailLight::Other,
            };
            RetailShadows::new(&collision.model.light_maps, light_of, origin)
        }
    };
    let book = book_data(&cells, &records, &firsts, &zones, &faced, &retail);
    LampJobResult { lights: lamps, zones, bake, book, listed, patches, retail }
}

static LOAD_LEVELS: AtomicU32 = AtomicU32::new(0);
const LOAD_MODERN: u32 = 1 << 16;

pub(crate) fn set_load_light_levels(settings: Res<Settings>) {
    let levels = u32::from(settings.modern_level(ModernLevel::ShadowQuality));
    LOAD_LEVELS.store(if settings.modern_graphics() { levels | LOAD_MODERN } else { 0 }, Ordering::Relaxed);
}

pub(crate) struct Prebaked<K, T>(Mutex<Option<(K, T)>>);

impl<K, T> Default for Prebaked<K, T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<K: PartialEq, T> Prebaked<K, T> {
    pub(crate) fn new(key: K, baked: T) -> Self {
        Self(Mutex::new(Some((key, baked))))
    }

    pub(crate) fn take(&self, key: &K) -> Option<T> {
        self.0.lock().ok()?.take_if(|(baked_for, _)| baked_for == key).map(|(_, baked)| baked)
    }
}

#[derive(Default)]
pub struct LightBakes {
    lamps: Prebaked<u32, LampJobResult>,
}

pub fn bakes_at_load() -> bool {
    LOAD_LEVELS.load(Ordering::Relaxed) & LOAD_MODERN != 0
}

pub enum LoadBake {
    Cached,
    Baked { lamps: Duration },
}

pub(crate) fn bake_for_load(environment: &LightEnvironment, collision: &StaticCollision, surfaces: &[ShadowSurface], origin: Vec3, sky_zone: Option<u8>) -> Option<(Arc<LightBakes>, LoadBake)> {
    if !bakes_at_load() {
        return None;
    }
    let side = lamp_quality((LOAD_LEVELS.load(Ordering::Relaxed) & 255) as u8).atlas_side;
    let (world, sunlit) = world_triangles(collision, origin, sky_zone);
    let inputs = bake_cache::BakeInputs { environment, collision, world: &world, surfaces, origin, side };
    let place = bake_cache::folder().map(|folder| (folder, bake_cache::key(&inputs, bake_cache::code_stamp())));
    let (baked, how) = match place.as_ref().and_then(|(folder, key)| bake_cache::load::<LampJobResult>(folder, *key)) {
        Some(mut baked) => {
            baked.lights = map_lamps(environment).0;
            if let Some(bake) = &mut baked.bake {
                bake.restore(&world, sunlit, &world_masked(collision, origin));
            }
            (baked, LoadBake::Cached)
        }
        None => {
            let start = Instant::now();
            let baked = lamp_job(environment, collision, (&world, sunlit), surfaces, origin, side);
            let lamps = start.elapsed();
            if let Some((folder, key)) = place {
                let copy = baked.clone();
                let saving = std::thread::Builder::new().name("bake cache".into()).spawn(move || {
                    if let Err(error) = bake_cache::save(&folder, key, &copy) {
                        bevy::log::warn_once!("the lamp bake cache was not saved in {}: {error}", folder.display());
                    }
                });
                if let Err(error) = saving {
                    bevy::log::warn_once!("the lamp bake cache was not saved: no thread ({error})");
                }
            }
            (baked, LoadBake::Baked { lamps })
        }
    };
    Some((Arc::new(LightBakes { lamps: Prebaked::new(side, baked) }), how))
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
    mut retail: ResMut<LampRetail>,
    mut job: Local<LampJob>,
    mut images: ResMut<Assets<Image>>,
    mut shader_buffers: ResMut<Assets<ShaderBuffer>>,
    mut commands: Commands,
    mut lamp_clock: ResMut<LampClock>,
    lamps: Query<Entity, With<Lamp>>,
) {
    let modern = settings.modern_graphics();
    let quality = lamp_quality(settings.modern_level(ModernLevel::ShadowQuality));
    let environment = shown.as_deref().and_then(|shown| shown.lighting.clone()).filter(|_| modern);
    let collision = level.as_ref().and_then(|level| level.0.clone());
    let retail_on = settings.flag(MODERN_RETAIL_SHADOWS);
    let key = environment.as_ref().zip(collision.as_ref()).map(|(environment, collision)| (Arc::as_ptr(environment).addr(), Arc::as_ptr(collision).addr(), quality.atlas_side, retail_on));
    if job.key != key {
        job.key = key;
        job.task = None;
        job.ready = None;
        lamp_clock.stop();
        if let Some((_, cancel)) = job.sky.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        *sky = LampSky::default();
        *retail = LampRetail::default();
        atlas.bake = None;
        atlas.book = None;
        (atlas.pages, atlas.pool_side, atlas.pool_rows) = (None, 0, 0);
        let side = key.map_or(0, |(_, _, side, _)| side);
        atlas.side = side;
        atlas.image = None;
        for entity in &lamps {
            commands.entity(entity).despawn();
        }
        if let (Some(environment), Some(collision), Some(shown)) = (environment.clone(), collision.clone(), shown.as_deref()) {
            let (origin, surfaces, sky_zone) = (shown.origin, shown.shadow_surfaces.clone(), shown.sky_zone);
            job.ready = shown.light_bakes.as_ref().and_then(|bakes| bakes.lamps.take(&side));
            if job.ready.is_none() {
                job.task = Some(AsyncComputeTaskPool::get().spawn(async move {
                    let (world, sunlit) = if side > 0 { world_triangles(&collision, origin, sky_zone) } else { (Vec::new(), 0) };
                    lamp_job(&environment, &collision, (&world, sunlit), &surfaces, origin, side)
                }));
            }
        }
    }
    let band = f32::from(u8::from(pages::pixel_band(quality.texel_pixels)));
    let pool = PoolParams { footprint: 0.0, light_scale: light_size_scale(settings.modern_level(ModernLevel::ShadowSoftness)), band, on: f32::from(u8::from(atlas.pool_on())) };
    if (atlas.texel_pixels, atlas.pool) != (quality.texel_pixels, pool) {
        (atlas.texel_pixels, atlas.pool) = (quality.texel_pixels, pool);
    }
    let finished = job.sky.take_if(|(thread, _)| thread.is_finished());
    let sky_bake = finished.and_then(|(thread, _)| thread.join().inspect_err(|_| bevy::log::warn_once!("the sky bake stopped with a panic: lamps get no sky light this map")).ok());
    if let Some(SkyBake { size: [width, height], texels }) = sky_bake {
        let mut image = Image::new(Extent3d { width, height, depth_or_array_layers: 1 }, TextureDimension::D2, texels, TextureFormat::R8Unorm, RenderAssetUsages::RENDER_WORLD);
        image.sampler = ImageSampler::linear();
        sky.image = Some(images.add(image));
    }
    if job.ready.is_none() && !job.task.as_ref().is_some_and(Task::is_finished) {
        return;
    }
    let (Some(environment), Some(shown), Some(model)) = (environment, shown.as_deref(), level.as_ref().and_then(|level| level.model())) else { return };
    let Some(LampJobResult { lights, zones: map, bake, book: mut data, listed, patches, retail: shadows }) = job.ready.take().or_else(|| job.task.take().map(block_on)) else { return };
    if !retail_on {
        data.header.light_maps_start = data.header.cells_start;
    } else if !shadows.texels.is_empty() {
        let [width, height] = shadows.size;
        let mut image = Image::new(Extent3d { width, height, depth_or_array_layers: 1 }, TextureDimension::D2, shadows.texels, TextureFormat::R8Unorm, RenderAssetUsages::RENDER_WORLD);
        image.sampler = ImageSampler::linear();
        retail.image = Some(images.add(image));
    }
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
    let pages = bake.as_ref().and_then(|_| page_layout(&data, side / ATLAS_UNITS)).map(|layout| {
        place_pages(&mut data, &layout);
        Arc::new(layout)
    });
    let most = MOST_ATLAS_SIDE.load(Ordering::Relaxed);
    (atlas.pool_side, atlas.pool_rows) = if pages.is_some() { ((2 * side).min(most).min(pages::MOST_POOL_WIDTH), most.min(pages::MOST_POOL_HEIGHT)) } else { (0, 0) };
    atlas.book = Some(LampBuffers::of(&data, atlas.screen, &mut shader_buffers));
    atlas.lamps = map.len();
    atlas.pages = pages;
    atlas.image = (atlas.pool_rows > 0).then(|| new_atlas(&mut images, [atlas.pool_side, atlas.pool_rows], TextureFormat::R16Float));
    let cells_end = atlas.pages.as_ref().map_or(data.lists.len(), |layout| layout.table_start as usize);
    atlas.bake = bake.map(|mut bake| {
        bake.keep_book(data.header, &data.records, &data.lists[data.header.cells_start as usize..cells_end]);
        Arc::new(bake)
    });
}

/// Remakes the lamp screen buffers for a new camera size, and grows the runs in place to what a frame asked for.
fn fit_lamp_screen(
    cameras: Query<&Camera, With<SceneView>>,
    asked: Option<Res<lamp_screen::RunWordsAsked>>,
    mut atlas: ResMut<LampAtlas>,
    mut shader_buffers: ResMut<Assets<ShaderBuffer>>,
) {
    if let Some(size) = cameras.iter().next().and_then(Camera::physical_target_size).filter(|&size| size != atlas.screen) {
        atlas.screen = size;
        if let Some(buffers) = atlas.book.as_mut() {
            [buffers.screen_tiles, buffers.screen_blocks] = screen_buffers(size, &mut shader_buffers);
        }
    }
    let (Some(asked), Some(buffers)) = (asked, &atlas.book) else { return };
    let runs = shader_buffers.get(&buffers.screen_blocks).map_or(0, ShaderBuffer::buffer_size);
    let grown = lamp_screen::grown_runs(runs, asked.get());
    if grown > runs
        && let Some(mut blocks) = shader_buffers.get_mut(&buffers.screen_blocks)
    {
        blocks.resize_buffer(grown);
    }
}

/// The widest scale on a lamp's light size: the cell lists' margins hold it, so no softness needs a new bake.
const SOFTER_LIGHT_SIZE: f32 = 2.0;

/// The scale Shadow softness puts on every lamp's light size: Sharper, Realistic, Softer.
fn light_size_scale(softness: u8) -> f32 {
    [0.5, 1.0, SOFTER_LIGHT_SIZE][usize::from(softness.min(2))]
}

/// Each lamp that holds its own shadow, then each sun square, gets its page table after the cell lists, within the book.
fn page_layout(data: &BookData, unit: u32) -> Option<pages::PageLayout> {
    let reaches: Vec<Option<f32>> = (0u32..).zip(&data.records).map(|(lamp, record)| (record.shadow_owner == lamp).then_some(record.shadow_reach)).collect();
    pages::PageLayout::new(data.lists.len() as u32..cells::MOST_BOOK_WORDS as u32, unit, &reaches, pages::SUN_SQUARES)
}

fn place_pages(data: &mut BookData, layout: &pages::PageLayout) {
    for (record, pages) in data.records.iter_mut().zip(&layout.lamps) {
        record.pages = pages.map_or(UVec2::ZERO, |pages| UVec2::new(pages.first, u32::from(pages.levels)));
    }
    data.lists.resize(layout.table_end as usize, 0);
}

pub(crate) fn material_added<A: Asset>(events: Option<&Messages<AssetEvent<A>>>, cursor: &mut MessageCursor<AssetEvent<A>>) -> bool {
    events.is_some_and(|events| cursor.read(events).fold(false, |added, event| added | matches!(event, AssetEvent::Added { .. })))
}

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct AddedMaterials<'w, 's, A: Asset> {
    events: Option<Res<'w, Messages<AssetEvent<A>>>>,
    cursor: Local<'s, MessageCursor<AssetEvent<A>>>,
    known: Local<'s, usize>,
}

impl<A: Asset> AddedMaterials<'_, '_, A> {
    pub(crate) fn refresh(&mut self, changed: bool, materials: &mut ResMut<Assets<A>>, stale: impl Fn(&A) -> bool, rewrite: impl Fn(&mut A)) {
        if !changed && materials.len() == *self.known && !material_added(self.events.as_deref(), &mut self.cursor) {
            return;
        }
        *self.known = materials.len();
        let ids: Vec<_> = materials.iter().filter(|&(_, material)| stale(material)).map(|(id, _)| id).collect();
        for id in ids {
            if let Some(mut material) = materials.get_mut(id) {
                rewrite(&mut *material);
            }
        }
    }
}

/// Our shaders replace Bevy's lighting, the only reader of these slots, so the atlas needs no new binding.
#[derive(Clone, Copy)]
pub(crate) enum MaterialSlot {
    Occlusion,
    NormalMap,
    SpecularTint,
    Specular,
}

impl MaterialSlot {
    fn of(self, material: &StandardMaterial) -> Option<&Handle<Image>> {
        match self {
            Self::Occlusion => material.occlusion_texture.as_ref(),
            Self::NormalMap => material.normal_map_texture.as_ref(),
            Self::SpecularTint => material.specular_tint_texture.as_ref(),
            Self::Specular => material.specular_texture.as_ref(),
        }
    }

    fn of_mut(self, material: &mut StandardMaterial) -> &mut Option<Handle<Image>> {
        match self {
            Self::Occlusion => &mut material.occlusion_texture,
            Self::NormalMap => &mut material.normal_map_texture,
            Self::SpecularTint => &mut material.specular_tint_texture,
            Self::Specular => &mut material.specular_texture,
        }
    }
}

pub(crate) trait MaterialAtlas: Resource {
    const SLOT: MaterialSlot;

    fn wanted(&self) -> Option<Handle<Image>>;

    fn bound_buffers(&self) -> Option<LampBuffers> {
        None
    }
}

impl MaterialAtlas for LampAtlas {
    const SLOT: MaterialSlot = MaterialSlot::Occlusion;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.bake.as_ref().and_then(|_| self.image.clone())
    }

    /// A map without lamps keeps the fallback book, screen and decal bins, but its sun squares' page tables and states.
    fn bound_buffers(&self) -> Option<LampBuffers> {
        let book = self.book.clone().unwrap_or_default();
        Some(if self.lamps > 0 { book } else { LampBuffers { lists: book.lists, states: book.states, ..LampBuffers::default() } })
    }
}

impl MaterialAtlas for LampSky {
    const SLOT: MaterialSlot = MaterialSlot::SpecularTint;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.image.clone()
    }
}

impl MaterialAtlas for LampRetail {
    const SLOT: MaterialSlot = MaterialSlot::Specular;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.image.clone()
    }
}

pub(super) fn follow_atlas_binding<A: MaterialAtlas, E: MaterialExtension + LampBound>(
    atlas: Res<A>,
    materials: Option<ResMut<Assets<ExtendedMaterial<StandardMaterial, E>>>>,
    mut added: AddedMaterials<ExtendedMaterial<StandardMaterial, E>>,
    mut bound: Local<(Option<Handle<Image>>, Option<LampBuffers>)>,
) {
    let moved = atlas.is_changed() && {
        let wanted = (atlas.wanted(), atlas.bound_buffers());
        let moved = wanted != *bound;
        *bound = wanted;
        moved
    };
    let Some(mut materials) = materials else { return };
    let (image, book) = &*bound;
    let stale = |material: &ExtendedMaterial<StandardMaterial, E>| A::SLOT.of(&material.base) != image.as_ref() || book.as_ref().is_some_and(|book| material.extension.lamp_buffers() != *book);
    added.refresh(moved, &mut materials, stale, |material| {
        A::SLOT.of_mut(&mut material.base).clone_from(image);
        if let Some(book) = book {
            material.extension.bind_lamp_buffers(book);
        }
    });
}

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct AtlasSizeSystems;

/// Before the frame's asset events go out, so a new material reaches the GPU once, already bound.
pub(crate) fn follow_atlas<A: MaterialAtlas>(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (
            follow_atlas_binding::<A, BakedLight>,
            follow_atlas_binding::<A, DynamicLit>,
            follow_atlas_binding::<A, HardwareLighting>,
            follow_atlas_binding::<A, TerrainLayers>,
            follow_atlas_binding::<A, TerrainLayer>,
            follow_atlas_binding::<A, OpaqueDecals>,
        )
            .after(AtlasSizeSystems)
            .before(AssetEventSystems),
    );
}

pub struct LampsPlugin;

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LampSystems {
    Spawn,
    Brightness,
}

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LampRenderSystems {
    Pages,
    States,
}

impl Plugin for LampsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LampAtlas>();
        app.init_resource::<LampSky>();
        app.init_resource::<LampRetail>();
        app.add_systems(Startup, add_fallback);
        app.configure_sets(Update, (LampSystems::Spawn, LampSystems::Brightness).chain().in_set(crate::RenderFollowSystems));
        app.add_systems(Update, (follow_lamps, fit_lamp_screen).chain().in_set(LampSystems::Spawn));
        follow_atlas::<LampAtlas>(app);
        app.add_systems(PostUpdate, (follow_atlas_binding::<LampSky, BakedLight>, follow_atlas_binding::<LampRetail, BakedLight>).after(AtlasSizeSystems).before(AssetEventSystems));
        app.add_plugins((ExtractResourcePlugin::<LampAtlas>::default(), LampBrightnessPlugin, MoverCastsPlugin));
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        app.add_plugins((DecalBinsPlugin, ShadowMaskPlugin, SunLeavesPlugin, ScreenAoPlugin, SkyLightPlugin, lamp_screen::LampScreenPlugin));
        let counts = PoolCounts::default();
        app.insert_resource(counts.clone());
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.insert_resource(counts);
            render.configure_sets(Render, (LampRenderSystems::Pages, LampRenderSystems::States).chain().in_set(RenderSystems::PrepareResources));
            render.init_resource::<StaticCastersReady>();
            render.init_resource::<LampStates>();
            render.init_resource::<pages::PageDraws>();
            render.init_resource::<page_pool::PoolState>();
            render.add_systems(Render, (page_pool::run_page_pool.in_set(LampRenderSystems::Pages), write_lamp_states.in_set(LampRenderSystems::States)));
        }
    }

    fn finish(&self, app: &mut App) {
        if let Some(device) = app.world().get_resource::<RenderDevice>() {
            // A power of two, so the page pool's slots across are a power of two too and a slot's corner is a mask and a shift.
            MOST_ATLAS_SIDE.store(1 << device.limits().max_texture_dimension_2d.ilog2(), Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let table: Vec<u32> = (0..=4).map(lamp_quality).map(|quality| quality.atlas_side).collect();
        assert_eq!(table, [0, 4096, 4096, 8192, 8192]);
        let texels: Vec<f32> = (1..=4).map(lamp_quality).map(|quality| quality.texel_pixels).collect();
        assert_eq!(texels, [2.0, 1.5, 1.0, 0.75]);
        assert_eq!(lamp_quality(9), lamp_quality(4));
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
