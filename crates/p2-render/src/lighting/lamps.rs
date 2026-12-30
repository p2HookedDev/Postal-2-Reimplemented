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
pub(crate) use book_binding::{AddedMaterials, AtlasSizeSystems, MaterialAtlas, MaterialSlot, count_tracked, follow_atlas};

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
use crate::world::level_collision::{LevelCollision, StaticCollision};
use crate::world::placements::{FixedPlacements, RemovedCasters};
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
pub(crate) use screen_texture::ScreenTexture;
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
const LARGEST_TILE_SIDE: u32 = 1024;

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
    removed: usize,
    task: Option<Task<LampJobResult>>,
    ready: Option<LampJobResult>,
    sky: Option<(std::thread::JoinHandle<SkyBake>, Arc<AtomicBool>)>,
}

impl LampJob {
    fn schedule(&mut self, environment: Arc<LightEnvironment>, collision: Arc<StaticCollision>, shown: &ShownScene, side: u32, removed: Arc<RemovedCasters>) {
        self.removed = removed.count;
        self.ready = shown.light_bakes.as_ref().filter(|_| removed.count == 0).and_then(|bakes| bakes.lamps.take(&side));
        if self.ready.is_none() {
            let (origin, surfaces, sky_zone) = (shown.origin, shown.shadow_surfaces.clone(), shown.sky_zone);
            self.task = Some(AsyncComputeTaskPool::get().spawn(async move {
                let (world, sunlit) = if side > 0 { world_triangles(&collision, origin, sky_zone, &removed) } else { (Vec::new(), 0) };
                if removed.count == 0 {
                    cached_lamp_job(&environment, &collision, (&world, sunlit), &surfaces, origin, side).0
                } else {
                    bake::lamp_job(&environment, &collision, (&world, sunlit), &surfaces, origin, side, &removed)
                }
            }));
        }
    }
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
    placements: Option<Res<FixedPlacements>>,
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
    let new_scene = job.key != key;
    if new_scene {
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
    }
    let removed = placements.as_ref().map(|placements| &placements.removed);
    let edited = job.removed != removed.map_or(0, |omitted| omitted.count);
    // Publish a completed bake first so a stream of edits cannot keep the lamps dark.
    let idle = job.task.is_none() && job.ready.is_none();
    if (new_scene || (edited && idle))
        && let (Some(environment), Some(collision), Some(shown)) = (&environment, &collision, shown.as_deref())
    {
        job.schedule(environment.clone(), collision.clone(), shown, side, removed.cloned().unwrap_or_default());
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
    let initial = atlas.book.is_none();
    if let Some(collision) = collision.filter(|_| initial && !patches.is_empty()) {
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
    if initial {
        for (index, (light, zones)) in lights.iter().zip(&map).enumerate() {
            spawn_lamp(&mut commands, index, light, &environment, shown.origin, lamp_zone(light, model, zones));
        }
        lamp_clock.start(&lights, shown.origin);
    }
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
        app.add_systems(PostUpdate, follow_atlas_binding::<LampSky, BakedLight>.in_set(crate::MaterialBindingSystems).after(AtlasSizeSystems).before(AssetEventSystems));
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
#[path = "../../../p2-tests/unit/p2-render/lighting/lamps.rs"]
mod tests;
