use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

use bevy::asset::{AssetId, Assets, Handle, RenderAssetUsages};
use bevy::ecs::observer::On;
use bevy::ecs::prelude::{Commands, Entity, Local, Res, ResMut, Resource};
use bevy::image::Image;
use bevy::light::ClusteredDecal;
use bevy::math::{Mat3, Quat, Vec3};
use bevy::render::RenderApp;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{Extent3d, ShaderType, TextureDimension, TextureFormat, TextureUsages};
use bevy::render::storage::ShaderBuffer;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use bevy::transform::components::Transform;
use p2_host::frame_times::FrameTimes;
use p2_host::settings::NORMAL_FLUID_DETAIL;
use p2_math::Vector;
use p2_handoff::FluidType;
use rustc_hash::FxHashMap;

use super::kicks::{Kick, MOST_KICKS, PROBE_WORDS};
use super::{LiquidTextures, puke_decal};
use crate::world::level_collision::StaticCollision;

pub const SIDE: u32 = 128;
pub const TEXEL: f32 = 2.0;
pub(crate) const TILE: f32 = SIDE as f32 * TEXEL;
pub const TEXELS: usize = (SIDE * SIDE) as usize;
pub const APRON: u32 = 2;
pub const SLOT_SIDE: u32 = SIDE + 2 * APRON;
pub const SLOTS_SIDE: u32 = 8;
pub(crate) const MOST_SLOTS: u32 = SLOTS_SIDE * SLOTS_SIDE;
/// Buffer layout: a reach word per slot, the kick probes, the emit counter and ring, the load slots, the tag.
pub(crate) const EMIT_FROM: u32 = MOST_SLOTS + MOST_KICKS * PROBE_WORDS;
pub(crate) const MOST_EMITS: u32 = 64;
pub(crate) const EMIT_WORDS: u32 = 4;
pub(crate) const LOAD_FROM: u32 = EMIT_FROM + 1 + MOST_EMITS * EMIT_WORDS;
pub(crate) const MOST_CARRIERS: u32 = 48;
pub(crate) const LOAD_WORDS: u32 = 2;
pub(crate) const LOAD_SCALE: f32 = 256.0;
pub(crate) const TAG_AT: u32 = LOAD_FROM + MOST_CARRIERS * LOAD_WORDS;
pub(crate) const REACH_WORDS: u32 = TAG_AT + 1;
pub const FILM: f32 = 0.3;
pub(crate) const PASTE_FILM: f32 = 0.8;
/// Constants here mirror `liquid_layer.wesl` and `liquid_pool.wesl`.
pub(crate) const BLOODY_PUKE_SHARE: f32 = 0.6;
pub(crate) const STEP: f32 = 1.0 / 60.0;
pub(crate) const WALL: f32 = 1e30;
const FEED_REACH: f32 = 24.0;
const BESIDE_REACH: f32 = 128.0;
const MOST_LAYERS: i32 = 4;
const STEP_UP: f32 = 24.0;
const CLEAR: f32 = 2.0;
const REACH: f32 = 128.0;
const ROOM: f32 = 48.0;
const FLOOR_LEAST: f32 = 0.42;
const SEED_RISE: f32 = 128.0;
const LINK_LEAST: u32 = 8;
const MOST_PENDING: usize = 256;
const WET_GRACE: f32 = 2.0;
/// Reach word: bit k where liquid meets edge `WAYS[k]` with no tile beyond; `WET` while the tile holds liquid.
const WAYS: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
const WET: u32 = 16;
const SHAPE_REACH: f32 = 1.45;
pub const FILM_LIFE: f32 = 4.0;
const IDLE_LIVES: f32 = 3.0;
const MOST_FLUID_DETAIL: i32 = 11;
const NEAR_FOREVER: f32 = 3600.0;
pub(crate) const SCORCH_LIFE: f32 = 40.0;
pub(crate) const ADDS: u32 = 1;
const JET: u32 = 4;
pub(crate) const BURNING: u32 = 2;
/// Frame buffer blending 7, which no game projector uses, marks the decal as liquid. Its slot rides in bits 8 to 15.
const LIQUID_DECAL_TAG: u32 = 0x8000_0000 | 0x10_0000 | 0xf_0000 | 7;
const BOX_MARGIN: f32 = 12.0;
const YAWS: i32 = 64;
const CEILING: i32 = -9;
const TOP_PITCH: i32 = 3;
const PITCH_STEP: f32 = TAU / 36.0;
const PLANE_SNAP: f32 = 2.0;
pub(crate) const WALL_FIT: f32 = 6.0;
pub(crate) const FACE_MATCH: f32 = 0.9;
pub(crate) const WALL_TILE_TAG: u32 = 0x80_0000;
const PLANE_JOIN: f32 = 4.0;

pub(crate) trait Floor {
    fn floor_below(&self, from: Vector, reach: f32) -> Option<f32>;
    fn clear(&self, from: Vector, to: Vector) -> bool;
}

impl Floor for StaticCollision {
    fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
        let hit = self.surface_hit(from, from - Vector::new(0.0, 0.0, reach))?;
        (hit.time > 0.0 && hit.normal.z > FLOOR_LEAST).then_some(hit.location.z)
    }

    fn clear(&self, from: Vector, to: Vector) -> bool {
        self.surface_hit(from, to).is_none()
    }
}

pub(crate) trait Surfaces {
    fn hit(&self, from: Vector, to: Vector) -> Option<(Vector, Vector)>;
}

impl Surfaces for StaticCollision {
    fn hit(&self, from: Vector, to: Vector) -> Option<(Vector, Vector)> {
        self.surface_hit(from, to).filter(|hit| hit.time > 0.0).map(|hit| (hit.location, hit.normal))
    }
}

#[derive(ShaderType, Clone, Copy, Debug, PartialEq)]
pub struct LayerSlot {
    pub around: [i32; 9],
    pub first_source: u32,
    pub sources: u32,
    pub atlas_x: u32,
    pub atlas_y: u32,
    pub mid: f32,
    pub first_kick: u32,
    pub kicks: u32,
    pub(crate) plane: u32,
    pub(crate) down: f32,
}

impl Default for LayerSlot {
    fn default() -> Self {
        Self { around: [-1; 9], first_source: 0, sources: 0, atlas_x: 0, atlas_y: 0, mid: 0.0, first_kick: 0, kicks: 0, plane: 0, down: 0.0 }
    }
}

#[repr(C)]
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LayerSource {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub amount: f32,
    pub kind: f32,
    pub adds: u32,
    pub seed: u32,
    pub z: f32,
    pub grade_x: f32,
    pub grade_y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Feed {
    Hold(f32),
    Add(f32),
    Jet(f32, Vector),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Feeding {
    pub(crate) at: Vector,
    pub(crate) radius: f32,
    pub(crate) kind: FluidType,
    pub(crate) feed: Feed,
    pub(crate) burning: bool,
    pub(crate) normal: Vector,
}

impl Feeding {
    fn reach(&self) -> f32 {
        match self.feed {
            Feed::Hold(_) => self.radius * SHAPE_REACH,
            Feed::Add(_) => self.radius,
            Feed::Jet(..) => self.radius * 1.6,
        }
    }

    pub(crate) fn face(&self) -> Option<Vector> {
        (self.normal.z <= 0.5).then_some(self.normal)
    }

    fn grade(&self) -> [f32; 2] {
        let up = self.normal.z.max(FLOOR_LEAST);
        [-self.normal.x / up * TEXEL, -self.normal.y / up * TEXEL]
    }
}

#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct LayerFrame {
    pub capacity: u32,
    pub level: u32,
    pub steps: u32,
    pub slots: Vec<LayerSlot>,
    pub active: Vec<u32>,
    pub sources: Vec<LayerSource>,
    pub cleared: Vec<u32>,
    pub route_stats: [usize; 4],
    /// Visible arcs, surface contacts, matched script hits and new impact beads.
    pub stream_stats: [usize; 4],
    pub floors: Vec<(u32, Arc<Vec<f32>>)>,
    pub atlas: Option<AssetId<Image>>,
    pub reach: Option<AssetId<ShaderBuffer>>,
    pub film_life: f32,
    pub kicks: Vec<Kick>,
}

impl Default for LayerFrame {
    fn default() -> Self {
        Self {
            capacity: 0,
            level: 0,
            steps: 0,
            slots: Vec::new(),
            active: Vec::new(),
            sources: Vec::new(),
            kicks: Vec::new(),
            cleared: Vec::new(),
            route_stats: [0; 4],
            stream_stats: [0; 4],
            floors: Vec::new(),
            atlas: None,
            reach: None,
            film_life: FILM_LIFE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct TileKey {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) layer: i32,
}

impl TileKey {
    fn corner(self) -> Vector {
        Vector::new(self.x as f32 * TILE, self.y as f32 * TILE, 0.0)
    }
}

pub(super) fn column(at: Vector) -> [i32; 2] {
    [(at.x / TILE).floor() as i32, (at.y / TILE).floor() as i32]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PlaneKey {
    pub(crate) yaw: i32,
    pub(crate) pitch: i32,
    pub(crate) offset: i32,
    pub(crate) u: i32,
    pub(crate) v: i32,
}

#[derive(Default)]
struct PlaneDirections([u64; (TOP_PITCH - CEILING + 1) as usize]);

impl PlaneDirections {
    fn include(&mut self, key: PlaneKey) {
        self.0[(key.pitch - CEILING) as usize] |= 1_u64 << key.yaw;
    }

    fn contains(&self, yaw: i32, pitch: i32) -> bool {
        self.0[(pitch - CEILING) as usize] & (1_u64 << yaw) != 0
    }
}

impl PlaneKey {
    fn at(at: Vector, normal: Vector) -> Self {
        let yaw = (normal.y.atan2(normal.x) / (TAU / YAWS as f32)).round() as i32;
        let pitch = (normal.z.clamp(-1.0, 1.0).asin() / PITCH_STEP).round() as i32;
        Self::on(yaw, pitch, at)
    }

    fn on(yaw: i32, pitch: i32, at: Vector) -> Self {
        let (yaw, pitch) = Self::orientation(yaw, pitch);
        Self::project(yaw, pitch, at).0
    }

    fn orientation(yaw: i32, pitch: i32) -> (i32, i32) {
        let pitch = pitch.clamp(CEILING, TOP_PITCH);
        let yaw = if pitch == CEILING { 0 } else { yaw.rem_euclid(YAWS) };
        (yaw, pitch)
    }

    fn axes(yaw: i32, pitch: i32) -> [Vector; 3] {
        const COUNT: usize = ((TOP_PITCH - CEILING + 1) * YAWS) as usize;
        static AXES: std::sync::LazyLock<[[Vector; 3]; COUNT]> = std::sync::LazyLock::new(|| {
            std::array::from_fn(|i| {
                let key = PlaneKey { yaw: i as i32 % YAWS, pitch: CEILING + i as i32 / YAWS, offset: 0, u: 0, v: 0 };
                [key.normal(), key.along(), key.across()]
            })
        });
        AXES[((pitch - CEILING) * YAWS + yaw) as usize]
    }

    fn project(yaw: i32, pitch: i32, at: Vector) -> (Self, f32) {
        let [normal, along, across] = Self::axes(yaw, pitch);
        let [u, v] = column(Vector::new(at.dot(along), at.dot(across), 0.0));
        let distance = at.dot(normal);
        (Self { yaw, pitch, offset: (distance / PLANE_SNAP).round() as i32, u, v }, distance)
    }

    fn normal(self) -> Vector {
        let (yaw, pitch) = (self.yaw as f32 * TAU / YAWS as f32, self.pitch as f32 * PITCH_STEP);
        Vector::new(pitch.cos() * yaw.cos(), pitch.cos() * yaw.sin(), pitch.sin())
    }

    fn along(self) -> Vector {
        let yaw = self.yaw as f32 * TAU / YAWS as f32;
        Vector::new(-yaw.sin(), yaw.cos(), 0.0)
    }

    fn across(self) -> Vector {
        self.normal().cross(self.along())
    }

    fn plane(self) -> f32 {
        self.offset as f32 * PLANE_SNAP
    }

    fn shift(self, origin: Vec3) -> f32 {
        self.normal().dot(Vector::new(origin.x, origin.z, origin.y))
    }

    #[cfg(test)]
    fn flat(self, at: Vector) -> Vector {
        Vector::new(at.dot(self.along()), at.dot(self.across()), 0.0)
    }

    fn corner(self) -> Vector {
        self.normal() * self.plane() + self.along() * (self.u as f32 * TILE) + self.across() * (self.v as f32 * TILE)
    }

    fn down(self) -> f32 {
        let normal = self.normal();
        if self.pitch == CEILING { 0.0 } else { normal.x.hypot(normal.y) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PlaneTile {
    pub(crate) corner: Vector,
    pub(crate) along: Vector,
    pub(crate) across: Vector,
    pub(crate) normal: Vector,
    pub(crate) shift: f32,
    pub(crate) slot: u32,
}

pub(crate) fn trace_plane(surfaces: &impl Surfaces, key: PlaneKey, shift: f32) -> Vec<f32> {
    let (normal, along, across, corner) = (key.normal(), key.along(), key.across(), key.corner());
    (0..SIDE)
        .flat_map(|j| (0..SIDE).map(move |i| (i, j)))
        .map(|(i, j)| {
            let on = corner + along * ((i as f32 + 0.5) * TEXEL) + across * ((j as f32 + 0.5) * TEXEL);
            let face = surfaces.hit(on + normal * WALL_FIT, on - normal * WALL_FIT);
            face.filter(|(_, face)| face.dot(normal) > FACE_MATCH).map_or(WALL, |_| key.plane() + shift)
        })
        .collect()
}

struct Tile {
    slot: u32,
    first_z: f32,
    last_fed: f32,
    wet: f32,
    burnt: f32,
    tracing: Option<Task<Vec<f32>>>,
    floors: Option<Arc<Vec<f32>>>,
    beside: Vec<Arc<Vec<f32>>>,
    span: Option<[f32; 2]>,
    decal: Option<Entity>,
    placed: Transform,
    mid: f32,
    links: [i32; 9],
    pending: Vec<LayerSource>,
    grown: u8,
    puke: bool,
}

impl Tile {
    fn new(slot: u32, first_z: f32, mid: f32, now: f32, tracing: Option<Task<Vec<f32>>>) -> Self {
        let mut links = [-1; 9];
        links[4] = slot as i32;
        Self {
            slot,
            first_z,
            last_fed: now,
            wet: f32::NEG_INFINITY,
            burnt: f32::NEG_INFINITY,
            tracing,
            floors: None,
            beside: Vec::new(),
            span: None,
            decal: None,
            placed: Transform::IDENTITY,
            mid,
            links,
            pending: Vec::new(),
            grown: 0,
            puke: false,
        }
    }

    fn feed(&mut self, source: LayerSource, by_slot: &mut [Vec<LayerSource>]) {
        if self.tracing.is_none() {
            by_slot[self.slot as usize].push(source);
        } else if source.adds & ADDS != 0 && self.pending.len() < MOST_PENDING {
            self.pending.push(source);
        }
    }
}

#[derive(Clone, Copy)]
struct Seed {
    texel: usize,
    top: f32,
    reach: f32,
    came: Option<Vector>,
}

fn texel_middle(key: TileKey, texel: usize) -> Vector {
    let side = SIDE as usize;
    key.corner() + Vector::new((texel % side) as f32 + 0.5, (texel / side) as f32 + 0.5, 0.0) * TEXEL
}

fn texel_at(key: TileKey, at: Vector) -> usize {
    let local = (at - key.corner()) * (1.0 / TEXEL);
    let [i, j] = [local.x, local.y].map(|v| (v.floor() as usize).min(SIDE as usize - 1));
    j * SIDE as usize + i
}

fn trace_floor(floor: &impl Floor, key: TileKey, seeds: &[Seed], taken: &[Arc<Vec<f32>>], beside: &[((i32, i32), Arc<Vec<f32>>)], lift: f32) -> Vec<f32> {
    let side = SIDE as usize;
    let mut floors = vec![WALL; TEXELS];
    let mut came_from = vec![usize::MAX; TEXELS];
    let mut queue: VecDeque<Seed> = seeds.iter().copied().collect();
    while let Some(Seed { texel, top, reach, came }) = queue.pop_front() {
        if floors.get(texel).is_none_or(|&z| z < WALL) {
            continue;
        }
        let middle = texel_middle(key, texel);
        let Some(z) = floor.floor_below(Vector::new(middle.x, middle.y, top), reach) else { continue };
        if taken.iter().any(|other| other.get(texel).is_some_and(|&there| (there - lift - z).abs() < STEP_UP)) {
            continue;
        }
        if let Some(came) = came {
            if !open_between(floor, came, middle, came.z.max(z)) {
                continue;
            }
            came_from[texel] = texel_at(key, came);
        }
        floors[texel] = z + lift;
        let (i, j) = (texel % side, texel / side);
        let around = [i.checked_sub(1).map(|i| (i, j)), (i + 1 < side).then_some((i + 1, j)), j.checked_sub(1).map(|j| (i, j)), (j + 1 < side).then_some((i, j + 1))];
        let next = around.into_iter().flatten().map(|(i, j)| j * side + i).filter(|&next| floors[next] >= WALL);
        let came = Some(Vector::new(middle.x, middle.y, z));
        queue.extend(next.map(|next| Seed { texel: next, top: z + STEP_UP, reach: REACH, came }));
    }
    wall_off(floor, key, &mut floors, &came_from, beside, lift);
    floors
}

fn open_between(floor: &impl Floor, a: Vector, b: Vector, z: f32) -> bool {
    floor.clear(Vector::new(a.x, a.y, z + CLEAR), Vector::new(b.x, b.y, z + CLEAR))
}

fn wall_off(floor: &impl Floor, key: TileKey, floors: &mut [f32], came_from: &[usize], beside: &[((i32, i32), Arc<Vec<f32>>)], lift: f32) {
    let side = SIDE as usize;
    let mut opens = vec![0_u8; TEXELS];
    let mut blocked = Vec::new();
    for a in (0..TEXELS).filter(|&a| floors[a] < WALL) {
        let (i, j) = (a % side, a / side);
        for b in [(i + 1 < side).then_some(a + 1), (j + 1 < side).then_some(a + side)].into_iter().flatten().filter(|&b| floors[b] < WALL) {
            if came_from[a] == b || came_from[b] == a || open_between(floor, texel_middle(key, a), texel_middle(key, b), floors[a].max(floors[b]) - lift) {
                opens[a] += 1;
                opens[b] += 1;
            } else {
                blocked.push((a, b));
            }
        }
    }
    for (a, b) in blocked {
        if floors[a] < WALL && floors[b] < WALL {
            floors[if opens[a] < opens[b] { a } else { b }] = WALL;
        }
    }
    for (way, across) in beside {
        wall_border(floor, key, floors, *way, across, lift);
    }
}

fn wall_border(floor: &impl Floor, key: TileKey, floors: &mut [f32], (dx, dy): (i32, i32), across: &[f32], lift: f32) {
    let other = TileKey { x: key.x + dx, y: key.y + dy, ..key };
    for (a, b) in border(dx, dy) {
        let (here, there) = (floors[a], across[b]);
        if here < WALL && there < WALL && (here - there).abs() < STEP_UP && !open_between(floor, texel_middle(key, a), texel_middle(other, b), here.max(there) - lift) {
            floors[a] = WALL;
        }
    }
}

fn border(dx: i32, dy: i32) -> impl Iterator<Item = (usize, usize)> {
    let (side, last) = (SIDE as usize, SIDE as usize - 1);
    let edge = move |d: i32, t: usize| match d {
        1 => (last, 0),
        -1 => (0, last),
        _ => (t, t),
    };
    let count = if dx != 0 && dy != 0 { 1 } else { side };
    (0..count).map(move |t| {
        let ((ax, bx), (ay, by)) = (edge(dx, t), edge(dy, t));
        (ay * side + ax, by * side + bx)
    })
}

fn border_match(here: &[f32], there: &[f32], dx: i32, dy: i32) -> Option<(u32, f32)> {
    let (matches, off) = border(dx, dy)
        .filter_map(|(a, b)| Some((*here.get(a)?, *there.get(b)?)))
        .filter(|&(a, b)| a < WALL && b < WALL && (a - b).abs() < STEP_UP)
        .fold((0, 0.0), |(matches, off), (a, b)| (matches + 1, off + (a - b).abs()));
    let least = if dx != 0 && dy != 0 { 1 } else { LINK_LEAST };
    (matches >= least).then_some((matches, off))
}

fn floor_span(floors: &[f32]) -> Option<[f32; 2]> {
    floors.iter().filter(|&&z| z < WALL).fold(None, |span, &z| {
        let [lo, hi] = span.unwrap_or([z, z]);
        Some([lo.min(z), hi.max(z)])
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Level<'a> {
    pub(crate) collision: Option<&'a Arc<StaticCollision>>,
    pub(crate) origin: Vec3,
    pub(crate) now: f32,
}

pub(crate) fn fluid_life(detail: i32, seconds: f32) -> f32 {
    match detail.clamp(1, MOST_FLUID_DETAIL) {
        NORMAL_FLUID_DETAIL => seconds,
        MOST_FLUID_DETAIL => NEAR_FOREVER,
        short if short < NORMAL_FLUID_DETAIL => (NORMAL_FLUID_DETAIL + short) as f32 / 10.0 * seconds,
        long => (long - NORMAL_FLUID_DETAIL + 1) as f32 * seconds,
    }
}

#[derive(Resource, Default)]
pub struct LiquidLayer {
    tiles: FxHashMap<TileKey, Tile>,
    planes: FxHashMap<PlaneKey, Tile>,
    free: Vec<u32>,
    capacity: u32,
    level: u32,
    atlas: Option<Handle<Image>>,
    reach: Option<Handle<ShaderBuffer>>,
    reached: Vec<u32>,
    pub(super) probed: Vec<(u32, [u32; PROBE_WORDS as usize])>,
    pub(super) emitted: Vec<[u32; EMIT_WORDS as usize]>,
    pub(super) taken: Vec<(u32, f32, f32)>,
    tag: u32,
    links_stale: bool,
    spare: f32,
    no_room: bool,
    by_slot: Vec<Vec<LayerSource>>,
    routes: Vec<Option<(Vector, Route)>>,
    route_lift: f32,
    planes_changed: bool,
    evictions: usize,
}

#[derive(Clone, Copy)]
enum Route {
    Floor(TileKey),
    Wall(Vector, PlaneKey),
}

// Births and deaths in one emitter can shift every following feed.
fn align_routes(routes: &mut Vec<Option<(Vector, Route)>>, feeds: &[Feeding]) {
    let (old, new) = (routes.len(), feeds.len());
    if old == new {
        return;
    }
    let tail = routes.iter().rev().zip(feeds.iter().rev()).take_while(|(route, feed)| route.is_some_and(|(at, _)| at == feed.at)).count();
    if new > old {
        routes.resize(new, None);
    }
    if tail > 0 {
        routes.copy_within(old - tail..old, new - tail);
    }
    routes.truncate(new);
}

pub(crate) fn make_liquid_atlas(mut layer: ResMut<LiquidLayer>, mut images: ResMut<Assets<Image>>, buffers: Option<ResMut<Assets<ShaderBuffer>>>, mut commands: Commands) {
    layer.atlas.get_or_insert_with(|| new_liquid_atlas(&mut images));
    if let Some(mut buffers) = buffers
        && layer.reach.is_none()
    {
        let reach = buffers.add(ShaderBuffer { label: "liquid reach".into(), ..ShaderBuffer::with_size(u64::from(REACH_WORDS) * size_of::<u32>() as u64, RenderAssetUsages::RENDER_WORLD) });
        commands.spawn(Readback::buffer(reach.clone())).observe(read_reach);
        layer.reach = Some(reach);
    }
}

fn read_reach(event: On<ReadbackComplete>, mut layer: ResMut<LiquidLayer>, mut words: Local<Vec<u32>>) {
    words.clear();
    words.extend(event.data.as_chunks::<4>().0.iter().map(|&word| u32::from_le_bytes(word)));
    layer.take_readback(&words);
}

pub(crate) fn mark_puke_tiles(mut layer: ResMut<LiquidLayer>, textures: Res<LiquidTextures>, mut commands: Commands, mut times: Option<ResMut<FrameTimes>>) {
    let _span = times.as_deref_mut().map(|times| times.span("liquids: puke tiles"));
    let Some(splat) = &textures.puke_splat else { return };
    let LiquidLayer { tiles, planes, .. } = &mut *layer;
    for tile in tiles.values_mut().chain(planes.values_mut()) {
        if let Some(decal) = tile.decal
            && !tile.puke
        {
            tile.puke = true;
            commands.spawn(puke_decal(splat, decal));
        }
    }
}

pub(crate) fn film_of(kind: FluidType) -> f32 {
    match kind {
        FluidType::Puke => PASTE_FILM,
        FluidType::BloodyPuke => FILM + (PASTE_FILM - FILM) * (1.0 - BLOODY_PUKE_SHARE),
        _ => FILM,
    }
}

pub(crate) fn capacity(level: u8) -> u32 {
    (4 + 6 * u32::from(level)).min(MOST_SLOTS)
}

pub fn new_liquid_atlas(images: &mut Assets<Image>) -> Handle<Image> {
    let side = SLOTS_SIDE * SLOT_SIDE;
    let mut image = Image::new_uninit(Extent3d { width: side, height: side, depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::Rgba16Float, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC;
    images.add(image)
}

fn decal_transform(key: TileKey, [lo, hi]: [f32; 2], origin: Vec3) -> Transform {
    let corner = key.corner();
    Transform::from_translation(Vec3::new(corner.x + TILE * 0.5 + origin.x, (lo + hi) * 0.5, corner.y + TILE * 0.5 + origin.z))
        .with_rotation(Quat::from_rotation_x(-FRAC_PI_2))
        .with_scale(Vec3::new(TILE, TILE, hi - lo + 2.0 * BOX_MARGIN))
}

fn plane_decal_transform(key: PlaneKey, origin: Vec3) -> Transform {
    let bevy = |v: Vector| Vec3::from(p2_bevy_assets::to_bevy(v));
    let middle = key.corner() + (key.along() + key.across()) * (TILE * 0.5);
    Transform::from_translation(bevy(middle) + origin)
        .with_rotation(Quat::from_mat3(&Mat3::from_cols(bevy(key.along()), -bevy(key.across()), bevy(key.normal()))))
        .with_scale(Vec3::new(TILE, TILE, 2.0 * (WALL_FIT + TEXEL)))
}

fn layer_source(feeding: &Feeding, local: Vector, ground: f32, [grade_x, grade_y]: [f32; 2]) -> LayerSource {
    let (amount, adds) = match feeding.feed {
        Feed::Hold(depth) => (depth, 0),
        Feed::Add(volume) => (volume, ADDS),
        Feed::Jet(volume, _) => (volume, ADDS | JET),
    };
    let adds = if feeding.burning { adds | BURNING } else { adds };
    let [x, y, z] = [feeding.at.x, feeding.at.y, feeding.at.z].map(|v| v.round() as i32);
    let seed = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ z.wrapping_mul(83_492_791)) as u32;
    let seed = if let Feed::Jet(_, way) = feeding.feed {
        let pack = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16 as u32;
        pack(way.x) | (pack(way.y) << 16)
    } else { seed };
    LayerSource { x: local.x, y: local.y, radius: feeding.radius / TEXEL, amount, kind: f32::from(feeding.kind as u8), adds, seed, z: ground, grade_x, grade_y }
}

fn take_trace(tile: &mut Tile, frame: &mut LayerFrame, by_slot: &mut [Vec<LayerSource>]) -> bool {
    if !tile.tracing.as_ref().is_some_and(Task::is_finished) {
        return false;
    }
    let Some(floors) = tile.tracing.take().map(block_on) else { return false };
    tile.span = floor_span(&floors);
    let floors = Arc::new(floors);
    tile.floors = Some(floors.clone());
    frame.floors.push((tile.slot, floors));
    by_slot[tile.slot as usize].append(&mut tile.pending);
    true
}

fn idlest<K: Copy>(tiles: &FxHashMap<K, Tile>, now: f32) -> Option<(K, f32)> {
    tiles.iter().filter(|(_, tile)| now - tile.last_fed > 1.0).map(|(&key, tile)| (key, tile.last_fed.max(tile.wet))).min_by(|a, b| a.1.total_cmp(&b.1))
}

fn add_slot(frame: &mut LayerFrame, tile: &Tile, around: [i32; 9], sources: &mut Vec<LayerSource>) {
    let (atlas_x, atlas_y) = (tile.slot % SLOTS_SIDE * SLOT_SIDE, tile.slot / SLOTS_SIDE * SLOT_SIDE);
    frame.slots[tile.slot as usize] = LayerSlot { around, first_source: frame.sources.len() as u32, sources: sources.len() as u32, atlas_x, atlas_y, mid: tile.mid, ..LayerSlot::default() };
    frame.sources.append(sources);
    frame.active.push(tile.slot);
}

fn touched(at: Vector, radius: f32) -> impl Iterator<Item = [i32; 2]> {
    let ([x0, y0], [x1, y1]) = (column(at - Vector::new(radius, radius, 0.0)), column(at + Vector::new(radius, radius, 0.0)));
    (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| [x, y]))
}

fn floor_under(key: TileKey, floors: &[f32], at: Vector, lift: f32) -> Option<f32> {
    floors.get(texel_at(key, at)).filter(|&&z| z < WALL).map(|&z| z - lift)
}

impl LiquidLayer {
    fn nearby_layers(&self, [x, y]: [i32; 2], at: Vector, lift: f32, reach: f32) -> impl Iterator<Item = (TileKey, bool, f32)> + '_ {
        let base = TileKey { x, y, layer: 0 };
        let texel = texel_at(base, at);
        (0..MOST_LAYERS).filter_map(move |layer| {
            let key = TileKey { layer, ..base };
            let tile = self.tiles.get(&key)?;
            let Some(floors) = tile.floors.as_deref().filter(|_| tile.span.is_some()) else {
                let off = (tile.first_z - at.z).abs();
                return (off < reach).then_some((key, true, off));
            };
            let floor = *floors.get(texel).filter(|&&z| z < WALL)? - lift;
            let off = (floor - at.z).abs();
            if off < reach {
                return Some((key, false, off));
            }
            let middle = texel_middle(key, texel);
            let far = (middle.x - at.x).hypot(middle.y - at.y);
            (off < reach + far.min(SEED_RISE)).then_some((key, false, off))
        })
    }

    fn layer_near(&self, column: [i32; 2], at: Vector, lift: f32, reach: f32) -> Option<TileKey> {
        let mut best = None;
        for (key, pending, distance) in self.nearby_layers(column, at, lift, reach) {
            // Layers are visited in order, so this keeps the first match on equal heights.
            if !pending && distance == 0.0 {
                return Some(key);
            }
            if best.is_none_or(|(_, untraced, off)| (pending, distance) < (untraced, off)) {
                best = Some((key, pending, distance));
            }
        }
        best.map(|(key, ..)| key)
    }

    pub(super) fn floor_tiles(&self) -> impl Iterator<Item = (Vector, [f32; 2], u32)> {
        self.tiles.iter().filter_map(|(key, tile)| Some((key.corner(), tile.span?, tile.slot)))
    }

    pub(super) fn floor_texel(&self, slot: u32, texel: u32, lift: f32) -> Option<Vector> {
        let (key, tile) = self.tiles.iter().find(|(_, tile)| tile.slot == slot)?;
        let floor = *tile.floors.as_deref()?.get(texel as usize).filter(|&&z| z < WALL)?;
        Some(Vector { z: floor - lift, ..texel_middle(*key, texel as usize) })
    }

    pub(super) fn plane_tiles(&self, origin: Vec3) -> impl Iterator<Item = PlaneTile> + '_ {
        self.planes.iter().filter(|(_, tile)| tile.floors.is_some()).map(move |(&key, tile)| PlaneTile {
            corner: key.corner(),
            along: key.along(),
            across: key.across(),
            normal: key.normal(),
            shift: key.shift(origin),
            slot: tile.slot,
        })
    }

    fn take_readback(&mut self, words: &[u32]) {
        let tag = words.get(TAG_AT as usize).copied().unwrap_or_default();
        if tag == self.tag {
            return;
        }
        self.tag = tag;
        let (reach, rest) = words.split_at(words.len().min(MOST_SLOTS as usize));
        let (probes, rest) = rest.split_at(rest.len().min((MOST_KICKS * PROBE_WORDS) as usize));
        let (emits, loads) = rest.split_at(rest.len().min((LOAD_FROM - EMIT_FROM) as usize));
        let answered = probes.as_chunks::<{ PROBE_WORDS as usize }>().0.iter().enumerate().filter(|(_, probe)| probe[0] != 0);
        self.probed.extend(answered.map(|(probe, &words)| (probe as u32, words)));
        if let Some((&count, ring)) = emits.split_first() {
            self.emitted.extend(ring.as_chunks::<{ EMIT_WORDS as usize }>().0.iter().take(count.min(MOST_EMITS) as usize));
        }
        let loads = loads.as_chunks::<{ LOAD_WORDS as usize }>().0.iter().take(MOST_CARRIERS as usize).enumerate();
        self.taken.extend(loads.filter(|(_, load)| load[0] > 0).map(|(slot, &[volume, kind])| (slot as u32, volume as f32 / LOAD_SCALE, f32::from_bits(kind))));
        self.reached.clear();
        self.reached.extend_from_slice(reach);
    }

    pub(super) fn floor_at(&self, at: Vector, lift: f32, reach: f32) -> Option<f32> {
        let key = self.layer_near(column(at), at, lift, reach)?;
        floor_under(key, self.tiles.get(&key)?.floors.as_deref()?, at, lift)
    }

    pub(crate) fn reset(&mut self, commands: &mut Commands, capacity: u32) {
        for tile in self.tiles.drain().map(|(_, tile)| tile).chain(self.planes.drain().map(|(_, tile)| tile)) {
            if let Some(decal) = tile.decal {
                commands.entity(decal).despawn();
            }
        }
        self.free = (0..capacity).rev().collect();
        self.routes.clear();
        self.reached.clear();
        self.emitted.clear();
        self.taken.clear();
        (self.capacity, self.level, self.spare) = (capacity, self.level.wrapping_add(1), 0.0);
    }

    fn tile(&mut self, column: [i32; 2], at: Vector, level: Level, cleared: &mut Vec<u32>, commands: &mut Commands) {
        if (self.no_room && self.free.is_empty()) || self.nearby_layers(column, at, level.origin.y, FEED_REACH).next().is_some() {
            return;
        }
        let key = TileKey { x: column[0], y: column[1], layer: 0 };
        let texel = texel_at(key, at);
        let middle = texel_middle(key, texel);
        let rise = (middle.x - at.x).hypot(middle.y - at.y).min(SEED_RISE);
        self.new_tile(column, at.z, vec![Seed { texel, top: at.z + STEP_UP + rise, reach: REACH + 2.0 * rise, came: None }], level, cleared, commands);
    }

    fn new_tile(&mut self, [x, y]: [i32; 2], first_z: f32, seeds: Vec<Seed>, level: Level, cleared: &mut Vec<u32>, commands: &mut Commands) -> bool {
        let at_layer = |layer| TileKey { x, y, layer };
        if (0..MOST_LAYERS).filter_map(|layer| self.tiles.get(&at_layer(layer))).any(|tile| tile.tracing.is_some()) {
            return false;
        }
        let Some(key) = (0..MOST_LAYERS).map(at_layer).find(|key| !self.tiles.contains_key(key)) else { return false };
        let Some(slot) = self.free_slot(level.now, commands) else { return false };
        let tiles = &self.tiles;
        let traced = move |x: i32, y: i32| (0..MOST_LAYERS).filter_map(move |layer| tiles.get(&TileKey { x, y, layer })?.floors.clone());
        let taken: Vec<Arc<Vec<f32>>> = traced(x, y).collect();
        let beside: Vec<((i32, i32), Arc<Vec<f32>>)> = WAYS.iter().flat_map(|&(dx, dy)| traced(x + dx, y + dy).map(move |floors| ((dx, dy), floors))).collect();
        let seen: Vec<Arc<Vec<f32>>> = beside.iter().map(|(_, floors)| floors.clone()).collect();
        let lift = level.origin.y;
        let tracing = level.collision.cloned().map(|collision| AsyncComputeTaskPool::get().spawn(async move { trace_floor(&*collision, key, &seeds, &taken, &beside, lift) }));
        self.tiles.insert(key, Tile { beside: seen, ..Tile::new(slot, first_z, first_z + lift, level.now, tracing) });
        self.links_stale = true;
        cleared.push(slot);
        true
    }

    fn relink(&mut self) {
        let traced = |key: &TileKey| self.tiles.get(key).and_then(|tile| tile.floors.as_deref());
        let mut best: FxHashMap<(TileKey, usize), TileKey> = FxHashMap::default();
        for (&key, tile) in &self.tiles {
            let Some(here) = tile.floors.as_deref() else { continue };
            for k in (0..9).filter(|&k| k != 4) {
                let (dx, dy) = (k as i32 % 3 - 1, k as i32 / 3 - 1);
                let found = (0..MOST_LAYERS)
                    .map(|layer| TileKey { x: key.x + dx, y: key.y + dy, layer })
                    .filter_map(|other| Some((other, border_match(here, traced(&other)?, dx, dy)?)))
                    .max_by(|a, b| a.1.0.cmp(&b.1.0).then(b.1.1.total_cmp(&a.1.1)));
                if let Some((other, _)) = found {
                    best.insert((key, k), other);
                }
            }
        }
        let links: Vec<(TileKey, [i32; 9])> = self
            .tiles
            .iter()
            .map(|(&key, tile)| {
                let around = std::array::from_fn(|k| {
                    if k == 4 {
                        return tile.slot as i32;
                    }
                    let mutual = best.get(&(key, k)).filter(|other| best.get(&(**other, 8 - k)) == Some(&key));
                    mutual.and_then(|other| self.tiles.get(other)).map_or(-1, |other| other.slot as i32)
                });
                (key, around)
            })
            .collect();
        for (key, around) in links {
            if let Some(tile) = self.tiles.get_mut(&key) {
                tile.links = around;
                for (k, &(dx, dy)) in WAYS.iter().enumerate() {
                    if around[((dy + 1) * 3 + dx + 1) as usize] >= 0 {
                        tile.grown &= !(1 << k);
                    }
                }
            }
        }
        self.links_stale = false;
    }

    fn wall_late_borders(&mut self, floor: &impl Floor, landed: &[TileKey], lift: f32, frame: &mut LayerFrame) {
        for &key in landed {
            let Some(tile) = self.tiles.get(&key) else { continue };
            let tiles = &self.tiles;
            let late: Vec<((i32, i32), Arc<Vec<f32>>)> = WAYS
                .iter()
                .flat_map(|&(dx, dy)| (0..MOST_LAYERS).filter_map(move |layer| Some(((dx, dy), tiles.get(&TileKey { x: key.x + dx, y: key.y + dy, layer })?.floors.clone()?))))
                .filter(|(_, there)| !tile.beside.iter().any(|seen| Arc::ptr_eq(seen, there)))
                .collect();
            let Some(tile) = self.tiles.get_mut(&key) else { continue };
            tile.beside = Vec::new();
            let Some(here) = tile.floors.as_deref().filter(|_| !late.is_empty()) else { continue };
            let mut floors = here.clone();
            for (way, there) in &late {
                wall_border(floor, key, &mut floors, *way, there, lift);
            }
            tile.span = floor_span(&floors);
            let floors = Arc::new(floors);
            if let Some((_, uploaded)) = frame.floors.iter_mut().find(|(slot, _)| *slot == tile.slot) {
                *uploaded = floors.clone();
            }
            tile.floors = Some(floors);
        }
    }

    fn spread(&mut self, level: Level, cleared: &mut Vec<u32>, commands: &mut Commands) {
        let reached = std::mem::take(&mut self.reached);
        if reached.is_empty() {
            return;
        }
        let (now, lift) = (level.now, level.origin.y);
        let bits_of = |slot: u32| reached.get(slot as usize).copied().unwrap_or(0);
        let mut planes = Vec::new();
        for (&key, tile) in &mut self.planes {
            let bits = bits_of(tile.slot);
            if bits & WET != 0 {
                tile.wet = now;
            }
            let ways = WAYS.iter().enumerate().filter(|&(k, _)| bits & (1 << k) != 0);
            planes.extend(ways.map(|(_, &(dx, dy))| PlaneKey { u: key.u + dx, v: key.v + dy, ..key }));
        }
        for key in planes {
            self.plane_tile(key, level, cleared, commands);
        }
        let mut wanted = Vec::new();
        for (&key, tile) in &mut self.tiles {
            let bits = bits_of(tile.slot);
            if bits & WET != 0 {
                tile.wet = now;
            }
            let Some(floors) = &tile.floors else { continue };
            for (k, &(dx, dy)) in WAYS.iter().enumerate() {
                let way = ((dy + 1) * 3 + dx + 1) as usize;
                if bits & (1 << k) != 0 && tile.grown & (1 << k) == 0 && tile.links[way] < 0 {
                    wanted.push((key, k, floors.clone()));
                }
            }
        }
        for (from, k, floors) in wanted {
            let (dx, dy) = WAYS[k];
            let column = [from.x + dx, from.y + dy];
            let came = |a: usize, z: f32| Some(texel_middle(from, a) + Vector::new(0.0, 0.0, z - lift));
            let seeds: Vec<Seed> = border(dx, dy).filter_map(|(a, b)| floors.get(a).filter(|&&z| z < WALL).map(|&z| Seed { texel: b, top: z - lift + STEP_UP, reach: REACH, came: came(a, z) })).collect();
            let Some(first_z) = seeds.get(seeds.len() / 2).map(|seed| seed.top - STEP_UP) else { continue };
            if self.new_tile(column, first_z, seeds, level, cleared, commands)
                && let Some(tile) = self.tiles.get_mut(&from)
            {
                tile.grown |= 1 << k;
            }
        }
    }

    fn free_slot(&mut self, now: f32, commands: &mut Commands) -> Option<u32> {
        if self.free.is_empty() && !self.no_room {
            match (idlest(&self.tiles, now), idlest(&self.planes, now)) {
                (Some((key, fed)), plane) if plane.is_none_or(|(_, plane_fed)| fed <= plane_fed) => self.drop_tile(key, commands),
                (_, Some((key, _))) => self.drop_plane(key, commands),
                _ => self.no_room = true,
            }
            self.evictions += usize::from(!self.free.is_empty());
        }
        self.free.pop()
    }

    fn release(&mut self, tile: Tile, commands: &mut Commands) {
        if let Some(decal) = tile.decal {
            commands.entity(decal).despawn();
        }
        self.free.push(tile.slot);
    }

    fn drop_tile(&mut self, key: TileKey, commands: &mut Commands) {
        if let Some(tile) = self.tiles.remove(&key) {
            self.release(tile, commands);
            self.links_stale = true;
        }
    }

    fn drop_plane(&mut self, key: PlaneKey, commands: &mut Commands) {
        if let Some(tile) = self.planes.remove(&key) {
            self.planes_changed = true;
            self.release(tile, commands);
        }
    }

    fn plane_directions(&self) -> PlaneDirections {
        let mut directions = PlaneDirections::default();
        for &key in self.planes.keys() {
            directions.include(key);
        }
        directions
    }

    fn plane_near(&self, at: Vector, normal: Vector, directions: &PlaneDirections) -> PlaneKey {
        let snapped = PlaneKey::at(at, normal);
        if self.planes.is_empty() {
            return snapped;
        }
        let mut best = snapped;
        let mut closest = f32::INFINITY;
        // Keep the original iteration order. Equal distances favor the first plane.
        for turn in -1..=1 {
            for tilt in -1..=1 {
                let (yaw, pitch) = PlaneKey::orientation(snapped.yaw + turn, snapped.pitch + tilt);
                if !directions.contains(yaw, pitch) {
                    continue;
                }
                let (near, distance) = PlaneKey::project(yaw, pitch, at);
                for step in -2..=2 {
                    let key = PlaneKey { offset: near.offset + step, ..near };
                    let off = (distance - key.plane()).abs();
                    if off < closest && off <= PLANE_JOIN && self.planes.contains_key(&key) {
                        if off == 0.0 {
                            return key;
                        }
                        closest = off;
                        best = key;
                    }
                }
            }
        }
        best
    }

    fn plane_tile(&mut self, key: PlaneKey, level: Level, cleared: &mut Vec<u32>, commands: &mut Commands) {
        if self.planes.contains_key(&key) {
            return;
        }
        let Some(slot) = self.free_slot(level.now, commands) else { return };
        let shift = key.shift(level.origin);
        let tracing = level.collision.cloned().map(|collision| AsyncComputeTaskPool::get().spawn(async move { trace_plane(&*collision, key, shift) }));
        self.planes_changed = true;
        self.planes.insert(key, Tile::new(slot, key.plane(), key.plane() + shift, level.now, tracing));
        cleared.push(slot);
    }

    fn feed_plane(&mut self, plane: PlaneKey, feeding: &Feeding, level: Level, by_slot: &mut [Vec<LayerSource>], cleared: &mut Vec<u32>, commands: &mut Commands) {
        let [normal, along, across] = PlaneKey::axes(plane.yaw, plane.pitch);
        let flat = Vector::new(feeding.at.dot(along), feeding.at.dot(across), 0.0);
        let ground = plane.plane() + normal.dot(Vector::new(level.origin.x, level.origin.z, level.origin.y));
        let mut feeding = *feeding;
        if let Feed::Jet(_, way) = &mut feeding.feed {
            *way = Vector::new(way.dot(along), way.dot(across), 0.0);
        }
        for [u, v] in touched(flat, feeding.reach() + ROOM) {
            self.plane_tile(PlaneKey { u, v, ..plane }, level, cleared, commands);
        }
        for [u, v] in touched(flat, feeding.reach()) {
            let key = PlaneKey { u, v, ..plane };
            let Some(tile) = self.planes.get_mut(&key) else { continue };
            tile.last_fed = level.now;
            let local = (flat - Vector::new(u as f32 * TILE, v as f32 * TILE, 0.0)) * (1.0 / TEXEL);
            tile.feed(layer_source(&feeding, local, ground, [0.0; 2]), by_slot);
        }
    }

    fn retire_idle(&mut self, now: f32, kept: f32, commands: &mut Commands) {
        let idle = |tile: &Tile| now - tile.last_fed > kept && now - tile.wet > WET_GRACE && now - tile.burnt > SCORCH_LIFE;
        let idle_tiles: Vec<TileKey> = self.tiles.iter().filter(|(_, tile)| idle(tile)).map(|(&key, _)| key).collect();
        for key in idle_tiles {
            self.drop_tile(key, commands);
        }
        let idle_planes: Vec<PlaneKey> = self.planes.iter().filter(|(_, tile)| idle(tile)).map(|(&key, _)| key).collect();
        for key in idle_planes {
            self.drop_plane(key, commands);
        }
    }

    fn finish_routes(&mut self, routes: &mut [Option<(Vector, Route)>], landed: bool, hits: [usize; 2], frame: &mut LayerFrame) {
        let floors_changed = landed || self.links_stale;
        if floors_changed || self.planes_changed {
            for route in routes.iter_mut() {
                if route.is_some_and(|(_, key)| match key { Route::Floor(_) => floors_changed, Route::Wall(..) => self.planes_changed }) {
                    *route = None;
                }
            }
        }
        self.planes_changed = false;
        frame.route_stats = [hits[0], hits[1], routes.len() - hits[0] - hits[1], self.evictions];
    }

    pub(crate) fn frame(&mut self, feeds: &[Feeding], level: Level, steps: u32, commands: &mut Commands, frame: &mut LayerFrame) {
        let (now, lift) = (level.now, level.origin.y);
        let Some(atlas) = self.atlas.clone() else { return };
        frame.floors.clear();
        frame.cleared.clear();
        self.no_room = false;
        self.evictions = 0;
        let mut hits = [0usize; 2];
        let mut by_slot = std::mem::take(&mut self.by_slot);
        by_slot.iter_mut().for_each(Vec::clear);
        by_slot.resize_with(self.capacity as usize, Vec::new);
        let mut directions = self.plane_directions();
        let mut routes = std::mem::take(&mut self.routes);
        align_routes(&mut routes, feeds);
        for (feeding, route) in feeds.iter().zip(&mut routes) {
            let previous = route.take().filter(|(at, _)| *at == feeding.at).map(|(_, key)| key);
            if let Some(normal) = feeding.face() {
                let plane = match previous {
                    Some(Route::Wall(axis, key)) if !self.planes_changed && axis == normal => { hits[1] += 1; key }
                    _ => self.plane_near(feeding.at, normal, &directions),
                };
                *route = Some((feeding.at, Route::Wall(normal, plane)));
                directions.include(plane);
                self.feed_plane(plane, feeding, level, &mut by_slot, &mut frame.cleared, commands);
                continue;
            }
            // Resolved before neighbours claim slots. A later allocation can evict the chosen floor.
            let centre = column(feeding.at);
            let mut selected = None;
            let mut generation = frame.cleared.len();
            for column in touched(feeding.at, feeding.reach() + ROOM) {
                if column == centre {
                    selected = match previous {
                        Some(Route::Floor(key)) if self.route_lift == lift && !self.links_stale => { hits[0] += 1; Some(key) }
                        _ => self.layer_near(column, feeding.at, lift, FEED_REACH),
                    };
                    *route = selected.map(|key| (feeding.at, Route::Floor(key)));
                    generation = frame.cleared.len();
                }
                if column != centre || selected.is_none() {
                    self.tile(column, feeding.at, level, &mut frame.cleared, commands);
                }
                if feeding.burning
                    && let Some(tile) = self.layer_near(column, feeding.at, lift, BESIDE_REACH).and_then(|key| self.tiles.get_mut(&key))
                {
                    tile.burnt = now;
                }
            }
            for column in touched(feeding.at, feeding.reach()) {
                let cached = selected.filter(|_| column == centre && generation == frame.cleared.len());
                let Some(key) = cached.or_else(|| self.layer_near(column, feeding.at, lift, FEED_REACH)) else { continue };
                let Some(tile) = self.tiles.get_mut(&key) else { continue };
                tile.last_fed = now;
                let local = (feeding.at - key.corner()) * (1.0 / TEXEL);
                tile.feed(layer_source(feeding, local, feeding.at.z + lift, feeding.grade()), &mut by_slot);
            }
        }
        self.spread(level, &mut frame.cleared, commands);
        let kept = frame.film_life * IDLE_LIVES;
        self.retire_idle(now, kept, commands);
        for (&key, tile) in &mut self.planes {
            take_trace(tile, frame, &mut by_slot);
            if tile.decal.is_none() {
                let decal = ClusteredDecal { metallic_roughness_texture: Some(atlas.clone()), tag: LIQUID_DECAL_TAG | WALL_TILE_TAG | tile.slot << 8, ..Default::default() };
                tile.decal = Some(commands.spawn((decal, plane_decal_transform(key, level.origin))).id());
            }
        }
        let landed: Vec<TileKey> = self.tiles.iter_mut().filter_map(|(&key, tile)| take_trace(tile, frame, &mut by_slot).then_some(key)).collect();
        if let Some(collision) = level.collision
            && !landed.is_empty()
        {
            self.wall_late_borders(&**collision, &landed, lift, frame);
        }
        for (&key, tile) in &mut self.tiles {
            let span = tile.span.unwrap_or([tile.first_z + lift - STEP_UP, tile.first_z + lift + STEP_UP]);
            let transform = decal_transform(key, span, level.origin);
            tile.mid = transform.translation.y;
            match tile.decal {
                Some(_) if tile.placed == transform => {}
                Some(decal) => {
                    commands.entity(decal).insert(transform);
                }
                None => {
                    let decal = ClusteredDecal { metallic_roughness_texture: Some(atlas.clone()), tag: LIQUID_DECAL_TAG | tile.slot << 8, ..Default::default() };
                    tile.decal = Some(commands.spawn((decal, transform)).id());
                }
            }
            tile.placed = transform;
        }
        self.finish_routes(&mut routes, !landed.is_empty(), hits, frame);
        self.routes = routes;
        self.route_lift = lift;
        if !landed.is_empty() || self.links_stale {
            self.relink();
        }
        frame.slots.clear();
        frame.slots.resize(self.capacity as usize, LayerSlot::default());
        frame.active.clear();
        frame.sources.clear();
        for tile in self.tiles.values() {
            add_slot(frame, tile, tile.links, &mut by_slot[tile.slot as usize]);
        }
        for (&key, tile) in &self.planes {
            let around = std::array::from_fn(|k| {
                let beside = PlaneKey { u: key.u + k as i32 % 3 - 1, v: key.v + k as i32 / 3 - 1, ..key };
                self.planes.get(&beside).filter(|other| k == 4 || other.floors.is_some()).map_or(-1, |other| other.slot as i32)
            });
            add_slot(frame, tile, around, &mut by_slot[tile.slot as usize]);
            let slot = &mut frame.slots[tile.slot as usize];
            (slot.plane, slot.down) = (1, key.down());
        }
        frame.active.sort_unstable();
        self.by_slot = by_slot;
        (frame.capacity, frame.level, frame.steps, frame.atlas, frame.reach) = (self.capacity, self.level, steps, Some(atlas.id()), self.reach.as_ref().map(Handle::id));
    }

    pub(crate) fn steps(&mut self, seconds: f32, step: f32, most: u32) -> u32 {
        self.spare = (self.spare + seconds).min(step * most as f32);
        let steps = (self.spare / step).floor();
        self.spare -= steps * step;
        steps as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::shaders::shader_const;
    use bevy::ecs::world::{CommandQueue, World};

    struct Flat(f32);

    impl Floor for Flat {
        fn floor_below(&self, from: Vector, _reach: f32) -> Option<f32> {
            (from.x < 100.0).then_some(self.0)
        }

        fn clear(&self, _from: Vector, _to: Vector) -> bool {
            true
        }
    }

    #[test]
    fn fluid_life_follows_the_game_detail() {
        assert_eq!([1, 4, 5, 6, 10, 11].map(|detail| fluid_life(detail, 30.0)), [18.0, 27.0, 30.0, 60.0, 180.0, 3600.0]);
        assert_eq!([-3, 0, 12, 99].map(|detail| fluid_life(detail, 30.0)), [18.0, 18.0, 3600.0, 3600.0]);
        assert_eq!(fluid_life(NORMAL_FLUID_DETAIL, FILM_LIFE), 4.0);
    }

    #[test]
    fn the_shaders_know_the_layout() {
        let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
        let projector = crate::gpu::shaders::DECAL_SHADERS;
        assert_eq!(shader_const(layer, "SIDE"), f64::from(SIDE));
        assert_eq!(shader_const(layer, "APRON"), f64::from(APRON));
        assert_eq!(shader_const(layer, "TEXEL_UU"), f64::from(TEXEL));
        assert_eq!(shader_const(projector, "POOL_SIDE"), f64::from(SIDE));
        assert_eq!(shader_const(projector, "POOL_APRON"), f64::from(APRON));
        assert_eq!(shader_const(projector, "POOL_SLOT_SIDE"), f64::from(SLOT_SIDE));
        assert_eq!(shader_const(projector, "POOL_SLOTS_SIDE"), f64::from(SLOTS_SIDE));
        assert_eq!(shader_const(projector, "POOL_TEXEL_UU"), f64::from(TEXEL));
        assert_eq!(shader_const(projector, "POOL_FILM") as f32, FILM);
        assert_eq!(shader_const(projector, "POOL_PASTE_FILM") as f32, PASTE_FILM);
        assert_eq!(shader_const(layer, "PASTE_FILM") as f32, PASTE_FILM);
        assert_eq!((film_of(FluidType::Puke), film_of(FluidType::Gas)), (PASTE_FILM, FILM));
        assert_eq!(shader_const(layer, "SHAPE_REACH") as f32, SHAPE_REACH);
        assert!(f64::from(SHAPE_REACH) >= 1.0 + shader_const(layer, "SHAPE_LOBE") + shader_const(layer, "SHAPE_BUMP"), "the farthest lobe lies within the reach");
        assert_eq!(shader_const(layer, "WET") as u32, WET);
        assert_eq!(WET, 1 << WAYS.len(), "the side bits lie below the wet bit");
        let (no_floor, height_most, drawn) = (shader_const(layer, "NO_FLOOR"), shader_const(layer, "HEIGHT_MOST"), shader_const(projector, "POOL_NO_FLOOR"));
        assert!(height_most < drawn && no_floor > drawn && no_floor < 65504.0, "a half float tells a missing floor from any height");
    }

    #[test]
    fn mixed_liquids_are_kept_as_their_carrier_with_a_blood_share() {
        let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
        assert_eq!(shader_const(layer, "BLOODY_PUKE_SHARE") as f32, BLOODY_PUKE_SHARE);
        let urine = shader_const(layer, "BLOODY_URINE_SHARE");
        assert!(urine > 0.0 && urine < 1.0);
        let bloody = film_of(FluidType::BloodyPuke);
        assert!((bloody - (FILM + (PASTE_FILM - FILM) * (1.0 - BLOODY_PUKE_SHARE))).abs() < 1e-6 && bloody > FILM && bloody < PASTE_FILM);
        assert_eq!((film_of(FluidType::BloodyUrine), film_of(FluidType::Blood)), (FILM, FILM));
    }

    #[test]
    fn a_held_source_draws_one_blot_in_every_tile_it_spans() {
        let puddle = Feeding { at: Vector::new(250.4, -30.2, 12.0), radius: 20.0, kind: FluidType::Blood, feed: Feed::Hold(FILM), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
        let (here, beside) = (layer_source(&puddle, Vector::new(125.2, 49.0, 0.0), 12.0, [0.0; 2]), layer_source(&puddle, Vector::new(-2.8, 49.0, 0.0), 12.0, [0.0; 2]));
        assert_eq!(here.seed, beside.seed);
        let other = layer_source(&Feeding { at: Vector::new(260.0, -30.0, 12.0), ..puddle }, Vector::ZERO, 12.0, [0.0; 2]);
        assert_ne!(here.seed, other.seed);
        assert_eq!((puddle.reach(), Feeding { feed: Feed::Add(5.0), ..puddle }.reach()), (20.0 * SHAPE_REACH, 20.0));
    }

    #[test]
    fn jet_direction_uses_the_outline_word_without_changing_volume_or_ignition() {
        let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
        assert_eq!(shader_const(layer, "JET") as u32, JET);
        let jet = Feeding {
            at: Vector::ZERO, radius: 4.0, kind: FluidType::Gas, feed: Feed::Jet(0.5, Vector::new(-0.5, 0.75, 0.0)), burning: true, normal: Vector::new(0.0, 0.0, 1.0),
        };
        let source = layer_source(&jet, Vector::ZERO, 0.0, [0.0; 2]);
        assert_eq!((source.adds, source.amount), (ADDS | JET | BURNING, 0.5));
        assert_eq!((source.seed as i16, (source.seed >> 16) as i16), (-16384, 24575));
        assert!(jet.reach() >= 1.55 * jet.radius);
    }

    #[test]
    fn the_shaders_agree_on_the_fire() {
        let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
        let projector = crate::gpu::shaders::DECAL_SHADERS;
        assert_eq!(shader_const(layer, "SCORCH_LIFE") as f32, SCORCH_LIFE);
        assert_eq!((shader_const(layer, "ADDS") as u32, shader_const(layer, "BURNING") as u32), (ADDS, BURNING));
        assert_eq!(shader_const(layer, "FIRE_BASE"), shader_const(projector, "POOL_FIRE_BASE"));
        assert_eq!(shader_const(layer, "LEVELS"), shader_const(projector, "POOL_FIRE_LEVELS"));
        let kinds = [
            ("GAS", FluidType::Gas),
            ("URINE", FluidType::Urine),
            ("BLOOD", FluidType::Blood),
            ("PUKE", FluidType::Puke),
            ("BLOODY_PUKE", FluidType::BloodyPuke),
            ("BLOODY_URINE", FluidType::BloodyUrine),
            ("NAPALM", FluidType::Napalm),
        ];
        for (name, kind) in kinds {
            assert_eq!(shader_const(layer, name), f64::from(kind as u8), "{name}");
        }
        let (kinds, levels, base) = (shader_const(layer, "KINDS"), shader_const(layer, "LEVELS"), shader_const(layer, "FIRE_BASE"));
        assert!(kinds > f64::from(FluidType::Napalm as u8) && levels < 32.0, "kind and scorch fit their places");
        assert!(base + levels * 33.0 < 2048.0, "a half float holds every fire code exactly");
        assert!((levels * 33.0 + 1.0) * kinds <= 16384.0, "the blood share keeps its precision above the fire");
    }

    #[test]
    fn a_floor_is_traced_in_bevy_heights_with_walls_where_none_is() {
        let key = TileKey { x: 0, y: 0, layer: 0 };
        let floors = trace_floor(&Flat(-20.0), key, &[Seed { texel: 0, top: 4.0, reach: REACH, came: None }], &[], &[], 5.0);
        assert_eq!(floors.len(), TEXELS);
        assert_eq!((floors[0], floors[49], floors[SIDE as usize * 90 + 7]), (-15.0, -15.0, -15.0));
        assert_eq!(floors[50], WALL, "texel 50's middle lies at x 101");
        assert_eq!(floor_span(&floors), Some([-15.0, -15.0]));
        assert_eq!(floor_under(key, &floors, Vector::new(3.0, 3.0, 0.0), 5.0), Some(-20.0));
        assert_eq!(floor_under(key, &floors, Vector::new(150.0, 3.0, 0.0), 5.0), None, "a wall");
        assert_eq!(floor_under(key, &floors, Vector::new(-3.0, 3.0, 0.0), 5.0), Some(-20.0), "beyond the tile, its nearest texel");
        assert!(trace_floor(&Flat(-20.0), key, &[], &[], &[], 5.0).iter().all(|&z| z >= WALL), "nothing traced without a seed");
    }

    struct Hill {
        slope: f32,
        step: f32,
    }

    impl Floor for Hill {
        fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
            let z = self.slope * from.x + if from.x > 100.0 { self.step } else { 0.0 };
            (z <= from.z && z >= from.z - reach).then_some(z)
        }

        fn clear(&self, _from: Vector, _to: Vector) -> bool {
            true
        }
    }

    #[test]
    fn a_trace_follows_a_hill_and_a_drop_but_not_a_cliff() {
        let key = TileKey { x: 0, y: 0, layer: 0 };
        let seed = [Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }];
        let hill = trace_floor(&Hill { slope: 0.6, step: 0.0 }, key, &seed, &[], &[], 5.0);
        assert!(hill.iter().all(|&z| z < WALL), "the whole slope is floor");
        assert!((hill[SIDE as usize - 1] - (0.6 * 255.0 + 5.0)).abs() < 1e-3, "153 units up the hill: {}", hill[SIDE as usize - 1]);
        let drop = trace_floor(&Hill { slope: 0.0, step: -60.0 }, key, &seed, &[], &[], 0.0);
        assert_eq!((drop[49], drop[50]), (0.0, -60.0), "a ledge is stepped down");
        let cliff = trace_floor(&Hill { slope: 0.0, step: 40.0 }, key, &seed, &[], &[], 0.0);
        assert_eq!((cliff[49], cliff[50]), (0.0, WALL), "a step taller than a stair stops the trace");
    }

    struct Crate;

    impl Floor for Crate {
        fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
            let z = if (50.0..70.0).contains(&from.x) && from.y < 20.0 { 40.0 } else { 0.0 };
            (z <= from.z && z >= from.z - reach).then_some(z)
        }

        fn clear(&self, _from: Vector, _to: Vector) -> bool {
            true
        }
    }

    #[test]
    fn a_layer_begun_on_a_crate_leaves_the_ground_to_the_layer_below() {
        let key = TileKey { x: 0, y: 0, layer: 0 };
        let ground = Arc::new(trace_floor(&Crate, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[], 5.0));
        assert_eq!((ground[30], ground[0]), (WALL, 5.0), "the crate stands taller than a stair");
        let on_crate = [Seed { texel: 30, top: 40.0 + STEP_UP, reach: REACH, came: None }];
        let top = trace_floor(&Crate, key, &on_crate, &[ground], &[], 5.0);
        assert_eq!((top.iter().filter(|&&z| z < WALL).count(), top[30], top[0]), (100, 45.0, WALL), "the crate's 10 by 10 texels and no more");
        assert!(trace_floor(&Crate, key, &on_crate, &[], &[], 5.0).iter().all(|&z| z < WALL), "alone it steps down onto all the ground");
    }

    struct Room;

    impl Room {
        fn boxed(at: Vector) -> bool {
            (140.0..180.0).contains(&at.x) && (20.0..60.0).contains(&at.y)
        }
    }

    impl Floor for Room {
        fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
            let ground = if from.x > 200.0 { 10.0 } else { 0.0 };
            let z = if Self::boxed(from) && from.z >= 40.0 { 40.0 } else { ground };
            (z <= from.z && z >= from.z - reach).then_some(z)
        }

        fn clear(&self, from: Vector, to: Vector) -> bool {
            let wall = (from.y < 100.0) != (to.y < 100.0) && !(60.0..80.0).contains(&from.x);
            let border = (from.x < 0.0) != (to.x < 0.0);
            let in_box = |at: Vector| Self::boxed(at) && at.z < 40.0;
            !wall && !border && !in_box(from) && !in_box(to)
        }
    }

    #[test]
    fn a_flood_stops_at_thin_walls_and_boxes_but_climbs_a_step() {
        let (key, side) = (TileKey { x: 0, y: 0, layer: 0 }, SIDE as usize);
        let west = Arc::new(vec![5.0; TEXELS]);
        let floors = trace_floor(&Room, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[((-1, 0), west)], 5.0);
        let at = |i: usize, j: usize| floors[j * side + i];
        let crossings: Vec<usize> = (0..side).filter(|&i| at(i, 49) < WALL && at(i, 50) < WALL).collect();
        assert_eq!(crossings, (30..40).collect::<Vec<_>>(), "the wall is crossed only at its gap");
        assert!(at(10, 49) < WALL && at(10, 50) == WALL && at(10, 51) < WALL, "beyond the wall is reached through the gap, with a dry texel along it");
        assert!((70..90).all(|i| (10..30).all(|j| at(i, j) == WALL)), "no floor under the box");
        assert_eq!((at(99, 5), at(100, 5)), (5.0, 15.0), "a 10 unit step is climbed");
        assert!((0..side).all(|j| at(0, j) == WALL) && at(1, 5) == 5.0, "a wall on the border with a traced tile parts this tile's texel");
    }

    fn traced(layer: &mut LiquidLayer, key: TileKey, floors: Vec<f32>) -> u32 {
        let slot = layer.free.pop().expect("a free slot");
        let mut tile = Tile::new(slot, 0.0, 0.0, 0.0, None);
        (tile.span, tile.floors) = (floor_span(&floors), Some(Arc::new(floors)));
        layer.tiles.insert(key, tile);
        slot
    }

    #[test]
    fn tiles_beside_each_other_link_both_ways_where_their_floors_meet() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let mut layer = LiquidLayer::default();
        layer.reset(&mut commands, 8);
        let at = |key: TileKey, z: f32| trace_floor(&Hill { slope: 0.0, step: 0.0 }, key, &[Seed { texel: 0, top: z + STEP_UP, reach: REACH, came: None }], &[], &[], 0.0).iter().map(|&floor| floor + z).collect::<Vec<_>>();
        let (here, east, deck, north_east) = (TileKey { x: 0, y: 0, layer: 0 }, TileKey { x: 1, y: 0, layer: 0 }, TileKey { x: 1, y: 0, layer: 1 }, TileKey { x: 1, y: 1, layer: 0 });
        let here_slot = traced(&mut layer, here, at(here, 0.0));
        let east_slot = traced(&mut layer, east, at(east, 0.0));
        traced(&mut layer, deck, at(deck, 100.0));
        let corner_slot = traced(&mut layer, north_east, at(north_east, 3.0));
        layer.relink();
        assert_eq!((layer.tiles[&here].links[5], layer.tiles[&east].links[3]), (east_slot as i32, here_slot as i32));
        assert_eq!(layer.tiles[&deck].links[3], -1, "a deck 100 units up is not the same floor");
        assert_eq!((layer.tiles[&here].links[8], layer.tiles[&north_east].links[0]), (corner_slot as i32, here_slot as i32));
        assert_eq!(layer.tiles[&here].links[4], here_slot as i32);
        layer.drop_tile(east, &mut commands);
        assert!(layer.links_stale);
        layer.relink();
        assert_eq!(layer.tiles[&here].links[5], -1, "a dropped tile's slot is no longer linked");
    }

    #[test]
    fn liquid_at_an_unjoined_edge_grows_the_tile_beyond_once() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let mut images = Assets::<Image>::default();
        let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
        layer.reset(&mut commands, 8);
        let key = TileKey { x: 0, y: 0, layer: 0 };
        let slot = traced(&mut layer, key, trace_floor(&Hill { slope: 0.0, step: 0.0 }, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[], 0.0));
        let level = Level { collision: None, origin: Vec3::ZERO, now: 5.0 };
        let mut reached = vec![0; 8];
        reached[slot as usize] = 2 | WET;
        layer.reached.clone_from(&reached);
        layer.frame(&[], level, 0, &mut commands, &mut frame);
        assert!(layer.tiles.contains_key(&TileKey { x: 1, y: 0, layer: 0 }), "liquid at the east edge made the east tile");
        assert_eq!((layer.tiles[&key].grown, layer.tiles[&key].wet), (2, 5.0));
        assert!(layer.reached.is_empty(), "a reach word is acted on once");
        layer.reached = reached;
        layer.frame(&[], level, 0, &mut commands, &mut frame);
        assert!(!layer.tiles.contains_key(&TileKey { x: 1, y: 0, layer: 1 }), "a side grows one tile");
        assert_eq!(frame.slots[slot as usize].mid, 0.0);
        let floors = layer.tiles[&key].floors.clone();
        layer.tiles.get_mut(&TileKey { x: 1, y: 0, layer: 0 }).expect("the east tile").floors = floors;
        layer.relink();
        assert_eq!(layer.tiles[&key].grown, 0, "once joined, the side may grow again after the east tile is given up");
    }

    #[test]
    fn a_tile_still_holding_liquid_is_given_up_after_a_dry_one() {
        let (mut wet, dry) = (Tile::new(0, 0.0, 0.0, 0.0, None), Tile::new(1, 0.0, 0.0, 1.0, None));
        wet.wet = 9.0;
        let tiles: FxHashMap<u32, Tile> = [(0, wet), (1, dry)].into_iter().collect();
        assert_eq!(idlest(&tiles, 10.0).map(|(key, _)| key), Some(1));
    }

    #[test]
    fn volume_added_while_a_floor_is_traced_waits_for_it() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let mut images = Assets::<Image>::default();
        let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
        layer.reset(&mut commands, 8);
        let key = TileKey { x: 0, y: 0, layer: 0 };
        let (open, gate) = std::sync::mpsc::channel::<()>();
        let floors = trace_floor(&Hill { slope: 0.0, step: 0.0 }, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[], 0.0);
        let task = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default).spawn(async move {
            gate.recv().ok();
            floors
        });
        let slot = layer.free.pop().expect("a free slot");
        layer.tiles.insert(key, Tile::new(slot, 0.0, 0.0, 0.0, Some(task)));
        let level = Level { collision: None, origin: Vec3::ZERO, now: 0.0 };
        let drop = Feeding { at: Vector::new(128.0, 128.0, 0.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
        let puddle = Feeding { feed: Feed::Hold(FILM), ..drop };
        layer.frame(&[drop, puddle], level, 0, &mut commands, &mut frame);
        assert_eq!((frame.slots[slot as usize].sources, layer.tiles[&key].pending.len()), (0, 1), "the drop waits and the puddle comes again");
        open.send(()).ok();
        while !layer.tiles[&key].tracing.as_ref().is_some_and(Task::is_finished) {
            std::thread::yield_now();
        }
        layer.frame(&[], level, 0, &mut commands, &mut frame);
        assert_eq!((frame.slots[slot as usize].sources, frame.floors.len()), (1, 1), "the drop lands with the floor");
        assert!(layer.tiles[&key].pending.is_empty());
    }

    struct Fence;

    impl Floor for Fence {
        fn floor_below(&self, from: Vector, reach: f32) -> Option<f32> {
            (from.z >= 0.0 && from.z - reach <= 0.0).then_some(0.0)
        }

        fn clear(&self, from: Vector, to: Vector) -> bool {
            (from.x < TILE) == (to.x < TILE)
        }
    }

    #[test]
    fn tiles_traced_at_the_same_time_are_parted_by_a_wall_on_their_border_once_both_land() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let (mut layer, mut frame) = (LiquidLayer::default(), LayerFrame::default());
        layer.reset(&mut commands, 8);
        let (west, east) = (TileKey { x: 0, y: 0, layer: 0 }, TileKey { x: 1, y: 0, layer: 0 });
        for key in [west, east] {
            let floors = trace_floor(&Fence, key, &[Seed { texel: 0, top: STEP_UP, reach: REACH, came: None }], &[], &[], 0.0);
            assert!(floors.iter().all(|&z| z < WALL), "neither trace sees the wall on the border");
            let task = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default).spawn(async move { floors });
            let slot = layer.free.pop().expect("a free slot");
            layer.tiles.insert(key, Tile::new(slot, 0.0, 0.0, 0.0, Some(task)));
        }
        while !layer.tiles.values().all(|tile| tile.tracing.as_ref().is_some_and(Task::is_finished)) {
            std::thread::yield_now();
        }
        let mut by_slot: Vec<Vec<LayerSource>> = vec![Vec::new(); 8];
        let landed: Vec<TileKey> = layer.tiles.iter_mut().filter_map(|(&key, tile)| take_trace(tile, &mut frame, &mut by_slot).then_some(key)).collect();
        layer.wall_late_borders(&Fence, &landed, 0.0, &mut frame);
        let floors = |key: &TileKey| layer.tiles[key].floors.clone().expect("a traced floor");
        let (here, there) = (floors(&west), floors(&east));
        assert!(border(1, 0).all(|(a, b)| here[a] == WALL || there[b] == WALL), "every pair across the wall is parted");
        assert_eq!(here.iter().chain(there.iter()).filter(|&&z| z == WALL).count(), SIDE as usize, "by one dry texel a row");
        for tile in layer.tiles.values() {
            assert!(frame.floors.iter().any(|(slot, uploaded)| *slot == tile.slot && tile.floors.as_ref().is_some_and(|floors| Arc::ptr_eq(floors, uploaded))), "the GPU gets the parted floor");
        }
        layer.relink();
        assert_eq!((layer.tiles[&west].links[5], layer.tiles[&east].links[3]), (-1, -1), "no link across the wall");
    }

    struct Face(Vector);

    impl Surfaces for Face {
        fn hit(&self, from: Vector, to: Vector) -> Option<(Vector, Vector)> {
            (from.x < 100.0 && from.y < 50.0 && to.y >= 50.0).then(|| (from + (to - from) * ((50.0 - from.y) / (to.y - from.y)), self.0))
        }
    }

    struct Slab(Vector, f32);

    impl Surfaces for Slab {
        fn hit(&self, from: Vector, to: Vector) -> Option<(Vector, Vector)> {
            let (a, b) = (from.dot(self.0) - self.1, to.dot(self.0) - self.1);
            (a > 0.0 && b <= 0.0).then(|| (from + (to - from) * (a / (a - b)), self.0))
        }
    }

    #[test]
    fn plane_keys_snap_walls_ceilings_and_overhangs() {
        let wall = PlaneKey::at(Vector::new(10.0, 50.6, 100.0), Vector::new(0.0, -1.0, 0.0));
        assert_eq!(wall, PlaneKey { yaw: 48, pitch: 0, offset: -25, u: 0, v: 0 });
        assert!((wall.across() - Vector::new(0.0, 0.0, 1.0)).size() < 1e-5, "v runs up a wall");
        let ceiling = PlaneKey::at(Vector::new(10.0, 20.0, 300.0), Vector::new(0.3, 0.0, -0.999));
        assert_eq!(ceiling, PlaneKey { yaw: 0, pitch: -9, offset: -150, u: 0, v: 0 });
        let tilt = 40_f32.to_radians();
        let overhang = PlaneKey::at(Vector::new(10.0, 20.0, 30.0), Vector::new(tilt.cos(), 0.0, -tilt.sin()));
        assert_eq!((overhang.yaw, overhang.pitch), (0, -4));
        assert!((overhang.normal() - Vector::new(tilt.cos(), 0.0, -tilt.sin())).size() < 1e-5);
    }

    #[test]
    fn a_plane_decal_projects_along_the_normal_from_its_low_corner() {
        let wall = PlaneKey::at(Vector::new(10.0, 50.6, 100.0), Vector::new(0.0, -1.0, 0.0));
        let corner = wall.corner();
        assert!(corner.x.abs() < 1e-3 && (corner.y - 50.0).abs() < 1e-3 && corner.z.abs() < 1e-3);
        let transform = plane_decal_transform(wall, Vec3::new(1.0, 2.0, 3.0));
        assert!(transform.rotation.mul_vec3(Vec3::Z).abs_diff_eq(Vec3::NEG_Z, 1e-5));
        assert!(transform.transform_point(Vec3::new(-0.5, 0.5, 0.0)).abs_diff_eq(Vec3::new(1.0, 2.0, 53.0), 1e-3), "texel 0 at the low corner, as on a floor");
        let ceiling = PlaneKey::at(Vector::new(10.0, 20.0, 300.0), Vector::new(0.0, 0.0, -1.0));
        let transform = plane_decal_transform(ceiling, Vec3::ZERO);
        assert!(transform.rotation.mul_vec3(Vec3::Z).abs_diff_eq(Vec3::NEG_Y, 1e-5), "a ceiling's decal projects up into it");
        assert!(transform.transform_point(Vec3::new(-0.5, 0.5, 0.0)).abs_diff_eq(Vec3::new(0.0, 300.0, 0.0), 1e-3));
        let projector = crate::gpu::shaders::DECAL_SHADERS;
        assert_eq!(shader_const(projector, "POOL_WALL_REACH_UU") as f32, WALL_FIT);
        assert_eq!(WALL_FIT, 6.0);
        assert_eq!(shader_const(projector, "POOL_FACE_MATCH") as f32, FACE_MATCH);
        assert_eq!(shader_const(projector, "POOL_WALL_TILE") as u32, WALL_TILE_TAG);
        assert_eq!(WALL_TILE_TAG & (LIQUID_DECAL_TAG | 0xff00 | shader_const(projector, "PUKE_SPLAT") as u32), 0);
    }

    #[test]
    fn a_wall_is_traced_on_its_face_and_nothing_else() {
        let key = PlaneKey::at(Vector::new(10.0, 50.0, 100.0), Vector::new(0.0, -1.0, 0.0));
        let faces = trace_plane(&Face(Vector::new(0.0, -1.0, 0.0)), key, 3.0);
        assert_eq!(faces.len(), TEXELS);
        assert_eq!((faces[0], faces[49], faces[SIDE as usize * 7 + 3]), (-47.0, -47.0, -47.0), "one offset over the face");
        assert_eq!(faces[50], WALL, "texel 50's middle lies at x 101");
        assert!(trace_plane(&Face(Vector::new(0.0, 0.0, 1.0)), key, 3.0).iter().all(|&offset| offset >= WALL), "a floor is no wall's face");
    }

    #[test]
    fn a_ceiling_and_an_overhang_are_traced_where_they_were_hit() {
        let at = Vector::new(10.0, 20.0, 30.0);
        let overhang = Vector::new(1.0, 0.0, -1.0) * std::f32::consts::FRAC_1_SQRT_2;
        for normal in [Vector::new(0.0, 0.0, -1.0), overhang] {
            let key = PlaneKey::at(at, normal);
            let faces = trace_plane(&Slab(normal, at.dot(normal)), key, 0.0);
            let local = (key.flat(at) - Vector::new(key.u as f32 * TILE, key.v as f32 * TILE, 0.0)) * (1.0 / TEXEL);
            let texel = local.y.floor() as usize * SIDE as usize + local.x.floor() as usize;
            assert_eq!(faces[texel], key.plane(), "the face under the hit at {normal:?}");
            assert!(trace_plane(&Slab(-normal, -at.dot(normal)), key, 0.0).iter().all(|&offset| offset >= WALL), "a face turned away is not this plane's");
        }
    }

    #[test]
    fn quantized_wall_search_keeps_orientation_and_first_tie() {
        let mut layer = LiquidLayer::default();
        for yaw in -1..=YAWS {
            for pitch in CEILING - 1..=TOP_PITCH + 1 {
                let at = Vector::new(-256.0 + yaw as f32, pitch as f32 * 33.25, 30.0);
                let key = PlaneKey::on(yaw, pitch, at);
                let [u, v] = column(key.flat(at));
                let offset = (at.dot(key.normal()) / PLANE_SNAP).round() as i32;
                assert_eq!((key.u, key.v, key.offset), (u, v, offset));
                let normal = key.normal();
                let snap = PlaneKey::at(at, normal);
                layer.planes.clear();
                assert_eq!(layer.plane_near(at, normal, &layer.plane_directions()), snap);
                let mut expected = snap;
                let mut best = f32::INFINITY;
                for turn in -1..=1 {
                    for tilt in -1..=1 {
                        for step in -2..=2 {
                            let near = PlaneKey::on(snap.yaw + turn, snap.pitch + tilt, at);
                            let candidate = PlaneKey { offset: near.offset + step, ..near };
                            if (candidate.offset + candidate.yaw).rem_euclid(3) != 0 {
                                continue;
                            }
                            layer.planes.insert(candidate, Tile::new(0, 0.0, 0.0, 0.0, None));
                            let off = (at.dot(candidate.normal()) - candidate.plane()).abs();
                            if off <= PLANE_JOIN && off < best {
                                best = off;
                                expected = candidate;
                            }
                        }
                    }
                }
                assert_eq!(layer.plane_near(at, normal, &layer.plane_directions()), expected);
            }
        }
    }

    #[test]
    fn nearby_floor_search_preserves_height_order_and_edge_reach() {
        let mut layer = LiquidLayer::default();
        let base = TileKey { x: -1, y: 1, layer: 0 };
        let at = base.corner() + Vector::new(1.0, 1.0, 0.0);
        for (index, z) in [0.0, 4.0, -4.0, WALL].into_iter().enumerate() {
            let mut tile = Tile::new(index as u32, z, z, 0.0, None);
            if index != 0 {
                tile.span = Some([z; 2]);
                tile.floors = Some(Arc::new(vec![z; (SIDE * SIDE) as usize]));
            }
            layer.tiles.insert(TileKey { layer: index as i32, ..base }, tile);
        }
        let pick = |pos, reach| layer.layer_near([-1, 1], pos, 0.0, reach).map(|key| key.layer);
        assert_eq!(pick(at, 5.0), Some(1));
        assert_eq!(pick(at + Vector::new(0.0, 0.0, -4.0), 10.0), Some(2), "a later traced exact match beats the pending layer and the first traced floor");
        assert_eq!(pick(at, 4.0), Some(0));
        assert_eq!(pick(at + Vector::new(0.0, 0.0, -2.0), 5.0), Some(2));
        assert_eq!(pick(at + Vector::new(-10.0, 0.0, 0.0), 1.0), Some(1));
    }

    #[test]
    #[ignore = "CPU throughput probe, run explicitly with --ignored --nocapture"]
    fn liquid_feed_throughput() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let mut images = Assets::<Image>::default();
        let mut layer = LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..Default::default() };
        let mut frame = LayerFrame::default();
        let level = Level { collision: None, origin: Vec3::ZERO, now: 1.0 };
        for wall in [false, true] {
            layer.reset(&mut commands, 128);
            let feeds: Vec<_> = (0..4096).map(|i| {
                let x = (i * 13 % 599) as f32 - 300.0;
                let y = (i * 71 % 613) as f32 - 300.0;
                let (at, normal) = if wall {
                    (Vector::new(x, 21.0, y), Vector::new(0.0, -1.0, 0.0))
                } else {
                    (Vector::new(x, y, 0.0), Vector::new(0.0, 0.0, 1.0))
                };
                Feeding { at, radius: 5.0, kind: FluidType::Blood, feed: Feed::Hold(0.3), burning: false, normal }
            }).collect();
            layer.frame(&feeds, level, 1, &mut commands, &mut frame);
            for tile in layer.tiles.values_mut() {
                tile.span = Some([0.0; 2]);
                tile.floors = Some(Arc::new(vec![0.0; (SIDE * SIDE) as usize]));
            }
            let mut samples = [0; 51];
            for sample in &mut samples {
                let start = std::time::Instant::now();
                layer.frame(std::hint::black_box(&feeds), level, 1, &mut commands, &mut frame);
                *sample = start.elapsed().as_micros();
            }
            samples.sort_unstable();
            eprintln!("wall={wall} sources={} median={} us p95={} us", frame.sources.len(), samples[25], samples[48]);
        }
    }

    #[test]
    fn a_floor_feed_makes_floor_tiles_and_others_plane_tiles() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let mut images = Assets::<Image>::default();
        let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
        layer.reset(&mut commands, 16);
        let level = Level { collision: None, origin: Vec3::ZERO, now: 0.0 };
        let drop = Feeding { at: Vector::new(10.0, 10.0, 0.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
        layer.frame(&[drop], level, 0, &mut commands, &mut frame);
        assert!(layer.tiles.contains_key(&TileKey { x: 0, y: 0, layer: 0 }) && layer.planes.is_empty());
        let floors = layer.tiles.len();
        let splat = Feeding { at: Vector::new(10.0, 50.6, 100.0), normal: Vector::new(0.0, -1.0, 0.0), ..drop };
        let adjacent = Feeding { at: Vector::new(10.0, 51.2, 100.0), ..splat };
        layer.frame(&[splat, adjacent], level, 0, &mut commands, &mut frame);
        let key = PlaneKey { yaw: 48, pitch: 0, offset: -25, u: 0, v: 0 };
        assert_eq!((layer.tiles.len(), layer.planes.contains_key(&key)), (floors, true));
        assert_eq!(frame.slots[layer.planes[&key].slot as usize].sources, 2, "the second hit finds the wall created earlier this frame");
        let planes = layer.planes.len();
        layer.frame(&[adjacent], level, 0, &mut commands, &mut frame);
        assert_eq!(frame.slots[layer.planes[&key].slot as usize].sources, 1);
        assert_eq!(layer.planes.len(), planes, "a hit a step off the plane joins its tiles");
        assert!(matches!(layer.routes[0], Some((_, Route::Wall(_, _)))));
        let changed = Feeding { feed: Feed::Hold(0.7), radius: 4.0, ..adjacent };
        layer.frame(&[changed], level, 1, &mut commands, &mut frame);
        assert_eq!(frame.route_stats, [0, 1, 0, 0]);
        let cached = frame.sources.clone();
        layer.frame(&[splat, changed], level, 1, &mut commands, &mut frame);
        assert_eq!(frame.route_stats, [0, 1, 1, 0], "the existing wall feed shifted right");
        layer.frame(&[changed], level, 1, &mut commands, &mut frame);
        assert_eq!(frame.route_stats, [0, 1, 0, 0], "the surviving wall feed shifted left");
        assert_eq!(frame.sources, cached);
        layer.routes.clear();
        layer.frame(&[changed], level, 1, &mut commands, &mut frame);
        assert_eq!(frame.sources, cached);
        let ceiling = Feeding { at: Vector::new(10.0, 20.0, 300.0), normal: Vector::new(0.0, 0.0, -1.0), ..drop };
        layer.frame(&[ceiling], level, 0, &mut commands, &mut frame);
        assert!(layer.planes.contains_key(&PlaneKey { yaw: 0, pitch: -9, offset: -150, u: 0, v: 0 }));
        assert_eq!(layer.tiles.len(), floors, "a ceiling is no floor");
    }

    #[test]
    fn a_source_carries_the_height_and_slope_of_the_ground_it_lies_on() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let mut images = Assets::<Image>::default();
        let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
        layer.reset(&mut commands, 16);
        let level = Level { collision: None, origin: Vec3::new(1.0, 2.0, 3.0), now: 0.0 };
        let drop = Feeding { at: Vector::new(10.0, 10.0, 6.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
        layer.frame(&[drop], level, 0, &mut commands, &mut frame);
        assert_eq!((frame.sources.len(), frame.sources[0].z, frame.sources[0].grade_x, frame.sources[0].grade_y), (1, 8.0, 0.0, 0.0), "flat ground at the floors' height");
        let tilt = 30_f32.to_radians();
        layer.frame(&[Feeding { normal: Vector::new(tilt.sin(), 0.0, tilt.cos()), ..drop }], level, 0, &mut commands, &mut frame);
        let slope = frame.sources[0];
        assert!((slope.grade_x + tilt.tan() * TEXEL).abs() < 1e-5 && slope.grade_y == 0.0, "the ground falls along x: {slope:?}");
        layer.frame(&[Feeding { at: Vector::new(10.0, 50.6, 100.0), normal: Vector::new(0.0, -1.0, 0.0), ..drop }], level, 0, &mut commands, &mut frame);
        let wall = frame.sources[0];
        assert!((wall.z + 53.0).abs() < 1e-4 && (wall.grade_x, wall.grade_y) == (0.0, 0.0), "a plane tile's plane, shifted like its floors: {wall:?}");
    }

    #[test]
    fn floor_sources_are_rebuilt_across_tile_edges_without_accumulating() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let mut images = Assets::<Image>::default();
        let mut layer = LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..Default::default() };
        let mut frame = LayerFrame::default();
        layer.reset(&mut commands, 8);
        let level = Level { collision: None, origin: Vec3::ZERO, now: 1.0 };
        let edge = Feeding { at: Vector::new(-1.0, 128.0, 0.0), radius: 5.0, kind: FluidType::Blood, feed: Feed::Hold(0.3), burning: true, normal: Vector::new(0.0, 0.0, 1.0) };
        layer.frame(&[edge], level, 1, &mut commands, &mut frame);
        assert_eq!(layer.tiles.len(), 2);
        for tile in layer.tiles.values_mut() {
            tile.span = Some([0.0; 2]);
            tile.floors = Some(Arc::new(vec![0.0; (SIDE * SIDE) as usize]));
        }
        for count in [2, 1, 0] {
            layer.frame(&[edge, edge][..count], level, 1, &mut commands, &mut frame);
            assert_eq!(frame.sources.len(), count * 2);
            for tile in layer.tiles.values() {
                assert_eq!(frame.slots[tile.slot as usize].sources as usize, count);
            }
        }
    }

    #[test]
    fn a_full_layer_gives_a_slot_again_once_a_tile_idles() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let mut images = Assets::<Image>::default();
        let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
        layer.reset(&mut commands, 1);
        let at = |now: f32| Level { collision: None, origin: Vec3::ZERO, now };
        let near = Feeding { at: Vector::new(128.0, 128.0, 0.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
        let far = Feeding { at: Vector::new(128.0 + 10.0 * TILE, 128.0, 0.0), ..near };
        let (near_key, far_key) = (TileKey { x: 0, y: 0, layer: 0 }, TileKey { x: 10, y: 0, layer: 0 });
        layer.frame(&[near], at(0.0), 0, &mut commands, &mut frame);
        layer.frame(&[far, near, far], at(0.5), 0, &mut commands, &mut frame);
        assert!(layer.no_room && layer.tiles.contains_key(&near_key) && !layer.tiles.contains_key(&far_key));
        layer.frame(&[far], at(2.0), 0, &mut commands, &mut frame);
        assert_eq!(frame.route_stats[3], 1);
        assert!(!layer.no_room && layer.tiles.contains_key(&far_key) && !layer.tiles.contains_key(&near_key));
    }

    #[test]
    fn a_disc_touches_the_tiles_it_overlaps() {
        assert_eq!(touched(Vector::new(10.0, 10.0, 0.0), 5.0).count(), 1);
        let columns: Vec<[i32; 2]> = touched(Vector::new(2.0, 250.0, 0.0), 20.0).collect();
        assert_eq!(columns.len(), 4);
        assert!(columns.contains(&[-1, 1]));
    }

    #[test]
    fn steps_follow_the_clock_and_stop_at_the_most() {
        let mut layer = LiquidLayer::default();
        assert_eq!(layer.steps(0.01, 0.02, 4), 0);
        assert_eq!(layer.steps(0.015, 0.02, 4), 1);
        assert_eq!(layer.steps(1.0, 0.02, 4), 4);
        assert_eq!(layer.steps(0.0, 0.02, 4), 0, "a long frame's steps are not owed later");
        assert_eq!((capacity(0), capacity(6), capacity(10)), (4, 40, 64));
    }

    #[test]
    fn the_shader_knows_the_reach_layout() {
        let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
        let names = ["EMIT_FROM", "MOST_EMITS", "LOAD_FROM", "MOST_CARRIERS", "LOAD_WORDS", "TAG_AT"];
        assert_eq!(names.map(|name| shader_const(layer, name) as u32), [EMIT_FROM, MOST_EMITS, LOAD_FROM, MOST_CARRIERS, LOAD_WORDS, TAG_AT]);
        assert_eq!(shader_const(layer, "LOAD_SCALE") as f32, LOAD_SCALE);
    }

    #[test]
    fn a_readback_splits_into_reach_words_probes_and_emit_records() {
        let mut layer = LiquidLayer::default();
        let mut words = vec![0; REACH_WORDS as usize];
        words[3] = WET;
        words[(MOST_SLOTS + PROBE_WORDS) as usize] = 7;
        let ring = (EMIT_FROM + 1) as usize;
        words[EMIT_FROM as usize] = 2;
        words[ring..ring + 9].copy_from_slice(&[5, 130, 1, 2, 6, 131, 3, 4, 99]);
        words[TAG_AT as usize] = 1;
        layer.take_readback(&words);
        assert_eq!((layer.reached.len(), layer.reached[3]), (MOST_SLOTS as usize, WET));
        assert_eq!(layer.probed, vec![(1, [7, 0, 0, 0])]);
        assert_eq!(layer.emitted, vec![[5, 130, 1, 2], [6, 131, 3, 4]], "only the counted records");
        layer.emitted.clear();
        words[EMIT_FROM as usize] = 1000;
        words[TAG_AT as usize] = 2;
        layer.take_readback(&words);
        assert_eq!(layer.emitted.len(), MOST_EMITS as usize, "a counter past the ring reads the whole ring");
    }

    #[test]
    fn a_readback_takes_the_loads_once_per_tag() {
        let mut layer = LiquidLayer::default();
        let mut words = vec![0; REACH_WORDS as usize];
        let blood = 3.5_f32.to_bits();
        let load = |slot: u32| (LOAD_FROM + slot * LOAD_WORDS) as usize;
        words[load(2)..load(2) + 2].copy_from_slice(&[512, blood]);
        words[load(MOST_CARRIERS - 1)..load(MOST_CARRIERS)].copy_from_slice(&[64, blood]);
        words[load(5) + 1] = blood;
        words[TAG_AT as usize] = 7;
        layer.take_readback(&words);
        assert_eq!(layer.taken, vec![(2, 2.0, 3.5), (MOST_CARRIERS - 1, 0.25, 3.5)], "a slot that took nothing is left out");
        layer.taken.clear();
        words[3] = WET;
        words[(MOST_SLOTS + PROBE_WORDS) as usize] = 7;
        layer.take_readback(&words);
        assert!(layer.taken.is_empty() && layer.probed.is_empty() && layer.reached.iter().all(|&word| word == 0), "a readback with the tag already taken is dropped whole");
        words[TAG_AT as usize] = 8;
        layer.take_readback(&words);
        assert_eq!((layer.taken.len(), layer.reached[3], layer.probed.len()), (2, WET, 1));
    }

    #[test]
    fn plane_slots_carry_their_pull_and_traced_plane_tiles_are_handed_out() {
        let world = World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let mut images = Assets::<Image>::default();
        let (mut layer, mut frame) = (LiquidLayer { atlas: Some(new_liquid_atlas(&mut images)), ..LiquidLayer::default() }, LayerFrame::default());
        layer.reset(&mut commands, 32);
        let level = Level { collision: None, origin: Vec3::new(1.0, 2.0, 3.0), now: 0.0 };
        let drop = Feeding { at: Vector::new(10.0, 10.0, 0.0), radius: 3.0, kind: FluidType::Blood, feed: Feed::Add(5.0), burning: false, normal: Vector::new(0.0, 0.0, 1.0) };
        let tilted = Vector::new(0.0, -(PITCH_STEP * 2.0).cos(), (PITCH_STEP * 2.0).sin());
        let hits = [drop, Feeding { at: Vector::new(10.0, 50.6, 100.0), normal: Vector::new(0.0, -1.0, 0.0), ..drop }, Feeding { at: Vector::new(10.0, 20.0, 300.0), normal: Vector::new(0.0, 0.0, -1.0), ..drop }, Feeding { at: Vector::new(500.0, 50.0, 100.0), normal: tilted, ..drop }];
        layer.frame(&hits, level, 0, &mut commands, &mut frame);
        assert!(layer.tiles.values().all(|tile| (frame.slots[tile.slot as usize].plane, frame.slots[tile.slot as usize].down) == (0, 0.0)));
        let pulls: Vec<(i32, u32, f32)> = layer.planes.iter().map(|(key, tile)| (key.pitch, frame.slots[tile.slot as usize].plane, frame.slots[tile.slot as usize].down)).collect();
        for pitch in [0, -9, 2] {
            let want = if pitch == CEILING { 0.0 } else { (pitch as f32 * PITCH_STEP).cos() };
            assert!(pulls.iter().any(|&(at, plane, down)| at == pitch && plane == 1 && (down - want).abs() < 1e-5), "pitch {pitch}: {pulls:?}");
        }
        assert_eq!(layer.plane_tiles(level.origin).count(), 0, "no tile is handed out before its trace lands");
        let (&key, tile) = layer.planes.iter_mut().find(|(key, _)| key.pitch == 0).expect("a wall tile");
        tile.floors = Some(Arc::new(Vec::new()));
        let slot = tile.slot;
        let tiles: Vec<PlaneTile> = layer.plane_tiles(level.origin).collect();
        assert_eq!(tiles, vec![PlaneTile { corner: key.corner(), along: key.along(), across: key.across(), normal: key.normal(), shift: key.shift(level.origin), slot }]);
        assert!(tiles[0].across.z > 0.99, "texel y runs up a wall");
    }
}
