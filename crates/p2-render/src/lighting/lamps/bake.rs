use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use bevy::ecs::prelude::Res;
use bevy::math::Vec3;
use p2_assets::Model;
use p2_render_cpu::{LightEffect, MeshLight};
use p2_host::settings::{ModernLevel, Settings};
use crate::world::level_collision::StaticCollision;
use crate::world::placements::{CasterGroup, RemovedCasters};
use crate::lighting::actor_light::LightEnvironment;
use super::atlas::{ATLAS_UNITS, LampBake, lamp_bake, world_masked, world_triangles};
use super::book::{BookData, LampRecord};
use super::cells::{CellLamp, book_data, lamp_cells, level_bounds};
use super::grid::{PatchBox, ShadowSurface, cut, patch_box};
use super::{atlas_side, bake_cache, grid};

use crate::modern::linear_light;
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

pub(super) fn on_threads<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    use rayon::prelude::*;
    in_bake_pool(|| (0..count).into_par_iter().with_min_len(ITEMS_PER_BATCH).map(work).collect())
}

pub(super) fn lamp_record(light: &MeshLight, level_brightness: f32, origin: Vec3, fixture: Option<f32>) -> LampRecord {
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

pub(crate) fn is_lamp(light: &MeshLight) -> bool {
    !light.dynamic && !light.special_lit && light.effect != LightEffect::Sunlight && light.color(1.0).iter().sum::<f32>() > 0.0
}

pub(super) fn map_lamps(environment: &LightEnvironment) -> Vec<MeshLight> {
    let mut lamps: Vec<(i32, MeshLight)> = environment.lights.iter().filter(|(_, light)| is_lamp(light)).map(|(&key, &light)| (key, light)).collect();
    lamps.sort_by(|(a_key, a), (b_key, b)| <[f32; 3]>::from(a.location).partial_cmp(&<[f32; 3]>::from(b.location)).unwrap_or(std::cmp::Ordering::Equal).then(a_key.cmp(b_key)));
    lamps.into_iter().map(|(_, light)| light).collect()
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct LampJobResult {
    #[serde(skip)]
    pub(super) lights: Vec<MeshLight>,
    pub(super) zones: Vec<Vec<u8>>,
    pub(super) bake: Option<LampBake>,
    pub(super) book: BookData,
    pub(super) listed: String,
    pub(super) patches: Vec<(u32, [u32; 2])>,
}

const PATCH_ZONE_LIFT: f32 = 4.0;

fn patch_zones(model: &Model, patch: &PatchBox, origin: Vec3) -> [u8; 2] {
    let middle = 0.5 * (Vec3::from(patch.low) + Vec3::from(patch.high)) - origin;
    let zone = |side: f32| p2_collision::point_zone(model, p2_math::Vector::from(p2_bevy_assets::from_bevy((middle + Vec3::from(patch.normal) * (side * PATCH_ZONE_LIFT)).to_array())));
    let front = zone(1.0);
    [front, if patch.sides == grid::Sides::One { front } else { zone(-1.0) }]
}

pub(super) fn lamp_job(environment: &LightEnvironment, collision: &StaticCollision, (triangles, sunlit): (&[[[f32; 3]; 3]], usize), surfaces: &[ShadowSurface], origin: Vec3, side: u32, removed: &RemovedCasters) -> LampJobResult {
    let lamps = map_lamps(environment);
    let active;
    let boxes = if removed.count == 0 {
        &collision.fixtures
    } else {
        active = removed.remaining(CasterGroup::Fixtures, &collision.fixtures).copied().collect();
        &active
    };
    let fixtures: Vec<_> = lamps.iter().map(|light| crate::lighting::lamp_size::fixture_of(light.location.into(), boxes)).collect();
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
    let bake = (side > 0).then(|| lamp_bake(triangles, sunlit, &world_masked(collision, origin, removed), &spheres));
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
    let book = book_data(&cells, &records, &firsts, &zones, &faced);
    LampJobResult { lights: lamps, zones, bake, book, listed, patches }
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
    pub(super) lamps: Prebaked<u32, LampJobResult>,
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
    let side = atlas_side((LOAD_LEVELS.load(Ordering::Relaxed) & 255) as u8);
    let (world, sunlit) = world_triangles(collision, origin, sky_zone, &Default::default());
    let (baked, how) = cached_lamp_job(environment, collision, (&world, sunlit), surfaces, origin, side);
    Some((Arc::new(LightBakes { lamps: Prebaked::new(side, baked) }), how))
}

pub(super) fn cached_lamp_job(environment: &LightEnvironment, collision: &StaticCollision, (world, sunlit): (&[[[f32; 3]; 3]], usize), surfaces: &[ShadowSurface], origin: Vec3, side: u32) -> (LampJobResult, LoadBake) {
    let inputs = bake_cache::BakeInputs { environment, collision, world, surfaces, origin, side };
    let place = bake_cache::folder().map(|folder| (folder, bake_cache::key(&inputs, bake_cache::code_stamp())));
    if let Some(mut baked) = place.as_ref().and_then(|(folder, key)| bake_cache::load::<LampJobResult>(folder, *key)) {
        baked.lights = map_lamps(environment);
        if let Some(bake) = &mut baked.bake {
            bake.restore(world, sunlit, &world_masked(collision, origin, &Default::default()));
        }
        return (baked, LoadBake::Cached);
    }
    let start = Instant::now();
    let baked = lamp_job(environment, collision, (world, sunlit), surfaces, origin, side, &Default::default());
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
