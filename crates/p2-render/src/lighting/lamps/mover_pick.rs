use std::ops::Range;

use bevy::asset::{AssetEvent, AssetId, Assets};
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::camera::visibility::{InheritedVisibility, RenderLayers, Visibility};
use bevy::camera::{Camera, Projection};
use bevy::image::Image;
use bevy::ecs::prelude::{Added, Changed, ChildOf, Children, DetectChanges, DetectChangesMut, Entity, Local, MessageReader, Or, Query, Ref, RemovedComponents, Res, ResMut, With, Without};
use p2_host::trace_sink;
use bevy::math::{Mat4, Vec2, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::time::Time;
use bevy::transform::components::{GlobalTransform, Transform};
use rustc_hash::FxHashMap;

use super::cells::Buckets;
use super::faces::{DETAIL_UNIT, FINEST_TEXEL, FaceBook};
use super::movers::{Drawn, MOST_MOVER_TILES, MoverCaster, MoverTile, MoverTiles, SectionCasts, TILE_MARGIN, WIDEST_TILE};
use super::direction_cells::{CellScratch, direction_cells};
use super::{DetailSquares, Lamp, LampAtlas, MOVER_FADE_SECONDS, Placed, lamp_falloff, lamp_quality, scene_eye};
use crate::world::components::{ActorModel, BaseModel, FollowActor, FollowBone, MOVER_LAYER, RESTING_PROP_LAYER, SceneView, StaticActor};
use p2_host::frame_times::FrameTimes;
use p2_host::settings::{ModernLevel, Settings};
use std::time::Instant;
use p2_math::Bounds;
use crate::world::level_collision::{LevelCollision, StaticCollision};
use crate::modern::StillProp;
use crate::world::view::{ChildSight, ShownScene};
use crate::world::world_pass::WorldSeenZones;

const MOVER_REACH: f32 = 4096.0;
const MOST_MOVERS: usize = 256;
const WALL_CHECKED: usize = 3;
const WALL_SLOTS: usize = 4;
const RECHECK_UNITS: f32 = 16.0;
const RECHECK_SECONDS: f32 = 0.25;
const LAMP_CLEARANCE: f32 = 16.0;
const SWITCH_FACTOR: f32 = 1.5;
const SWITCH_SECONDS: f32 = 0.3;
const TAKE_EXTRA: f32 = 0.25;
const KEEP_EXTRA: f32 = 0.15;
const MOST_EXTRAS: usize = 2;
const GROW_SECONDS: f32 = 0.25;
const SHRINK_SECONDS: f32 = 2.0;
const SIGHT_HOLD_SECONDS: f32 = 0.5;
const SHADOW_MOVERS: &str = "lamp shadow movers";
const SHADOW_TILES: &str = "lamp shadow tiles";
const SHADOW_CASTERS: &str = "lamp shadow casters";
const SHADOW_GRID_NAMES: &str = "lamp shadow grid names";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lit {
    lamp: u32,
    at: Vec3,
    range: f32,
    strength: f32,
    spot: Option<(Vec3, f32)>,
    score: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Square {
    corner: (u16, u16),
    level: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fading {
    In,
    Out,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct LevelHold {
    level: usize,
    growing: f32,
    shrinking: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Primary {
    lamp: Option<u32>,
    rival: Option<(u32, f32)>,
}

#[derive(Clone, Copy)]
struct WallCheck {
    lamp: u32,
    lamp_at: Vec3,
    from: Vec3,
    at: f32,
    clear: bool,
}

struct HeldTile {
    lamp: u32,
    lamp_at: Vec3,
    lamp_radius: f32,
    axis: Vec3,
    tan_half: f32,
    near: f32,
    hold: LevelHold,
    square: Option<Square>,
    fade: f32,
    fading: Fading,
    last: Option<(Square, Vec3, f32)>,
}

struct ShadowReach {
    within: (Vec3, Vec3),
    lamps: Vec<u32>,
    lamps_made: u32,
    min: Vec3,
    max: Vec3,
    zones: Vec<u8>,
}

struct Sight<'a> {
    frustum: Option<Frustum>,
    seen_zones: [u32; 8],
    level: Option<(&'a StaticCollision, Vec3)>,
}

impl<'a> Sight<'a> {
    fn new(eye: Option<(&Transform, &Projection)>, child_sight: Option<&ChildSight>, seen: Option<&WorldSeenZones>, level: Option<(&'a StaticCollision, Vec3)>) -> Self {
        let showing_child_scene = child_sight.is_some_and(|sight| !sight.0.is_empty());
        let frustum = eye.filter(|_| !showing_child_scene).map(|(transform, projection)| projection.compute_frustum(&GlobalTransform::from(*transform)));
        Self { frustum, seen_zones: seen.map_or(WorldSeenZones::default().0, |seen| seen.0), level }
    }

    fn sees(&self, reach: &ShadowReach) -> bool {
        let framed = self.frustum.as_ref().is_none_or(|frustum| frustum.intersects_obb_identity(&Aabb::from_min_max(reach.min, reach.max)));
        let zoned = reach.zones.is_empty() || reach.zones.iter().any(|&zone| self.seen_zones[usize::from(zone >> 5)] & (1 << (zone & 31)) != 0);
        framed && zoned
    }
}

fn shadow_box(min: Vec3, max: Vec3, lamps: impl Iterator<Item = (Vec3, f32)>) -> (Vec3, Vec3) {
    let corners: [Vec3; 8] = std::array::from_fn(|i| Vec3::new([min.x, max.x][i & 1], [min.y, max.y][(i >> 1) & 1], [min.z, max.z][i >> 2]));
    let (middle, radius) = ((min + max) * 0.5, (max - min).length() * 0.5);
    let (mut low, mut high) = (min, max);
    for (at, range) in lamps {
        let distance = middle.distance(at);
        if distance <= radius {
            (low, high) = (low.min(at - range), high.max(at + range));
            continue;
        }
        let bulge = range * (1.0 - (1.0 - (radius / distance).powi(2)).sqrt());
        for corner in corners {
            let away = corner - at;
            let length = away.length();
            if length < range {
                let end = at + away * (range / length);
                (low, high) = (low.min(end - bulge), high.max(end + bulge));
            }
        }
    }
    (low, high)
}

fn count_shadows(movers: usize, held: &MoverTiles, cell_names: usize) {
    trace_sink::counter(SHADOW_MOVERS, movers as f64);
    trace_sink::counter(SHADOW_TILES, held.tiles.len() as f64);
    trace_sink::counter(SHADOW_CASTERS, held.casters.len() as f64);
    trace_sink::counter(SHADOW_GRID_NAMES, cell_names as f64);
}

fn reach_zones(level: &StaticCollision, origin: Vec3, min: Vec3, max: Vec3) -> Vec<u8> {
    let [a, b] = [min, max].map(|at| p2_bevy_assets::scene_to_unreal(at, origin));
    let low = p2_math::Vector { x: a.x.min(b.x), y: a.y.min(b.y), z: a.z.min(b.z) };
    let high = p2_math::Vector { x: a.x.max(b.x), y: a.y.max(b.y), z: a.z.max(b.z) };
    p2_collision::box_zones(&level.model, low, high)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Pick {
    #[default]
    Away,
    Unseen,
    Near,
}

#[derive(Default)]
struct MoverState {
    primary: Primary,
    extras: [Option<u32>; MOST_EXTRAS],
    walls: [Option<WallCheck>; WALL_SLOTS],
    tiles: Vec<HeldTile>,
    pick: Pick,
    last_pick: Pick,
    unseen: f32,
    reach: Option<ShadowReach>,
    resting: bool,
    eye_distance: f32,
    scored: Vec<(u32, Lit)>,
    scored_for: Option<([u32; 3], u32)>,
}

struct MoverBox {
    bounds: Bounds,
    resting: bool,
}

impl MoverBox {
    fn sphere(&self) -> (Vec3, f32) {
        let [min, max] = [self.bounds.min, self.bounds.max].map(|v| Vec3::from_array(v.into()));
        ((min + max) * 0.5, (max - min).length() * 0.5)
    }
}

const LAMP_COLUMN: f32 = 512.0;
const LAMP_COLUMNS_MOST: f32 = 256.0;

#[derive(Default)]
struct LampGrid {
    low: Vec2,
    side: f32,
    across: usize,
    down: usize,
    columns: Buckets<u32>,
}

impl LampGrid {
    fn column(&self, at: f32, low: f32, count: usize) -> usize {
        ((at - low) / self.side).floor().clamp(0.0, count.saturating_sub(1) as f32) as usize
    }

    fn reach(&self, lamp: &Lit) -> (Range<usize>, Range<usize>) {
        let reach = lamp_reach(lamp);
        let xs = self.column(lamp.at.x - reach, self.low.x, self.across)..self.column(lamp.at.x + reach, self.low.x, self.across) + 1;
        let zs = self.column(lamp.at.z - reach, self.low.y, self.down)..self.column(lamp.at.z + reach, self.low.y, self.down) + 1;
        (xs, zs)
    }

    fn build(&mut self, lamps: &[Lit]) {
        let (low, high) = lamps.iter().fold((Vec2::MAX, Vec2::MIN), |(low, high), lamp| {
            let (at, reach) = (Vec2::new(lamp.at.x, lamp.at.z), Vec2::splat(lamp_reach(lamp)));
            (low.min(at - reach), high.max(at + reach))
        });
        self.low = low;
        let size = (high - low).max(Vec2::ZERO);
        self.side = LAMP_COLUMN.max(size.max_element() / LAMP_COLUMNS_MOST);
        (self.across, self.down) = ((size.x / self.side) as usize + 1, (size.y / self.side) as usize + 1);
        let mut columns = std::mem::take(&mut self.columns);
        let grid = &*self;
        let pairs = lamps.iter().enumerate().flat_map(|(index, lamp)| {
            let (xs, zs) = grid.reach(lamp);
            zs.flat_map(move |z| xs.clone().map(move |x| ((z * grid.across + x) as u32, index as u32)))
        });
        columns.fill(self.across * self.down, pairs);
        self.columns = columns;
    }

    fn near(&self, middle: Vec3) -> &[u32] {
        let column = self.column(middle.z, self.low.y, self.down) * self.across + self.column(middle.x, self.low.x, self.across);
        self.columns.of(column)
    }
}

#[derive(Default)]
pub(super) struct PickState {
    made: u32,
    movers: FxHashMap<Entity, MoverState>,
    bounds: FxHashMap<Entity, MoverBox>,
    near: Vec<(f32, Entity)>,
    mapped: bool,
    root_of: FxHashMap<Entity, Entity>,
    members: FxHashMap<Entity, Vec<Entity>>,
    recheck: Vec<Entity>,
    dirty: Vec<Entity>,
    numbered: Vec<(Entity, u32)>,
    lamps: Vec<Lit>,
    lamp_entities: Vec<Entity>,
    shown: Vec<bool>,
    lamps_made: u32,
    lamp_grid: LampGrid,
    scored: Vec<Lit>,
    order: Vec<(f32, Entity)>,
    numbers: FxHashMap<Entity, u32>,
    tile_cells: CellScratch,
    skins: Skins,
}

#[derive(Default)]
struct BuiltSkin {
    joints: Vec<Entity>,
    matrices: Vec<Mat4>,
    placed: Range<u32>,
}

#[derive(Default)]
struct Skins {
    last: FxHashMap<(Entity, AssetId<SkinnedMeshInverseBindposes>), BuiltSkin>,
    now: FxHashMap<(Entity, AssetId<SkinnedMeshInverseBindposes>), BuiltSkin>,
}

fn lamp_score(lamp: &Lit, middle: Vec3) -> f32 {
    lamp.strength * lamp_falloff(lamp.at, lamp.range, lamp.spot, middle)
}

fn by_score(a: &Lit, b: &Lit) -> std::cmp::Ordering {
    b.score.total_cmp(&a.score).then(a.lamp.cmp(&b.lamp))
}

fn lamp_reach(lamp: &Lit) -> f32 {
    lamp.range.abs() * 1.001 + 1.0
}

fn tile_key(tile: &MoverTile) -> (u32, u32, u32, u32, u32, Drawn, [u32; 10]) {
    let MoverTile { mover, lamp, lamp_at, lamp_radius, axis, tan_half, near, x, y, size, fade, drawn } = *tile;
    (mover, lamp, x, y, size, drawn, [lamp_at.x, lamp_at.y, lamp_at.z, lamp_radius, axis.x, axis.y, axis.z, tan_half, near, fade].map(f32::to_bits))
}

fn caster_key(caster: &MoverCaster) -> (AssetId<Mesh>, [u32; 16], Option<Range<u32>>, u32, Option<(AssetId<Image>, u32)>) {
    let MoverCaster { mesh, world_from_mesh, joints, mover, cut } = caster;
    (*mesh, world_from_mesh.to_cols_array().map(f32::to_bits), joints.clone(), *mover, cut.map(|(image, cutoff)| (image, cutoff.to_bits())))
}

fn take_if_new<T>(held: &mut Vec<T>, next: &mut Vec<T>, same: impl Fn(&T, &T) -> bool) -> bool {
    if held.len() == next.len() && held.iter().zip(next.iter()).all(|(a, b)| same(a, b)) {
        return false;
    }
    std::mem::swap(held, next);
    true
}

fn tile_view(lamp_at: Vec3, middle: Vec3, radius: f32) -> (Vec3, f32, f32) {
    let to_mover = middle - lamp_at;
    let distance = to_mover.length();
    let tan_half = (TILE_MARGIN * radius / (distance * distance - radius * radius).max(1.0).sqrt()).min(WIDEST_TILE);
    (to_mover.normalize_or(Vec3::NEG_Y), tan_half, distance)
}

fn tile_level(tan_half: f32, distance: f32, texel: f32, finest: usize) -> usize {
    let texels = 2.0 * tan_half * distance / texel;
    (texels / DETAIL_UNIT as f32).log2().round().clamp(0.0, finest as f32) as usize
}

fn hold_level(hold: LevelHold, wanted: usize, dt: f32) -> LevelHold {
    let (growing, shrinking) = match wanted.cmp(&hold.level) {
        std::cmp::Ordering::Greater => (hold.growing + dt, 0.0),
        std::cmp::Ordering::Less => (0.0, hold.shrinking + dt),
        std::cmp::Ordering::Equal => (0.0, 0.0),
    };
    if growing >= GROW_SECONDS || shrinking >= SHRINK_SECONDS {
        LevelHold { level: wanted, ..LevelHold::default() }
    } else {
        LevelHold { level: hold.level, growing, shrinking }
    }
}

fn hold_primary(held: Primary, best: Option<(u32, f32)>, held_score: f32, dt: f32) -> Primary {
    let Some((best, best_score)) = best.filter(|&(_, score)| score > 0.0) else { return Primary::default() };
    match held.lamp {
        Some(lamp) if lamp != best && best_score >= SWITCH_FACTOR * held_score => {
            let time = match held.rival {
                Some((rival, time)) if rival == best => time + dt,
                _ => dt,
            };
            if time >= SWITCH_SECONDS { Primary { lamp: Some(best), rival: None } } else { Primary { lamp: Some(lamp), rival: Some((best, time)) } }
        }
        Some(lamp) => Primary { lamp: Some(lamp), rival: None },
        None => Primary { lamp: Some(best), rival: None },
    }
}

fn pick_extras(held: [Option<u32>; MOST_EXTRAS], scores: impl Iterator<Item = (u32, f32)> + Clone, (primary, primary_score): (u32, f32), most: usize) -> [Option<u32>; MOST_EXTRAS] {
    let was_held = |lamp: u32| held.contains(&Some(lamp));
    let others = scores.filter(move |&(lamp, score)| lamp != primary && score > 0.0);
    let kept = others.clone().filter(|&(lamp, score)| was_held(lamp) && score >= KEEP_EXTRA * primary_score);
    let taken = others.filter(|&(lamp, score)| !was_held(lamp) && score >= TAKE_EXTRA * primary_score);
    let mut picked = [None; MOST_EXTRAS];
    for (slot, (lamp, _)) in picked.iter_mut().take(most).zip(kept.chain(taken)) {
        *slot = Some(lamp);
    }
    picked
}

fn faded(fade: f32, fading: Fading, dt: f32) -> f32 {
    let step = dt / MOVER_FADE_SECONDS;
    match fading {
        Fading::In => (fade + step).min(1.0),
        Fading::Out => (fade - step).max(0.0),
    }
}

fn fresh(check: &WallCheck, lamp_at: Vec3, middle: Vec3, now: f32) -> bool {
    (check.from == middle && check.lamp_at == lamp_at) || (check.from.distance_squared(middle) < RECHECK_UNITS * RECHECK_UNITS && now - check.at < RECHECK_SECONDS)
}

fn world_min_max(aabb: &Aabb, placed: &GlobalTransform) -> (Vec3, Vec3) {
    let affine = placed.affine();
    let middle = affine.transform_point3a(aabb.center);
    let axes = affine.matrix3;
    let reach = axes.x_axis.abs() * aabb.half_extents.x + axes.y_axis.abs() * aabb.half_extents.y + axes.z_axis.abs() * aabb.half_extents.z;
    (Vec3::from(middle - reach), Vec3::from(middle + reach))
}

fn lamp_reaches(level: &StaticCollision, origin: Vec3, lamp_at: Vec3, middle: Vec3) -> bool {
    let model = &level.model;
    let from = p2_bevy_assets::scene_to_unreal(middle, origin);
    if p2_collision::point_leaf(model, from).is_none() {
        return true;
    }
    let to_lamp = p2_bevy_assets::scene_to_unreal(lamp_at, origin) - from;
    let distance = to_lamp.dot(to_lamp).sqrt();
    if distance <= LAMP_CLEARANCE {
        return true;
    }
    level.light_passes(from, from + to_lamp * (1.0 - LAMP_CLEARANCE / distance))
}

fn resize(book: &mut FaceBook, held: Option<Square>, level: usize) -> Option<Square> {
    match held {
        Some(square) if square.level == level => Some(square),
        Some(square) if square.level < level => match book.take_square(level) {
            Some(corner) => {
                book.give_square(square.corner, square.level);
                Some(Square { corner, level })
            }
            None => Some(square),
        },
        held => {
            if let Some(square) = held {
                book.give_square(square.corner, square.level);
            }
            (0..=level).rev().find_map(|level| Some(Square { corner: book.take_square(level)?, level }))
        }
    }
}

fn skin_joints(
    skin: &SkinnedMesh,
    bindposes: &Assets<SkinnedMeshInverseBindposes>,
    joints: &Query<Ref<GlobalTransform>>,
    skins: &mut Skins,
    into: &mut Vec<Mat4>,
) -> Option<Range<u32>> {
    let skeleton = (*skin.joints.first()?, skin.inverse_bindposes.id());
    if let Some(built) = skins.now.get(&skeleton) {
        return Some(built.placed.clone());
    }
    let last = skins.last.remove(&skeleton);
    let still = last.as_ref().is_some_and(|built| {
        built.joints == skin.joints && skin.joints.iter().all(|&joint| joints.get(joint).is_ok_and(|placed| !placed.is_changed()))
    });
    let mut built = last.unwrap_or_default();
    if !still {
        let inverse = bindposes.get(&skin.inverse_bindposes)?;
        built.matrices.clear();
        for (&joint, bind) in skin.joints.iter().zip(inverse.iter()) {
            built.matrices.push(joints.get(joint).ok()?.to_matrix() * *bind);
        }
        built.joints.clone_from(&skin.joints);
    }
    let start = into.len() as u32;
    into.extend_from_slice(&built.matrices);
    built.placed = start..into.len() as u32;
    let placed = built.placed.clone();
    skins.now.insert(skeleton, built);
    Some(placed)
}

impl MoverState {
    fn in_sight(&mut self, bounds: &MoverBox, lamps_made: u32, sight: &Sight, dt: f32) -> bool {
        let [low, high] = [bounds.bounds.min, bounds.bounds.max].map(|v| Vec3::from_array(v.into()));
        let lamps = self.scored.iter().map(|(_, lit)| lit.lamp);
        let fresh = self.reach.as_ref().is_some_and(|reach| {
            reach.lamps_made == lamps_made && reach.within.0.cmple(low).all() && high.cmple(reach.within.1).all() && reach.lamps.iter().copied().eq(lamps.clone())
        });
        if !fresh {
            let within = (low - RECHECK_UNITS, high + RECHECK_UNITS);
            let (min, max) = shadow_box(within.0, within.1, self.scored.iter().map(|(_, lit)| (lit.at, lit.range)));
            let zones = sight.level.map(|(level, origin)| reach_zones(level, origin, min, max)).unwrap_or_default();
            self.reach = Some(ShadowReach { within, lamps: lamps.collect(), lamps_made, min, max, zones });
        }
        let seen = self.reach.as_ref().is_some_and(|reach| sight.sees(reach));
        self.unseen = if seen { 0.0 } else { self.unseen + dt };
        self.unseen < SIGHT_HOLD_SECONDS
    }

    fn lamp_clear(&mut self, lamp: &Lit, middle: Vec3, now: f32, level: Option<(&StaticCollision, Vec3)>) -> bool {
        let age = |check: &Option<WallCheck>| check.map_or(f32::MIN, |check| check.at);
        let slot = self.walls.iter().position(|check| check.is_some_and(|check| check.lamp == lamp.lamp))
            .unwrap_or_else(|| (0..WALL_SLOTS).min_by(|&a, &b| age(&self.walls[a]).total_cmp(&age(&self.walls[b]))).unwrap_or(0));
        if let Some(check) = self.walls[slot].filter(|check| check.lamp == lamp.lamp && fresh(check, lamp.at, middle, now)) {
            return check.clear;
        }
        let clear = level.is_none_or(|(level, origin)| lamp_reaches(level, origin, lamp.at, middle));
        self.walls[slot] = Some(WallCheck { lamp: lamp.lamp, lamp_at: lamp.at, from: middle, at: now, clear });
        clear
    }
}

impl PickState {
    fn recast(&mut self, cast_box: impl Fn(Entity) -> Option<(Entity, Vec3, Vec3, bool)>) {
        for &entity in &self.recheck {
            let root = cast_box(entity).map(|(root, ..)| root);
            let held = self.root_of.get(&entity).copied();
            if held != root {
                if let Some(held) = held {
                    if let Some(members) = self.members.get_mut(&held) {
                        members.retain(|&member| member != entity);
                    }
                    self.dirty.push(held);
                }
                match root {
                    Some(root) => {
                        self.root_of.insert(entity, root);
                        self.members.entry(root).or_default().push(entity);
                    }
                    None => {
                        self.root_of.remove(&entity);
                    }
                }
            }
            self.dirty.extend(root);
        }
        self.recheck.clear();
        self.dirty.sort_unstable();
        self.dirty.dedup();
        for root in self.dirty.drain(..) {
            let merged = self.members.get(&root).into_iter().flatten().filter_map(|&member| cast_box(member))
                .map(|(_, min, max, resting)| (min, max, resting))
                .reduce(|(min, max, resting), (more_min, more_max, more_resting)| (min.min(more_min), max.max(more_max), resting & more_resting));
            match merged {
                Some((min, max, resting)) => {
                    self.bounds.insert(root, MoverBox { bounds: Bounds { min: min.to_array().into(), max: max.to_array().into() }, resting });
                }
                None => {
                    self.bounds.remove(&root);
                    for member in self.members.remove(&root).into_iter().flatten() {
                        if self.root_of.get(&member) == Some(&root) {
                            self.root_of.remove(&member);
                        }
                    }
                }
            }
        }
    }

    fn choose_lamps(&mut self, eye: Vec3, now: f32, dt: f32, sight: &Sight, most_extras: usize) {
        self.near.clear();
        self.near.extend(self.bounds.iter().map(|(&root, bounds)| (bounds.sphere().0.distance(eye), root)).filter(|&(distance, _)| distance <= MOVER_REACH));
        self.near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));

        for mover in self.movers.values_mut() {
            mover.last_pick = std::mem::take(&mut mover.pick);
        }
        let mut kept = 0;
        for &(_, root) in &self.near {
            if kept == MOST_MOVERS {
                break;
            }
            let Some(bounds) = self.bounds.get(&root) else { continue };
            let middle = bounds.sphere().0;
            let mover = self.movers.entry(root).or_default();
            mover.pick = Pick::Unseen;
            let scored_for = Some((middle.to_array().map(f32::to_bits), self.lamps_made));
            if mover.scored_for != scored_for {
                mover.scored_for = scored_for;
                mover.scored.clear();
                mover.scored.extend(self.lamp_grid.near(middle).iter().filter_map(|&index| {
                    let lamp = self.lamps.get(index as usize)?;
                    let score = lamp_score(lamp, middle);
                    (score > 0.0).then_some((index, Lit { score, ..*lamp }))
                }));
                mover.scored.sort_unstable_by(|(_, a), (_, b)| by_score(a, b));
            }
            if !mover.in_sight(bounds, self.lamps_made, sight, dt) {
                continue;
            }
            let back = mover.last_pick == Pick::Unseen;
            mover.pick = Pick::Near;
            kept += 1;
            self.scored.clear();
            self.scored.extend(mover.scored.iter().filter(|(index, _)| self.shown.get(*index as usize).is_some_and(|&shown| shown)).map(|&(_, lit)| lit));
            let mut walled = false;
            for lamp in self.scored.iter_mut().take(WALL_CHECKED) {
                if !mover.lamp_clear(lamp, middle, now, sight.level) {
                    lamp.score = 0.0;
                    walled = true;
                }
            }
            if walled {
                self.scored.sort_unstable_by(by_score);
            }
            let score_of = |lamp: Option<u32>| lamp.and_then(|lamp| self.scored.iter().find(|lit| lit.lamp == lamp)).map_or(0.0, |lit| lit.score);
            mover.primary = hold_primary(mover.primary, self.scored.first().map(|lit| (lit.lamp, lit.score)), score_of(mover.primary.lamp), dt);
            mover.extras = match mover.primary.lamp {
                Some(primary) => pick_extras(mover.extras, self.scored.iter().map(|lit| (lit.lamp, lit.score)), (primary, score_of(Some(primary))), most_extras),
                None => [None; MOST_EXTRAS],
            };
            let wanted = [mover.primary.lamp, mover.extras[0], mover.extras[1]];
            for tile in &mut mover.tiles {
                tile.fading = if wanted.contains(&Some(tile.lamp)) { Fading::In } else { Fading::Out };
            }
            for lamp in wanted.into_iter().flatten() {
                if mover.tiles.iter().any(|tile| tile.lamp == lamp) {
                    continue;
                }
                let Some(lit) = self.scored.iter().find(|lit| lit.lamp == lamp) else { continue };
                let fade = if back { 1.0 } else { 0.0 };
                mover.tiles.push(HeldTile { lamp, lamp_at: lit.at, lamp_radius: lit.range, axis: Vec3::NEG_Y, tan_half: 0.0, near: 0.0, hold: LevelHold::default(), square: None, fade, fading: Fading::In, last: None });
            }
        }
    }

    fn place_tiles(&mut self, book: &mut FaceBook, eye: Vec3, spread: f32, finest: usize, dt: f32) -> bool {
        let mut squares_changed = false;
        for (root, mover) in &mut self.movers {
            let Some(bounds) = self.bounds.get(root) else {
                for square in mover.tiles.iter().filter_map(|tile| tile.square) {
                    book.give_square(square.corner, square.level);
                    squares_changed = true;
                }
                mover.tiles.clear();
                continue;
            };
            if mover.pick != Pick::Near {
                (mover.primary, mover.extras) = (Primary::default(), [None; MOST_EXTRAS]);
                let fade_from = if mover.pick == Pick::Unseen { 0.0 } else { 1.0 };
                mover.tiles.iter_mut().for_each(|tile| (tile.fading, tile.fade) = (Fading::Out, tile.fade.min(fade_from)));
            }
            let (middle, radius) = bounds.sphere();
            mover.resting = bounds.resting;
            mover.eye_distance = (middle.distance(eye) - radius).max(0.0);
            let texel = FINEST_TEXEL.max(spread * mover.eye_distance);
            for tile in &mut mover.tiles {
                let (axis, tan_half, distance) = tile_view(tile.lamp_at, middle, radius);
                (tile.axis, tile.tan_half, tile.near) = (axis, tan_half, (distance - radius).max(0.0));
                if tile.fading == Fading::In {
                    let wanted = tile_level(tile.tan_half, distance, texel, finest);
                    tile.hold = if tile.square.is_some() { hold_level(tile.hold, wanted, dt) } else { LevelHold { level: wanted, ..LevelHold::default() } };
                    let square = resize(book, tile.square, tile.hold.level);
                    squares_changed |= square != tile.square;
                    tile.square = square;
                }
                if tile.square.is_some() {
                    tile.fade = faded(tile.fade, tile.fading, dt);
                }
            }
            mover.tiles.retain(|tile| {
                let ended = tile.fading == Fading::Out && (tile.square.is_none() || tile.fade <= 0.0);
                if ended && let Some(square) = tile.square {
                    book.give_square(square.corner, square.level);
                    squares_changed = true;
                }
                !ended
            });
        }
        self.movers.retain(|_, mover| mover.pick != Pick::Away || !mover.tiles.is_empty());
        squares_changed
    }

    fn fill_tiles(&mut self, out: &mut MoverTiles) {
        self.order.clear();
        self.order.extend(self.movers.iter().filter(|(_, mover)| !mover.tiles.is_empty()).map(|(&root, mover)| (mover.eye_distance, root)));
        self.order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        out.tiles.clear();
        out.casters.clear();
        out.joints.clear();
        self.numbers.clear();
        for &(_, root) in &self.order {
            let Some(mover) = self.movers.get_mut(&root) else { continue };
            let number = self.numbers.len() as u32;
            for tile in &mut mover.tiles {
                let Some(square) = tile.square.filter(|_| out.tiles.len() < MOST_MOVER_TILES) else {
                    tile.last = None;
                    continue;
                };
                let drawn_with = (square, tile.axis, tile.tan_half);
                let drawn = if mover.resting && tile.last == Some(drawn_with) { Drawn::Kept } else { Drawn::Again };
                tile.last = Some(drawn_with);
                let (x, y) = (u32::from(square.corner.0) * DETAIL_UNIT, u32::from(square.corner.1) * DETAIL_UNIT);
                let size = DETAIL_UNIT << square.level;
                out.tiles.push(MoverTile { mover: number, lamp: tile.lamp, lamp_at: tile.lamp_at, lamp_radius: tile.lamp_radius, axis: tile.axis, tan_half: tile.tan_half, near: tile.near, x, y, size, fade: tile.fade, drawn });
                self.numbers.entry(root).or_insert(number);
            }
        }
        out.tiles.sort_unstable_by_key(|tile| (tile.lamp, tile.mover));
    }

    fn number_members(&mut self) {
        self.numbered.clear();
        for (root, &number) in &self.numbers {
            self.numbered.extend(self.members.get(root).into_iter().flatten().map(|&member| (member, number)));
        }
        self.numbered.sort_unstable_by_key(|&(entity, _)| entity);
    }
}

fn empty(out: &mut ResMut<MoverTiles>, cells: &mut CellScratch) {
    if !out.tiles.is_empty() || !out.casters.is_empty() || !out.joints.is_empty() {
        out.tiles.clear();
        out.casters.clear();
        out.joints.clear();
        out.tile_cells.rows.clear();
        out.tile_cells.ranges.clear();
        *cells = CellScratch::default();
    }
}

/// Runs after `pick_faces`: a mover's tile may take a square from a face, which asks again at its next pick.
#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn pick_mover_tiles(
    (time, mut times, seen_zones, child_sight): (Res<Time>, Option<ResMut<FrameTimes>>, Option<Res<WorldSeenZones>>, Option<Res<ChildSight>>),
    settings: Res<Settings>,
    mut state: Local<PickState>,
    mut squares: ResMut<DetailSquares>,
    mut atlas: ResMut<LampAtlas>,
    mut out: ResMut<MoverTiles>,
    mut next: Local<MoverTiles>,
    level: Option<Res<LevelCollision>>,
    shown: Option<Res<ShownScene>>,
    bindposes: Res<Assets<SkinnedMeshInverseBindposes>>,
    cameras: Query<(&Transform, &Projection, &Camera), With<SceneView>>,
    (lamps, changed_lamps, mut gone_lamps): (
        Query<(Entity, &Transform, &Placed, &InheritedVisibility), With<Lamp>>,
        Query<(), (With<Lamp>, Or<(Changed<Transform>, Changed<Placed>)>)>,
        RemovedComponents<Lamp>,
    ),
    meshes: Query<
        (Entity, Option<&ChildOf>, &Mesh3d, &Aabb, &GlobalTransform, &RenderLayers, Option<&Visibility>, Option<&StillProp>, Option<&SkinnedMesh>, Option<&BaseModel>),
        (Or<(With<FollowActor>, With<FollowBone>)>, Without<StaticActor>),
    >,
    (joints, section_casts): (Query<Ref<GlobalTransform>>, SectionCasts),
    mut bindpose_events: MessageReader<AssetEvent<SkinnedMeshInverseBindposes>>,
    (models, changed_meshes, new_models, children, mut gone): (
        Query<(), With<ActorModel>>,
        Query<
            Entity,
            (
                Or<(With<FollowActor>, With<FollowBone>)>,
                Without<StaticActor>,
                Or<(
                    Changed<GlobalTransform>,
                    Changed<Aabb>,
                    Changed<RenderLayers>,
                    Changed<Visibility>,
                    Changed<StillProp>,
                    Changed<BaseModel>,
                    Changed<ChildOf>,
                    Added<Mesh3d>,
                    Added<FollowActor>,
                    Added<FollowBone>,
                )>,
            ),
        >,
        Query<Entity, Added<ActorModel>>,
        Query<&Children>,
        (
            RemovedComponents<FollowActor>,
            RemovedComponents<FollowBone>,
            RemovedComponents<Mesh3d>,
            RemovedComponents<Aabb>,
            RemovedComponents<GlobalTransform>,
            RemovedComponents<RenderLayers>,
            RemovedComponents<Visibility>,
            RemovedComponents<StillProp>,
            RemovedComponents<BaseModel>,
            RemovedComponents<ChildOf>,
            RemovedComponents<ActorModel>,
        ),
    ),
) {
    let mover_of = |entity: Entity, child: Option<&ChildOf>, base: Option<&BaseModel>| {
        let own = child.map(ChildOf::parent).filter(|&parent| models.contains(parent));
        base.and_then(|base| base.0).or(own).unwrap_or(entity)
    };
    let mut phase = Instant::now();
    let mut timed = |name: &'static str| {
        if let Some(times) = times.as_deref_mut() {
            times.add(name, phase);
        }
        phase = Instant::now();
    };
    let state = &mut *state;
    // Before any early return, since the change ticks and the removals are only seen at this run.
    if gone_lamps.read().count() > 0 || !changed_lamps.is_empty() {
        state.lamps.clear();
        state.lamp_entities.clear();
        for (entity, at, placed, _) in &lamps {
            state.lamp_entities.push(entity);
            state.lamps.push(Lit { lamp: placed.number, at: at.translation, range: placed.range, strength: placed.strength, spot: placed.spot, score: 0.0 });
        }
        state.lamp_grid.build(&state.lamps);
        state.lamps_made = state.lamps_made.wrapping_add(1);
    }
    state.shown.clear();
    state.shown.extend(state.lamp_entities.iter().map(|&entity| lamps.get(entity).is_ok_and(|(.., seen)| seen.get())));
    std::mem::swap(&mut state.skins.last, &mut state.skins.now);
    state.skins.now.clear();
    if bindpose_events.read().count() > 0 {
        state.skins.last.clear();
    }
    if state.made != squares.made || squares.book.is_none() {
        state.made = squares.made;
        state.movers.clear();
        state.mapped = false;
    }
    let casting = RenderLayers::from_layers(&[MOVER_LAYER, RESTING_PROP_LAYER]);
    let resting_layer = RenderLayers::layer(RESTING_PROP_LAYER);
    let casts = |layers: &RenderLayers, seen: Option<&Visibility>| layers.intersects(&casting) && seen != Some(&Visibility::Hidden);
    let cast_box = |entity: Entity| {
        let (_, child, _, aabb, placed, layers, seen, still, _, base) = meshes.get(entity).ok()?;
        if !casts(layers, seen) {
            return None;
        }
        let (min, max) = world_min_max(aabb, placed);
        Some((mover_of(entity, child, base), min, max, still.is_some_and(|still| still.0) || layers.intersects(&resting_layer)))
    };
    {
        let (actor, bone, mesh, aabb, placed, layers, seen, still, base, child, lost_models) = &mut gone;
        state.recheck.extend(changed_meshes.iter());
        state.recheck.extend(actor.read().chain(bone.read()).chain(mesh.read()).chain(aabb.read()).chain(placed.read()));
        state.recheck.extend(layers.read().chain(seen.read()).chain(still.read()).chain(base.read()).chain(child.read()));
        for model in new_models.iter().chain(lost_models.read()) {
            state.recheck.extend(children.get(model).into_iter().flat_map(|kids| kids.iter().copied()));
        }
    }
    if !state.mapped && squares.book.is_some() {
        state.mapped = true;
        state.root_of.clear();
        state.members.clear();
        state.bounds.clear();
        state.dirty.clear();
        state.recheck.clear();
        state.recheck.extend(meshes.iter().map(|(entity, ..)| entity));
    }
    if state.mapped {
        state.recast(cast_box);
    } else {
        state.recheck.clear();
    }
    timed("mover tiles: boxes");
    let Some(book) = squares.book.as_mut() else { return empty(&mut out, &mut state.tile_cells) };
    let shadow_level = settings.modern_level(ModernLevel::LampShadows);
    let Some(eye) = scene_eye(&cameras, lamp_quality(shadow_level).texel_pixels) else { return empty(&mut out, &mut state.tile_cells) };
    let (now, dt) = (time.elapsed_secs(), time.delta_secs());
    let most_extras = match shadow_level {
        0..=2 => 0,
        3 => 1,
        _ => MOST_EXTRAS,
    };
    let finest = usize::min(if shadow_level >= 4 { 3 } else { 2 }, book.top_level());
    let walls = level.as_deref().and_then(|level| level.0.as_deref()).zip(shown.as_deref().map(|shown| shown.origin));
    let sight = Sight::new(cameras.iter().next().map(|(transform, projection, _)| (transform, projection)), child_sight.as_deref(), seen_zones.as_deref(), walls);

    state.choose_lamps(eye.at, now, dt, &sight, most_extras);
    timed("mover tiles: lamps");
    if state.place_tiles(book, eye.at, eye.texel_spread, finest, dt) {
        let slots = book.slots();
        if atlas.faces != slots {
            atlas.faces = slots;
        }
    }
    let next = &mut *next;
    state.fill_tiles(next);
    timed("mover tiles: tiles");
    let cells_changed = direction_cells(&next.tiles, &mut out.bypass_change_detection().tile_cells, &mut state.tile_cells);
    timed("mover tiles: grid");
    state.number_members();
    for &(entity, mover) in &state.numbered {
        let Ok((_, _, mesh, _, placed, .., skinned, _)) = meshes.get(entity) else { continue };
        let Some(cut) = section_casts.of(entity) else { continue };
        let posed = match skinned {
            Some(skin) => match skin_joints(skin, &bindposes, &joints, &mut state.skins, &mut next.joints) {
                Some(range) => Some(range),
                None => continue,
            },
            None => None,
        };
        next.casters.push(MoverCaster { mesh: mesh.0.id(), world_from_mesh: placed.to_matrix(), joints: posed, mover, cut });
    }
    let held = out.bypass_change_detection();
    let changed = [
        cells_changed,
        take_if_new(&mut held.tiles, &mut next.tiles, |a, b| tile_key(a) == tile_key(b)),
        take_if_new(&mut held.casters, &mut next.casters, |a, b| caster_key(a) == caster_key(b)),
        take_if_new(&mut held.joints, &mut next.joints, |a, b| a.to_cols_array().map(f32::to_bits) == b.to_cols_array().map(f32::to_bits)),
    ];
    count_shadows(state.numbers.len(), held, state.tile_cells.names);
    if changed.into_iter().any(|changed| changed) {
        out.set_changed();
    }
    timed("mover tiles: casters");
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::{Quat, Vec3A};

    #[test]
    fn the_sections_of_one_model_share_its_joints() {
        use bevy::ecs::{system::RunSystemOnce, world::World};
        let mut world = World::new();
        let joints = vec![world.spawn(GlobalTransform::from_xyz(1.0, 0.0, 0.0)).id(), world.spawn(GlobalTransform::IDENTITY).id()];
        let mut bindposes = Assets::<SkinnedMeshInverseBindposes>::default();
        let skin = SkinnedMesh { inverse_bindposes: bindposes.add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY; 2])), joints };
        world.insert_resource(bindposes);
        let built = world.run_system_once(move |bindposes: Res<Assets<SkinnedMeshInverseBindposes>>, joints: Query<Ref<GlobalTransform>>| {
            let (mut skins, mut into) = (Skins::default(), Vec::new());
            let sections = [(); 2].map(|()| skin_joints(&skin, &bindposes, &joints, &mut skins, &mut into));
            (sections, into)
        });
        let ([body, legs], matrices) = built.expect("system runs");
        assert_eq!((body, legs), (Some(0..2), Some(0..2)));
        assert_eq!(matrices, [Mat4::from_translation(Vec3::X), Mat4::IDENTITY]);
    }

    fn lamp(at: Vec3, spot: Option<(Vec3, f32)>) -> Lit {
        Lit { lamp: 0, at, range: 1000.0, strength: 2.0, spot, score: 0.0 }
    }

    #[test]
    fn the_lamp_grid_hands_each_point_every_lamp_that_reaches_it_in_the_lamps_order() {
        let mut seed = 7_u32;
        let mut unit = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let lamps: Vec<Lit> = (0..200)
            .map(|number| Lit { lamp: number, at: Vec3::new(unit() * 9000.0 - 4500.0, unit() * 400.0, unit() * 9000.0 - 4500.0), range: 100.0 + unit() * 1500.0, strength: 1.0, spot: None, score: 0.0 })
            .collect();
        let points: Vec<Vec3> = (0..300).map(|_| Vec3::new(unit() * 16384.0 - 8192.0, unit() * 400.0, unit() * 16384.0 - 8192.0)).collect();
        let mut grid = LampGrid::default();
        grid.build(&lamps);
        for &point in &points {
            let near = grid.near(point);
            assert!(near.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(near.len() < lamps.len() / 2, "{} of {}", near.len(), lamps.len());
            for (index, _) in lamps.iter().enumerate().filter(|(_, lamp)| lamp_score(lamp, point) > 0.0) {
                assert!(near.contains(&(index as u32)), "lamp {index} reaches {point} but is not listed");
            }
        }
        let fewer = &lamps[..lamps.len() / 3];
        let mut new_grid = LampGrid::default();
        new_grid.build(fewer);
        grid.build(fewer);
        for &point in &points {
            assert_eq!(grid.near(point), new_grid.near(point), "{point}");
        }
    }

    #[test]
    fn a_lamp_scores_its_strength_at_its_middle_and_nothing_at_its_range() {
        let lit = lamp(Vec3::ZERO, None);
        assert!((lamp_score(&lit, Vec3::ZERO) - 2.0).abs() < 1e-5);
        assert!((lamp_score(&lit, Vec3::new(500.0, 0.0, 0.0)) - 1.0).abs() < 1e-5);
        assert_eq!(lamp_score(&lit, Vec3::new(1000.0, 0.0, 0.0)), 0.0);
    }

    #[test]
    fn a_spot_scores_nothing_outside_its_cone_and_most_along_its_axis() {
        let lit = lamp(Vec3::ZERO, Some((Vec3::NEG_Y, 0.8)));
        assert_eq!(lamp_score(&lit, Vec3::new(100.0, 0.0, 0.0)), 0.0);
        let along = lamp_score(&lit, Vec3::new(0.0, -100.0, 0.0));
        let aside = lamp_score(&lit, Vec3::new(30.0, -100.0, 0.0));
        assert!(along > aside && aside > 0.0, "{along} {aside}");
    }

    #[test]
    fn a_mover_scores_its_lamps_again_only_when_it_moves_or_the_lamps_change() {
        let brute = |lamps: &[Lit], middle: Vec3| {
            let mut scored: Vec<Lit> = lamps.iter().filter_map(|lamp| {
                let score = lamp_score(lamp, middle);
                (score > 0.0).then_some(Lit { score, ..*lamp })
            }).collect();
            scored.sort_unstable_by(by_score);
            scored
        };
        let lamps = (0..6).map(|number| Lit { lamp: number, at: Vec3::new(number as f32 * 300.0, 100.0, 0.0), range: 900.0, strength: 1.0, spot: None, score: 0.0 }).collect();
        let mut state = PickState { lamps, shown: vec![true; 6], ..PickState::default() };
        state.lamp_grid.build(&state.lamps);
        let (still, moving) = (Entity::from_raw_u32(1).unwrap(), Entity::from_raw_u32(2).unwrap());
        let place = |state: &mut PickState, mover: Entity, at: Vec3| {
            state.bounds.insert(mover, MoverBox { bounds: Bounds { min: (at - Vec3::splat(20.0)).to_array().into(), max: (at + Vec3::splat(20.0)).to_array().into() }, resting: false });
        };
        place(&mut state, still, Vec3::new(100.0, 0.0, 0.0));
        place(&mut state, moving, Vec3::new(1200.0, 0.0, 0.0));
        let all = Sight { frustum: None, seen_zones: WorldSeenZones::default().0, level: None };
        state.choose_lamps(Vec3::ZERO, 0.0, 0.016, &all, MOST_EXTRAS);
        let made = |state: &PickState, mover: Entity| state.movers[&mover].scored_for;
        let still_made = made(&state, still);
        place(&mut state, moving, Vec3::new(400.0, 0.0, 0.0));
        state.choose_lamps(Vec3::ZERO, 0.016, 0.016, &all, MOST_EXTRAS);
        assert_eq!(made(&state, still), still_made);
        let held = |state: &PickState, mover: Entity| state.movers[&mover].scored.iter().map(|&(_, lit)| lit).collect::<Vec<Lit>>();
        assert_eq!(held(&state, moving), brute(&state.lamps, Vec3::new(400.0, 0.0, 0.0)));
        state.lamps.truncate(2);
        state.lamp_grid.build(&state.lamps);
        state.lamps_made += 1;
        state.choose_lamps(Vec3::ZERO, 0.032, 0.016, &all, MOST_EXTRAS);
        assert_ne!(made(&state, still), still_made);
        for (mover, middle) in [(still, Vec3::new(100.0, 0.0, 0.0)), (moving, Vec3::new(400.0, 0.0, 0.0))] {
            assert_eq!(held(&state, mover), brute(&state.lamps, middle));
        }
    }

    #[test]
    fn a_mover_box_kept_across_frames_matches_one_made_from_scratch() {
        let id = |number| Entity::from_raw_u32(number).unwrap();
        let (one, two) = (id(100), id(101));
        let all: Vec<Entity> = (1..=8).map(id).collect();
        let boxed = |root, at: f32, resting| (root, Vec3::splat(at), Vec3::splat(at + 10.0), resting);
        let mut meshes: FxHashMap<Entity, (Entity, Vec3, Vec3, bool)> = [(id(1), boxed(one, 1.0, true)), (id(2), boxed(one, 5.0, true)), (id(3), boxed(two, -40.0, false)), (id(4), boxed(two, 30.0, true))].into_iter().collect();
        let scratch = |meshes: &FxHashMap<Entity, (Entity, Vec3, Vec3, bool)>| {
            let mut fresh = PickState::default();
            fresh.recheck.extend(&all);
            fresh.recast(|entity| meshes.get(&entity).copied());
            fresh.bounds
        };
        let same = |kept: &FxHashMap<Entity, MoverBox>, fresh: &FxHashMap<Entity, MoverBox>| {
            kept.len() == fresh.len() && kept.iter().all(|(root, a)| fresh.get(root).is_some_and(|b| (a.bounds, a.resting) == (b.bounds, b.resting)))
        };
        let mut state = PickState::default();
        state.recheck.extend(&all);
        state.recast(|entity| meshes.get(&entity).copied());
        assert!(same(&state.bounds, &scratch(&meshes)));
        let steps = [
            (id(1), Some(boxed(one, -90.0, false))),
            (id(3), Some(boxed(one, 200.0, true))),
            (id(4), None),
            (id(6), Some(boxed(id(102), 7.0, true))),
        ];
        for (entity, now) in steps {
            match now {
                Some(now) => meshes.insert(entity, now),
                None => meshes.remove(&entity),
            };
            state.recheck.push(entity);
            state.recast(|entity| meshes.get(&entity).copied());
            assert!(same(&state.bounds, &scratch(&meshes)), "after {entity:?}");
        }
        assert!(!state.bounds.contains_key(&two) && !state.members.contains_key(&two));
        let three = id(103);
        let hidden = boxed(three, 50.0, true);
        meshes.extend([(id(7), hidden), (id(8), boxed(three, 60.0, true))]);
        state.recheck.extend([id(7), id(8)]);
        state.recast(|entity| meshes.get(&entity).copied());
        meshes.remove(&id(7));
        meshes.remove(&id(8));
        state.recheck.push(id(8));
        state.recast(|entity| meshes.get(&entity).copied());
        meshes.insert(id(7), hidden);
        state.recheck.push(id(7));
        state.recast(|entity| meshes.get(&entity).copied());
        assert!(same(&state.bounds, &scratch(&meshes)), "a mover whose box left with its last member gets it back");
    }

    #[test]
    fn a_tile_looks_wider_than_its_mover_and_no_wider_than_the_widest() {
        let (axis, tan_half, distance) = tile_view(Vec3::ZERO, Vec3::new(0.0, 0.0, 500.0), 50.0);
        assert_eq!((axis, distance), (Vec3::Z, 500.0));
        assert!(tan_half > 50.0 / 500.0 && tan_half < 0.2, "{tan_half}");
        assert_eq!(tile_view(Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0), 50.0).1, WIDEST_TILE);
    }

    #[test]
    fn a_near_tile_is_finer_than_a_far_one_and_no_finer_than_the_finest() {
        assert_eq!(tile_level(0.1, 500.0, 0.25, 2), 2);
        assert_eq!(tile_level(0.1, 500.0, 0.25, 3), 3);
        assert_eq!(tile_level(0.1, 500.0, 50.0, 3), 0);
        assert_eq!(tile_level(0.1, 500.0, 100.0 / 128.0, 3), 1);
        assert_eq!(tile_level(0.0, 0.0, 1.0, 3), 0);
    }

    #[test]
    fn a_tile_grows_after_a_quarter_second_and_shrinks_after_two() {
        let mut hold = LevelHold { level: 1, ..LevelHold::default() };
        hold = hold_level(hold, 2, 0.2);
        assert_eq!(hold.level, 1);
        hold = hold_level(hold, 2, 0.1);
        assert_eq!(hold.level, 2);
        for _ in 0..19 {
            hold = hold_level(hold, 0, 0.1);
        }
        assert_eq!(hold.level, 2);
        hold = hold_level(hold, 0, 0.2);
        assert_eq!(hold.level, 0);
    }

    #[test]
    fn a_rival_takes_the_primary_only_after_outscoring_it_for_long_enough_without_a_break() {
        let held = Primary { lamp: Some(1), rival: None };
        let once = hold_primary(held, Some((2, 1.6)), 1.0, 0.2);
        assert_eq!(once, Primary { lamp: Some(1), rival: Some((2, 0.2)) });
        assert_eq!(hold_primary(once, Some((2, 1.6)), 1.0, 0.2).lamp, Some(2));
        let broken = hold_primary(once, Some((2, 1.4)), 1.0, 0.2);
        assert_eq!(broken, held);
        assert_eq!(hold_primary(broken, Some((2, 1.6)), 1.0, 0.2).lamp, Some(1));
        assert_eq!(hold_primary(held, None, 0.0, 0.2), Primary::default());
        assert_eq!(hold_primary(Primary::default(), Some((3, 0.5)), 0.0, 0.0).lamp, Some(3));
    }

    #[test]
    fn an_extra_needs_a_quarter_of_the_primary_to_come_and_stays_until_under_fifteen_percent() {
        let scores = [(0, 10.0), (1, 2.0), (2, 1.8), (3, 1.0)];
        let iter = || scores.iter().copied();
        assert_eq!(pick_extras([None; 2], iter(), (0, 10.0), 2), [None; 2]);
        assert_eq!(pick_extras([Some(1), Some(2)], iter(), (0, 10.0), 2), [Some(1), Some(2)]);
        assert_eq!(pick_extras([Some(3), None], iter(), (0, 10.0), 2), [None; 2]);
        let higher = [(0, 10.0), (4, 3.0), (5, 2.6), (1, 2.0)];
        assert_eq!(pick_extras([Some(1), None], higher.iter().copied(), (0, 10.0), 2), [Some(1), Some(4)]);
        assert_eq!(pick_extras([None; 2], higher.iter().copied(), (0, 10.0), 1), [Some(4), None]);
    }

    #[test]
    fn a_tile_fades_in_and_out_over_its_fade_time() {
        let half = MOVER_FADE_SECONDS * 0.5;
        assert!((faded(0.0, Fading::In, half) - 0.5).abs() < 1e-5);
        assert_eq!(faded(0.9, Fading::In, half), 1.0);
        assert_eq!(faded(0.4, Fading::Out, half), 0.0);
    }

    #[test]
    fn a_wall_check_holds_until_the_mover_moves_or_time_passes() {
        let lamp_at = Vec3::new(0.0, 100.0, 0.0);
        let check = WallCheck { lamp: 0, lamp_at, from: Vec3::ZERO, at: 1.0, clear: true };
        assert!(fresh(&check, lamp_at, Vec3::new(10.0, 0.0, 0.0), 1.2));
        assert!(!fresh(&check, lamp_at, Vec3::new(20.0, 0.0, 0.0), 1.1));
        assert!(!fresh(&check, lamp_at, Vec3::new(1.0, 0.0, 0.0), 1.3));
        assert!(!fresh(&check, lamp_at + Vec3::X, Vec3::ZERO, 1.3));
    }

    #[test]
    fn a_wall_check_between_points_that_have_not_moved_never_expires() {
        let lamp_at = Vec3::new(0.0, 100.0, 0.0);
        let check = WallCheck { lamp: 0, lamp_at, from: Vec3::ZERO, at: 1.0, clear: true };
        assert!(fresh(&check, lamp_at, Vec3::ZERO, 60.0));
    }

    #[test]
    fn a_turned_and_scaled_box_is_held_by_its_world_box() {
        let aabb = Aabb { center: Vec3A::new(0.0, 1.0, 0.0), half_extents: Vec3A::new(1.0, 1.0, 2.0) };
        let placed = GlobalTransform::from(Transform::from_xyz(10.0, 0.0, 0.0).with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)).with_scale(Vec3::splat(2.0)));
        let (min, max) = world_min_max(&aabb, &placed);
        assert!(min.abs_diff_eq(Vec3::new(6.0, 0.0, -2.0), 1e-4) && max.abs_diff_eq(Vec3::new(14.0, 4.0, 2.0), 1e-4), "{min} {max}");
    }

    #[test]
    fn a_tile_square_changes_size_and_gives_the_old_one_back() {
        let mut book = FaceBook::new([8192; 2]);
        let first = resize(&mut book, None, 2);
        assert_eq!(first.map(|square| square.level), Some(2));
        let smaller = resize(&mut book, first, 1);
        assert_eq!(smaller.map(|square| square.level), Some(1));
        let larger = resize(&mut book, smaller, 3);
        assert_eq!(larger.map(|square| square.level), Some(3));
        assert_eq!(resize(&mut book, larger, 3), larger);
        let mut taken = 0;
        while book.take_square(3).is_some() {
            taken += 1;
        }
        assert_eq!(taken, 63);
    }

    fn lit_from(at: Vec3, range: f32) -> (u32, Lit) {
        (0, Lit { lamp: 0, at, range, strength: 1.0, spot: None, score: 1.0 })
    }

    fn mover_at(at: Vec3) -> MoverBox {
        MoverBox { bounds: Bounds { min: (at - Vec3::splat(10.0)).to_array().into(), max: (at + Vec3::splat(10.0)).to_array().into() }, resting: false }
    }

    #[test]
    fn a_shadow_box_reaches_from_the_mover_away_from_its_lamp() {
        let (low, high) = shadow_box(Vec3::splat(-10.0), Vec3::splat(10.0), [(Vec3::new(0.0, 100.0, 0.0), 300.0)].into_iter());
        assert!(low.y < -150.0 && high.y >= 10.0, "{low} {high}");
        assert!(high.y < 100.0);
        let (low, high) = shadow_box(Vec3::splat(-10.0), Vec3::splat(10.0), [(Vec3::ZERO, 300.0)].into_iter());
        assert_eq!((low, high), (Vec3::splat(-300.0), Vec3::splat(300.0)));
    }

    #[test]
    fn a_mover_out_of_view_is_kept_while_its_shadow_falls_in_view() {
        let eye = Transform::from_xyz(0.0, 0.0, 500.0);
        let lens = Projection::Perspective(bevy::camera::PerspectiveProjection { fov: std::f32::consts::FRAC_PI_2, aspect_ratio: 1.0, ..Default::default() });
        let sight = Sight::new(Some((&eye, &lens)), None, None, None);
        let box_at = mover_at(Vec3::new(700.0, 0.0, 0.0));
        let mut toward_view = MoverState { scored: vec![lit_from(Vec3::new(1000.0, 0.0, 0.0), 2000.0)], ..MoverState::default() };
        assert!(toward_view.in_sight(&box_at, 0, &sight, 1.0));
        let mut away = MoverState { scored: vec![lit_from(Vec3::ZERO, 1000.0)], ..MoverState::default() };
        assert!(away.in_sight(&box_at, 0, &sight, 0.1));
        assert!(!away.in_sight(&box_at, 0, &sight, SIGHT_HOLD_SECONDS));
    }

    #[test]
    fn a_shadow_only_in_unseen_zones_is_not_in_sight() {
        let reach = ShadowReach { within: (Vec3::ZERO, Vec3::ZERO), lamps: Vec::new(), lamps_made: 0, min: Vec3::splat(-1.0), max: Vec3::ONE, zones: vec![3, 40] };
        let mut seen_zones = [0; 8];
        let sight = |seen_zones| Sight { frustum: None, seen_zones, level: None };
        assert!(!sight(seen_zones).sees(&reach));
        seen_zones[1] = 1 << 8;
        assert!(sight(seen_zones).sees(&reach));
    }

    #[test]
    fn a_mover_whose_box_grows_in_place_is_given_a_new_reach() {
        let sight = Sight { frustum: None, seen_zones: WorldSeenZones::default().0, level: None };
        let mut mover = MoverState { scored: vec![lit_from(Vec3::new(0.0, 300.0, 0.0), 1000.0)], ..MoverState::default() };
        mover.in_sight(&mover_at(Vec3::ZERO), 0, &sight, 0.0);
        let low_before = mover.reach.as_ref().map(|reach| reach.min);
        let grown = MoverBox { bounds: Bounds { min: [-200.0, -10.0, -10.0].into(), max: [200.0, 10.0, 10.0].into() }, resting: false };
        mover.in_sight(&grown, 0, &sight, 0.0);
        let reach = mover.reach.as_ref().expect("a reach");
        assert!(reach.within.0.x <= -200.0 && reach.within.1.x >= 200.0);
        assert_ne!(Some(reach.min), low_before);
    }
}
