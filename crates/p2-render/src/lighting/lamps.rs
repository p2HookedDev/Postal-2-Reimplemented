pub(crate) mod atlas;
pub(crate) mod bake_cache;
pub(super) mod book;
mod book_binding;
mod brightness;
mod cells;
mod decal_bins;
mod faces;
pub mod grid;
mod mover_pass;
mod mover_pick;
mod movers;
mod page_draws;
mod page_marks;
mod page_pool;
mod resting;
mod pages;
mod screen_ao;
mod shadow_mask;
mod sky;
mod sky_light;
mod sun_leaves;
pub(crate) use sky_light::sky_light_on;
pub mod visibility;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use bevy::app::{App, Plugin, PostUpdate, Update};
use bevy::asset::{Asset, AssetEvent, AssetEventSystems, Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::{InheritedVisibility, RenderLayers, Visibility};
use bevy::camera::{Camera, Projection};
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::message::{MessageCursor, Messages};
use bevy::ecs::prelude::{Commands, Component, Entity, Local, Query, Res, ResMut, Resource, With};
use bevy::ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy::image::{Image, ImageSampler};
use bevy::math::{UVec2, Vec3, Vec4};
use bevy::pbr::{ExtendedMaterial, MaterialExtension, StandardMaterial};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::render::renderer::RenderDevice;
use bevy::render::storage::ShaderBuffer;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use bevy::transform::components::Transform;
use p2_assets::Model;
use p2_render_cpu::{LightEffect, MeshLight};

use crate::world::components::{MOVER_LAYER, RESTING_PROP_LAYER, SUN_VIEW_LAYER, SceneView};
use p2_host::settings::{ModernLevel, Settings};
use crate::world::level_collision::{LevelCollision, StaticCollision};
use crate::world::view::SeenWithin;
use crate::world::scene::ZoneCulled;
use crate::lighting::actor_light::{HardwareLighting, LightEnvironment, reaches_sky};
use crate::world::blended::OpaqueDecals;
use crate::lighting::bsp_light::{gpu_light, place};
use crate::world::lightmapped::BakedLight;
use crate::world::mesh_light::DynamicLit;
use crate::modern::linear_light;
use crate::gpu::shaders::{add_shaders};
use crate::world::terrain_material::{TerrainLayer, TerrainLayers};
use crate::world::view::ShownScene;
use atlas::{ATLAS_UNITS, AtlasGpu, LampBake, LampStates, PlainTilesDrawn, UNMAPPED, draw_lamp_atlas, lamp_bake, new_atlas, world_masked, world_triangles, write_lamp_states};
use book::{BookData, LampRecord};
pub(crate) use book::LampBuffers;
pub(crate) use book_binding::{LampBound, lamp_bound};
use book_binding::LampBuffersPlugin;
pub(crate) use brightness::{LampBrightness, LampClock};
pub use brightness::LampSolo;
use brightness::LampBrightnessPlugin;
use decal_bins::DecalBinsPlugin;
use screen_ao::ScreenAoPlugin;
use shadow_mask::ShadowMaskPlugin;
use sky_light::SkyLightPlugin;
use sun_leaves::SunLeavesPlugin;
use cells::{CellLamp, PatchBox, ZoneReach, book_data, lamp_cells, level_bounds};
use faces::{Eye, FaceBook, FaceLamp, FaceSlot};
pub use movers::MoverTiles;
pub use page_pool::{PoolCounts, PoolTally};
use movers::MoverTilesPlugin;
use grid::ShadowSurface;
use sky::{SkyBake, bake_sky};
use visibility::{CachedVisibilityPlugin, PatchJob, VisibilityPlan, cut, pack_blocks, patch_box, patch_jobs};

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

fn lamp_record(light: &MeshLight, level_brightness: f32, origin: Vec3, tile: u32, fixture: Option<f32>) -> LampRecord {
    let (position, spot) = scene_place(light, origin);
    let record = LampRecord {
        position,
        radius: light.world_radius(),
        color: Vec3::from(linear_light(light.color(level_brightness))),
        tile,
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

fn scene_eye(cameras: &Query<(&Transform, &Projection, &Camera), With<SceneView>>, texel_pixels: f32) -> Option<Eye> {
    let Some((eye, Projection::Perspective(lens), camera)) = cameras.iter().next() else { return None };
    let height = camera.physical_viewport_size().map(|size| size.y as f32).filter(|&height| height > 0.0)?;
    Some(Eye { at: eye.translation, texel_spread: 2.0 * (0.5 * lens.fov).tan() / height * texel_pixels })
}

const FACE_PICK_FRAMES: u32 = 4;

static MOST_ATLAS_SIDE: AtomicU32 = AtomicU32::new(u32::MAX);

#[derive(Clone, Copy, Debug, PartialEq)]
struct LampQuality {
    atlas_side: u32,
    texel_pixels: f32,
    texels_a_pick: u32,
}

fn lamp_quality(level: u8) -> LampQuality {
    let (atlas_side, texel_pixels, texels_a_pick) = match level {
        0 => (0, 2.0, 0),
        1 => (4096, 2.0, 1 << 19),
        2 => (4096, 1.5, 1 << 20),
        3 => (8192, 1.0, 1 << 21),
        _ => (8192, 0.75, 1 << 23),
    };
    LampQuality { atlas_side: atlas_side.min(MOST_ATLAS_SIDE.load(Ordering::Relaxed)), texel_pixels, texels_a_pick }
}

pub(crate) fn is_lamp(light: &MeshLight) -> bool {
    !light.dynamic && !light.special_lit && light.effect != LightEffect::Sunlight && light.color(1.0).iter().sum::<f32>() > 0.0
}

fn map_lamps(environment: &LightEnvironment) -> Vec<MeshLight> {
    let mut lamps: Vec<MeshLight> = environment.lights.values().filter(|light| is_lamp(light)).copied().collect();
    lamps.sort_by(|a, b| <[f32; 3]>::from(a.location).partial_cmp(&<[f32; 3]>::from(b.location)).unwrap_or(std::cmp::Ordering::Equal));
    lamps
}

#[derive(Component)]
pub struct Lamp;

#[derive(Component)]
pub(crate) struct Placed {
    number: u32,
    strength: f32,
    pub(crate) color: Vec3,
    pub(crate) range: f32,
    pub(crate) spot: Option<(Vec3, f32)>,
    reach: [f32; 6],
}

fn lamp_radial(x: f32) -> f32 {
    1.0 - x * x * (3.0 - 2.0 * x)
}

fn spot_cone(share: f32) -> f32 {
    let share = share.clamp(0.0, 1.0);
    share * share
}

/// The cosine of the least angle between a spot's axis and a box around the lamp, the box taken as its bounding
/// sphere: 1 when the box holds the lamp.
fn nearest_cosine(along: Vec3, low: Vec3, high: Vec3) -> f32 {
    let (middle, around) = (0.5 * (low + high), 0.5 * (high - low).length());
    let far = middle.length();
    if far <= around {
        return 1.0;
    }
    ((along.dot(middle) / far).clamp(-1.0, 1.0).acos() - (around / far).asin()).max(0.0).cos()
}

pub(crate) fn lamp_falloff(lamp_at: Vec3, range: f32, spot: Option<(Vec3, f32)>, point: Vec3) -> f32 {
    let to_point = point - lamp_at;
    let squared = to_point.length_squared();
    if squared >= range * range {
        return 0.0;
    }
    let x = squared.sqrt() / range;
    let cone = spot.map_or(1.0, |(along, cos)| spot_cone((along.dot(to_point.normalize_or_zero()) - cos) / (1.0 - cos).max(1e-4)));
    lamp_radial(x) * cone
}

pub(crate) fn lamp_sum<'a>(lamps: impl IntoIterator<Item = (Vec3, &'a Placed)>, point: Vec3, reaches: impl Fn(Vec3) -> bool) -> Vec3 {
    let lit = lamps.into_iter().map(|(at, placed)| (at, placed.color * lamp_falloff(at, placed.range, placed.spot, point)));
    lit.filter(|&(at, light)| light != Vec3::ZERO && reaches(at)).map(|(_, light)| light).sum()
}

#[derive(Resource, Default)]
pub(super) struct LampBook {
    pub(super) buffers: Option<LampBuffers>,
    pub(super) lamps: usize,
}

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub struct LampAtlas {
    image: Option<Handle<Image>>,
    bake: Option<Arc<LampBake>>,
    side: u32,
    height: u32,
    book: Option<LampBuffers>,
    faces: Vec<FaceSlot>,
    /// Pixels a page texel may span, the scale on every lamp's light size, 0, the pool's rows or 0.
    pool: Vec4,
    /// World units a page texel may span at one unit from the eye, and the eye, from the main world's camera.
    spread: f32,
    eye: Vec3,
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
}

impl LampAtlas {
    pub fn has_detail_faces(&self) -> bool {
        !self.faces.is_empty()
    }
}

#[derive(Resource, Default)]
struct DetailSquares {
    bake: usize,
    book: Option<FaceBook>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct LampJobResult {
    #[serde(skip)]
    lights: Vec<MeshLight>,
    zones_reach: Vec<(Vec<u8>, [f32; 6])>,
    bake: Option<LampBake>,
    book: BookData,
    listed: String,
    visibility: Option<VisibilityPlan>,
    patches: Vec<(u32, [u32; 2])>,
}

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub struct LampVisibility {
    pub image: Option<Handle<Image>>,
    pub jobs: Arc<[PatchJob]>,
}

#[derive(Resource, Default)]
pub struct LampSky {
    pub image: Option<Handle<Image>>,
}

#[derive(Default)]
struct LampJob {
    key: Option<(usize, usize, u32)>,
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

fn lamp_job(environment: &LightEnvironment, collision: &StaticCollision, triangles: &[[[f32; 3]; 3]], surfaces: &[ShadowSurface], origin: Vec3, side: u32) -> LampJobResult {
    let lamps = map_lamps(environment);
    let fixtures: Vec<_> = lamps.iter().map(|light| crate::lighting::lamp_size::fixture_of(light.location.into(), &collision.fixtures)).collect();
    let owners = crate::lighting::lamp_size::shadow_owners(&lamps.iter().zip(&fixtures).map(|(light, fixture)| (light.location.into(), light.color(1.0).iter().sum(), fixture.map(|(index, _)| index))).collect::<Vec<_>>());
    let reaches = crate::lighting::lamp_size::shadow_reaches(&lamps.iter().map(MeshLight::world_radius).collect::<Vec<_>>(), &owners);
    let spheres: Vec<_> = lamps.iter().zip(&reaches).map(|(light, &reach)| (scene_place(light, origin).0.to_array(), reach)).collect();
    let bake = (side > 0).then(|| lamp_bake(triangles, &world_masked(collision, origin), &spheres, &owners));
    let records: Vec<_> = lamps
        .iter()
        .enumerate()
        .map(|(index, light)| {
            let record = lamp_record(light, environment.level_brightness, origin, bake.as_ref().map_or(UNMAPPED, |bake| bake.tile_bits(index)), fixtures[index].map(|(_, size)| size));
            LampRecord { shadow_reach: reaches[index], shadow_owner: owners[index], ..record }
        })
        .collect();
    let surfaces: Vec<_> = surfaces.iter().filter(|_| bake.is_some()).map(|surface| ShadowSurface { origin: (Vec3::from(surface.origin) + origin).to_array(), ..surface.clone() }).collect();
    let (firsts, patches) = cut(&surfaces);
    let zones = on_threads(lamps.len(), |lamp| p2_collision::light_zones(&collision.model, lamps[lamp].location, lamps[lamp].world_radius()));
    let cells = {
        let drawn: Vec<_> = bake.as_ref().map_or_else(|| vec![None; lamps.len()], |bake| bake.drawn(side / ATLAS_UNITS).collect());
        let cell_lamps: Vec<_> = records.iter().zip(drawn).map(|(record, drawn)| CellLamp::of(record, drawn.map(|(face, _)| face), drawn.map_or(&[], |(_, casters)| casters))).collect();
        let boxes: Vec<PatchBox> = patches.iter().map(|&(surface, corner)| patch_box(&surfaces[surface as usize], corner)).collect();
        let faced = on_threads(boxes.len(), |patch| patch_zones(&collision.model, &boxes[patch], origin));
        let reach = ZoneReach { lamps: &zones, patches: &faced };
        let vertices = bake.as_ref().map_or(&[][..], |bake| &bake.vertices);
        let level = bake.is_some().then(|| level_bounds(vertices, &boxes));
        lamp_cells(vertices, &cell_lamps, &boxes, if side > 0 { SHADOWED_CELL } else { UNSHADOWED_CELL }, Some(&reach), level)
    };
    let groups: Vec<u32> = (0..patches.len()).map(|patch| cells.patch_lamps.of(patch).len().div_ceil(4) as u32).collect();
    let packed = pack_blocks(&groups);
    let lit = cells.lamps.starts.windows(2).filter(|pair| pair[1] > pair[0]).count().max(1);
    let atlas_height = bake.as_ref().map_or(0, |bake| bake.atlas_height(side));
    let listed = format!(
        "cells of {} units, {:.1} lamps a lit cell, {} of the {} lamp and cell pairs in reach kept; {} patches, {} visibility blocks, {}; shadow atlas {:.1} MB",
        cells.cell,
        cells.lamps.items.len() as f32 / lit as f32,
        cells.lamps.items.len(),
        cells.in_reach,
        patches.len(),
        groups.iter().sum::<u32>(),
        packed.as_ref().map_or_else(|| "no visibility cache".to_owned(), |([width, height], _)| format!("{:.1} MB", f64::from(width * height * 4) / f64::from(1 << 20))),
        f64::from(side * atlas_height) * 2.0 / f64::from(1 << 20)
    );
    let book = book_data(&cells, &records, &firsts, packed.as_ref().map_or(&[][..], |(_, places)| places.as_slice()));
    let visibility = packed.map(|(size, _)| {
        let patches_start = book.header.patches_start as usize;
        let (quads, _) = book.lists[patches_start..patches_start + 4 * patches.len()].as_chunks::<4>();
        VisibilityPlan { size, jobs: patch_jobs(&surfaces, &patches, quads) }
    });
    let zones_reach = zones.into_iter().zip(cells.reach).collect();
    LampJobResult { lights: lamps, zones_reach, bake, book, listed, visibility, patches }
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

pub(crate) fn bake_for_load(environment: &LightEnvironment, collision: &StaticCollision, surfaces: &[ShadowSurface], origin: Vec3) -> Option<(Arc<LightBakes>, LoadBake)> {
    if !bakes_at_load() {
        return None;
    }
    let side = lamp_quality((LOAD_LEVELS.load(Ordering::Relaxed) & 255) as u8).atlas_side;
    let world = world_triangles(collision, origin);
    let inputs = bake_cache::BakeInputs { environment, collision, world: &world, surfaces, origin, side };
    let place = bake_cache::folder().map(|folder| (folder, bake_cache::key(&inputs, bake_cache::code_stamp())));
    let (baked, how) = match place.as_ref().and_then(|(folder, key)| bake_cache::load::<LampJobResult>(folder, *key)) {
        Some(mut baked) => {
            baked.lights = map_lamps(environment);
            if let Some(bake) = &mut baked.bake {
                bake.restore(&world, &collision.lamp_masked);
            }
            (baked, LoadBake::Cached)
        }
        None => {
            let start = Instant::now();
            let baked = lamp_job(environment, collision, &world, surfaces, origin, side);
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

fn spawn_lamp(commands: &mut Commands, index: usize, light: &MeshLight, reach: [f32; 6], environment: &LightEnvironment, origin: Vec3, zone: ZoneCulled) {
    let Some(gpu) = gpu_light(light, environment.level_brightness) else { return };
    let at = place(light, &gpu, origin);
    let [r, g, b] = linear_light(light.color(environment.level_brightness));
    let spot = scene_place(light, origin).1.map(|along| (along, light.cone_sine()));
    let placed = Placed { number: index as u32, strength: r + g + b, color: Vec3::new(r, g, b), range: light.world_radius(), spot, reach };
    let seen = (Lamp, placed, at, Visibility::default(), RenderLayers::from_layers(&[SUN_VIEW_LAYER, MOVER_LAYER, RESTING_PROP_LAYER]), zone, SeenWithin(light.world_radius() * LAMP_SEEN_RADII));
    commands.spawn(seen);
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn follow_lamps(
    settings: Res<Settings>,
    shown: Option<Res<ShownScene>>,
    level: Option<Res<LevelCollision>>,
    mut atlas: ResMut<LampAtlas>,
    mut book: ResMut<LampBook>,
    mut visibility: ResMut<LampVisibility>,
    mut sky: ResMut<LampSky>,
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
    let key = environment.as_ref().zip(collision.as_ref()).map(|(environment, collision)| (Arc::as_ptr(environment).addr(), Arc::as_ptr(collision).addr(), quality.atlas_side));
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
        atlas.faces.clear();
        (atlas.pages, atlas.pool_side, atlas.pool_rows) = (None, 0, 0);
        book.buffers = None;
        *visibility = LampVisibility::default();
        let side = key.map_or(0, |(_, _, side)| side);
        atlas.side = side;
        atlas.height = 0;
        atlas.image = None;
        for entity in &lamps {
            commands.entity(entity).despawn();
        }
        if let (Some(environment), Some(collision), Some(shown)) = (environment.clone(), collision.clone(), shown.as_deref()) {
            let (origin, surfaces) = (shown.origin, shown.shadow_surfaces.clone());
            job.ready = shown.light_bakes.as_ref().and_then(|bakes| bakes.lamps.take(&side));
            if job.ready.is_none() {
                job.task = Some(AsyncComputeTaskPool::get().spawn(async move { lamp_job(&environment, &collision, &if side > 0 { world_triangles(&collision, origin) } else { Vec::new() }, &surfaces, origin, side) }));
            }
        }
    }
    let pool = Vec4::new(quality.texel_pixels, light_size_scale(settings.modern_level(ModernLevel::ShadowSoftness)), 0.0, if atlas.pool_on() { atlas.pool_rows as f32 } else { 0.0 });
    if atlas.pool != pool {
        atlas.pool = pool;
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
    let Some(LampJobResult { lights, zones_reach: map, bake, book: mut data, listed, visibility: plan, patches }) = job.ready.take().or_else(|| job.task.take().map(block_on)) else { return };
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
    for (index, (light, (zones, reach))) in lights.iter().zip(&map).enumerate() {
        spawn_lamp(&mut commands, index, light, *reach, &environment, shown.origin, lamp_zone(light, model, zones));
    }
    lamp_clock.start(&lights, shown.origin);
    if !map.is_empty() {
        let zones: usize = map.iter().map(|(zones, _)| zones.len()).sum();
        let unknown = map.iter().filter(|(zones, _)| zones.is_empty()).count();
        bevy::log::info!("modern lamps: {}, {:.1} zones a lamp on average, {unknown} inside solid with no zone known; {listed}", map.len(), zones as f32 / map.len() as f32);
    }
    let side = atlas.side;
    let tallest = MOST_ATLAS_SIDE.load(Ordering::Relaxed).min(pages::MOST_POOL_HEIGHT);
    let pooled = bake.as_ref().filter(|bake| side > 0 && bake.plain_height(side) + pages::PAGE_TEXELS <= tallest);
    let pages = pooled.and_then(|_| page_layout(&data, side / ATLAS_UNITS)).map(|layout| {
        place_pages(&mut data, &layout);
        Arc::new(layout)
    });
    atlas.pool_side = if pages.is_some() { (2 * side).min(MOST_ATLAS_SIDE.load(Ordering::Relaxed)).min(pages::MOST_POOL_WIDTH) } else { 0 };
    atlas.pool_rows = pooled.filter(|_| pages.is_some()).map_or(0, |bake| (tallest - bake.plain_height(side)) / pages::PAGE_TEXELS * pages::PAGE_TEXELS);
    let buffers = LampBuffers::of(&data, atlas.static_slots(), &mut shader_buffers);
    atlas.book = Some(buffers.clone());
    book.buffers = Some(buffers);
    book.lamps = map.len();
    if let Some(VisibilityPlan { size: [width, height], jobs }) = plan {
        let mut image = Image::new_uninit(Extent3d { width, height, depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD);
        image.texture_descriptor.usage = TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING;
        image.sampler = ImageSampler::linear();
        *visibility = LampVisibility { image: Some(images.add(image)), jobs: jobs.into() };
    }
    atlas.pages = pages;
    let height = bake.as_ref().map_or(0, |bake| if atlas.pool_side > 0 { bake.plain_height(side) + atlas.pool_rows } else { bake.atlas_height(side) });
    atlas.height = height;
    atlas.image = (height > 0).then(|| new_atlas(&mut images, [side.max(atlas.pool_side), height], TextureFormat::R16Float));
    let cells_end = atlas.pages.as_ref().map_or(data.lists.len(), |layout| layout.table_start as usize);
    atlas.bake = bake.map(|mut bake| {
        bake.keep_book(data.header, &data.records, &data.lists[data.header.cells_start as usize..cells_end]);
        Arc::new(bake)
    });
}

/// The scale Shadow softness puts on every lamp's light size: Sharper, Realistic, Softer.
fn light_size_scale(softness: u8) -> f32 {
    [0.5, 1.0, 2.0][usize::from(softness.min(2))]
}

/// Each lamp that holds its own shadow gets its page table after the cell lists, within the book.
fn page_layout(data: &BookData, unit: u32) -> Option<pages::PageLayout> {
    let reaches: Vec<Option<f32>> = (0u32..).zip(&data.records).map(|(lamp, record)| (record.shadow_owner == lamp).then_some(record.shadow_reach)).collect();
    pages::PageLayout::new(data.lists.len() as u32..cells::MOST_BOOK_WORDS as u32, unit, &reaches)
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
    DepthMap,
    NormalMap,
    Specular,
    SpecularTint,
}

impl MaterialSlot {
    fn of(self, material: &StandardMaterial) -> Option<&Handle<Image>> {
        match self {
            Self::Occlusion => material.occlusion_texture.as_ref(),
            Self::DepthMap => material.depth_map.as_ref(),
            Self::NormalMap => material.normal_map_texture.as_ref(),
            Self::Specular => material.specular_texture.as_ref(),
            Self::SpecularTint => material.specular_tint_texture.as_ref(),
        }
    }

    fn of_mut(self, material: &mut StandardMaterial) -> &mut Option<Handle<Image>> {
        match self {
            Self::Occlusion => &mut material.occlusion_texture,
            Self::DepthMap => &mut material.depth_map,
            Self::NormalMap => &mut material.normal_map_texture,
            Self::Specular => &mut material.specular_texture,
            Self::SpecularTint => &mut material.specular_tint_texture,
        }
    }
}

pub(crate) trait MaterialAtlas: Resource {
    const SLOT: MaterialSlot;

    fn wanted(&self) -> Option<Handle<Image>>;
}

impl MaterialAtlas for LampAtlas {
    const SLOT: MaterialSlot = MaterialSlot::Occlusion;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.bake.as_ref().and_then(|_| self.image.clone())
    }
}

impl MaterialAtlas for LampVisibility {
    const SLOT: MaterialSlot = MaterialSlot::Specular;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.image.clone()
    }
}

impl MaterialAtlas for LampSky {
    const SLOT: MaterialSlot = MaterialSlot::SpecularTint;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.image.clone()
    }
}

pub(super) fn follow_atlas_binding<A: MaterialAtlas, E: MaterialExtension>(
    atlas: Res<A>,
    materials: Option<ResMut<Assets<ExtendedMaterial<StandardMaterial, E>>>>,
    mut added: AddedMaterials<ExtendedMaterial<StandardMaterial, E>>,
    mut bound: Local<Option<Handle<Image>>>,
) {
    let moved = atlas.is_changed() && atlas.wanted() != *bound;
    let Some(mut materials) = materials else { return };
    let wanted = atlas.wanted();
    added.refresh(moved, &mut materials, |material| A::SLOT.of(&material.base) != wanted.as_ref(), |material| A::SLOT.of_mut(&mut material.base).clone_from(&wanted));
    *bound = wanted;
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

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn pick_faces(
    mut frames: Local<u32>,
    mut squares: ResMut<DetailSquares>,
    settings: Res<Settings>,
    mut atlas: ResMut<LampAtlas>,
    scene: Option<Res<ShownScene>>,
    level: Option<Res<LevelCollision>>,
    mut portals: Local<(usize, Vec<([u8; 2], Vec3)>)>,
    mut doors: Local<Vec<(u8, Vec3)>>,
    cameras: Query<(&Transform, &Projection, &Camera), With<SceneView>>,
    lamps: Query<(&Transform, &Placed, &InheritedVisibility, &ZoneCulled), With<Lamp>>,
) {
    let Some(bake) = atlas.bake.clone() else {
        if squares.book.is_some() {
            squares.book = None;
        }
        return;
    };
    if atlas.pool_on() {
        if !atlas.faces.is_empty() {
            atlas.faces.clear();
        }
        let seen = scene_eye(&cameras, lamp_quality(settings.modern_level(ModernLevel::ShadowQuality)).texel_pixels);
        if let Some(eye) = seen.filter(|eye| (eye.texel_spread, eye.at) != (atlas.spread, atlas.eye)) {
            (atlas.spread, atlas.eye) = (eye.texel_spread, eye.at);
        }
        return;
    }
    let key = Arc::as_ptr(&bake).addr();
    if squares.book.is_none() || squares.bake != key {
        *squares = DetailSquares { bake: key, book: Some(FaceBook::new([atlas.side, atlas.height])) };
    }
    *frames += 1;
    if *frames < FACE_PICK_FRAMES {
        return;
    }
    *frames = 0;
    let quality = lamp_quality(settings.modern_level(ModernLevel::ShadowQuality));
    let Some(eye) = scene_eye(&cameras, quality.texel_pixels) else { return };
    let Some(faces) = squares.book.as_mut() else { return };
    let unit = atlas.side / ATLAS_UNITS;
    doors.clear();
    if let (Some(scene), Some(collision)) = (scene.as_deref(), level.as_ref().and_then(|level| level.0.as_ref())) {
        let model = &collision.model;
        let key = Arc::as_ptr(collision).addr();
        if portals.0 != key {
            let middles = model
                .nodes
                .iter()
                .filter(|node| node.zones[0] != node.zones[1] && model.surfaces.get(node.surface).is_some_and(|surface| surface.poly_flags & p2_assets::poly_flags::PORTAL != 0))
                .filter_map(|node| {
                    let corners = model.verts.iter().skip(node.vert_pool).take(usize::from(node.num_vertices)).filter_map(|vert| model.points.get(vert.point));
                    let (sum, count) = corners.fold((Vec3::ZERO, 0.0), |(sum, count), &corner| (sum + Vec3::from(corner), count + 1.0));
                    (count > 0.0).then(|| (node.zones, sum / count))
                });
            *portals = (key, middles.collect());
        }
        let own = p2_collision::point_zone(model, p2_bevy_assets::scene_to_unreal(eye.at, scene.origin));
        if own != 0 {
            doors.extend(portals.1.iter().filter_map(|&([a, b], middle)| {
                let other = if a == own { b } else if b == own { a } else { return None };
                Some((other, Vec3::from(p2_bevy_assets::to_bevy(middle)) + scene.origin))
            }));
        }
    }
    let picked = lamps.iter().filter_map(|(at, placed, shown, zone)| {
        let ahead = if shown.get() {
            None
        } else {
            let &(_, portal) = doors.iter().filter(|(other, _)| zone.zones.contains(other)).min_by(|a, b| a.1.distance_squared(at.translation).total_cmp(&b.1.distance_squared(at.translation)))?;
            Some(portal)
        };
        Some(FaceLamp { number: placed.number, at: at.translation, spot: placed.spot, reach: placed.reach, plain_face: bake.plain_face(placed.number as usize, unit)?, ahead })
    });
    faces.pick(&eye, picked, quality.texels_a_pick);
    let slots = faces.slots();
    if atlas.faces != slots {
        atlas.faces = slots;
    }
}

pub struct LampsPlugin;

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LampSystems {
    Spawn,
    Faces,
    Brightness,
}

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LampRenderSystems {
    Atlas,
    Pages,
    Visibility,
    States,
}

/// Lamps from the map, their shadow atlas and detail squares; the parts with a job of their own are plugins below.
impl Plugin for LampsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LampAtlas>();
        app.init_resource::<LampBook>();
        app.init_resource::<DetailSquares>();
        app.configure_sets(Update, (LampSystems::Spawn, LampSystems::Faces, LampSystems::Brightness).chain().in_set(crate::RenderFollowSystems));
        app.add_systems(Update, (follow_lamps.in_set(LampSystems::Spawn), pick_faces.in_set(LampSystems::Faces)));
        follow_atlas::<LampAtlas>(app);
        app.add_plugins((ExtractResourcePlugin::<LampAtlas>::default(), LampBuffersPlugin, LampBrightnessPlugin, MoverTilesPlugin, CachedVisibilityPlugin));
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [atlas::FILE]);
        app.add_plugins((DecalBinsPlugin, ShadowMaskPlugin, SunLeavesPlugin, ScreenAoPlugin, SkyLightPlugin, page_marks::PageMarksPlugin));
        let counts = PoolCounts::default();
        app.insert_resource(counts.clone());
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.insert_resource(counts);
            render.configure_sets(Render, (LampRenderSystems::Atlas, LampRenderSystems::Pages, LampRenderSystems::Visibility, LampRenderSystems::States).chain().in_set(RenderSystems::PrepareResources));
            render.init_resource::<PlainTilesDrawn>();
            render.init_resource::<LampStates>();
            render.init_resource::<AtlasGpu>();
            render.init_resource::<pages::PageDraws>();
            render.init_resource::<page_pool::PoolState>();
            render.add_systems(
                Render,
                (
                    draw_lamp_atlas.in_set(LampRenderSystems::Atlas),
                    (page_pool::run_page_pool, page_draws::draw_lamp_pages).chain().in_set(LampRenderSystems::Pages),
                    write_lamp_states.in_set(LampRenderSystems::States),
                ),
            );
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
        let placed = |color: Vec3, spot| Placed { number: 0, strength: color.element_sum(), color, range: 100.0, spot, reach: [0.0; 6] };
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
            let lamp = lamp_falloff(Vec3::ZERO, range, None, Vec3::new(distance, 0.0, 0.0));
            assert!((2.0 * lamp - retail).abs() < 1e-5, "{distance}: {lamp} {retail}");
        }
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
    fn a_lamps_record_holds_its_place_radius_colour_and_tile() {
        let light = MeshLight { location: p2_math::Vector::new(100.0, 200.0, 300.0), radius: 64.0, ..MeshLight::default() };
        let tile = 5 | 9 << 8 | 2 << 16;
        let record = lamp_record(&light, 1.0, Vec3::new(1.0, 2.0, 3.0), tile, None);
        let at = Vec3::from(p2_bevy_assets::to_bevy(light.location)) + Vec3::new(1.0, 2.0, 3.0);
        assert_eq!((record.position, record.radius), (at, light.world_radius()));
        assert_eq!((record.color, record.tile), (Vec3::from(linear_light(light.color(1.0))), tile));
        assert_eq!(record.source_size, light.world_radius() * crate::lighting::lamp_size::LAMP_SOURCE_SHARE);
        assert_eq!((record.spot_axis, record.spot_scale, record.spot_offset), (Vec3::ZERO, 0.0, 0.0));
        let crowned = lamp_record(&MeshLight { corona: 160.0, ..light }, 1.0, Vec3::ZERO, tile, Some(30.0));
        assert_eq!(crowned.source_size, crate::lighting::lamp_size::lamp_size(light.world_radius(), Some(160.0), None));
        assert_eq!((record.shadow_size, crowned.shadow_size), (crate::lighting::lamp_size::shadow_size(light.world_radius(), light.brightness, 0.0, None), 30.0));
        assert_eq!(crowned.tile, tile);
    }

    #[test]
    fn a_spots_record_holds_its_direction_and_cone() {
        let light = MeshLight { effect: LightEffect::Spotlight, cone: 128, ..MeshLight::default() };
        let record = lamp_record(&light, 1.0, Vec3::ZERO, UNMAPPED, None);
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
