use std::ops::Range;
use std::sync::Arc;

use bevy::asset::{AssetEvent, AssetId, Assets};
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::camera::visibility::{InheritedVisibility, RenderLayers, Visibility};
use bevy::camera::{Camera, Projection};
use bevy::image::Image;
use bevy::ecs::prelude::{Added, Changed, ChildOf, Children, DetectChanges, DetectChangesMut, Entity, Local, MessageReader, Or, Query, Ref, RemovedComponents, Res, ResMut, With, Without};
use p2_host::trace_sink;
use bevy::math::{Mat4, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::time::Time;
use bevy::transform::components::{GlobalTransform, Transform};
use rustc_hash::FxHashMap;

use super::atlas::LampBake;
use super::movers::{MoverCaster, MoverLit, MoverCasts, SectionCasts};
use super::{Lamp, LampAtlas, LampFalloff, Placed, scene_eye};
use crate::world::components::{ActorModel, BaseModel, FollowActor, FollowBone, MOVER_LAYER, SceneView, StaticActor, SunCasts, SunShadow};
use p2_host::frame_times::FrameTimes;
use std::time::Instant;
use p2_math::Bounds;
use crate::world::level_collision::{LevelCollision, StaticCollision};
use crate::world::view::{ChildSight, ShownScene};
use crate::world::world_pass::WorldSeenZones;

const MOVER_REACH: f32 = 8192.0;
const SUN_DROP: f32 = 512.0;
const MOST_MOVERS: usize = 256;
const RECHECK_UNITS: f32 = 16.0;
const SIGHT_HOLD_SECONDS: f32 = 0.5;
const DOMINANT_HOLD: f32 = 1.5;
const SHADOW_MOVERS: &str = "lamp shadow movers";
const SHADOW_LIT: &str = "lamp shadow mover lamps";
const SHADOW_CASTERS: &str = "lamp shadow casters";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Lit {
    lamp: u32,
    at: Vec3,
    falloff: LampFalloff,
    strength: f32,
    score: f32,
}

struct ShadowReach {
    within: (Vec3, Vec3),
    lamps: Vec<u32>,
    lamps_made: u32,
    sun: Option<Vec3>,
    min: Vec3,
    max: Vec3,
    zones: Vec<u8>,
}

struct Sight<'a> {
    frustum: Option<Frustum>,
    seen_zones: [u32; 8],
    level: Option<(&'a StaticCollision, Vec3)>,
    sun: Option<Vec3>,
}

impl<'a> Sight<'a> {
    fn new(eye: Option<(&Transform, &Projection)>, child_sight: Option<&ChildSight>, seen: Option<&WorldSeenZones>, level: Option<(&'a StaticCollision, Vec3)>, sun: Option<Vec3>) -> Self {
        let showing_child_scene = child_sight.is_some_and(|sight| !sight.0.is_empty());
        let frustum = eye.filter(|_| !showing_child_scene).map(|(transform, projection)| projection.compute_frustum(&GlobalTransform::from(*transform)));
        Self { frustum, seen_zones: seen.map_or(WorldSeenZones::default().0, |seen| seen.0), level, sun }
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

fn dominant_lamp(scored: &[(u32, Lit)], shown: &[bool], held: Option<u32>) -> Option<u32> {
    let mut lamps = scored.iter().filter(|(index, _)| shown.get(*index as usize).is_some_and(|&shown| shown)).map(|(_, lit)| lit);
    let best = lamps.clone().next()?;
    Some(lamps.find(|lit| Some(lit.lamp) == held).filter(|kept| kept.score * DOMINANT_HOLD >= best.score).unwrap_or(best).lamp)
}

fn count_shadows(movers: usize, held: &MoverCasts) {
    trace_sink::counter(SHADOW_MOVERS, movers as f64);
    trace_sink::counter(SHADOW_LIT, held.lit.len() as f64);
    trace_sink::counter(SHADOW_CASTERS, held.casters.len() as f64);
}

fn reach_zones(level: &StaticCollision, origin: Vec3, min: Vec3, max: Vec3) -> Vec<u8> {
    let [a, b] = [min, max].map(|at| p2_bevy_assets::scene_to_unreal(at, origin));
    let low = p2_math::Vector { x: a.x.min(b.x), y: a.y.min(b.y), z: a.z.min(b.z) };
    let high = p2_math::Vector { x: a.x.max(b.x), y: a.y.max(b.y), z: a.z.max(b.z) };
    p2_collision::box_zones(&level.model, low, high)
}

#[derive(Default)]
struct MoverState {
    in_reach: bool,
    unseen: f32,
    reach: Option<ShadowReach>,
    scored: Vec<(u32, Lit)>,
    scored_for: Option<([u32; 6], u32, Option<[u32; 3]>)>,
    sunlit: bool,
    dominant: Option<u32>,
}

struct MoverBox {
    bounds: Bounds,
}

impl MoverBox {
    fn ends(&self) -> [Vec3; 2] {
        [self.bounds.min, self.bounds.max].map(|v| Vec3::from_array(v.into()))
    }

    fn sphere(&self) -> (Vec3, f32) {
        let [min, max] = self.ends();
        ((min + max) * 0.5, (max - min).length() * 0.5)
    }
}

#[derive(Default)]
pub(super) struct PickState {
    made: Option<usize>,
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
    listed: Vec<u32>,
    order: Vec<(f32, Entity)>,
    numbers: FxHashMap<Entity, u32>,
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

fn lamp_score(lamp: &Lit, low: Vec3, high: Vec3) -> f32 {
    lamp.strength * lamp.falloff.at_box(low - lamp.at, high - lamp.at)
}

fn by_score(a: &Lit, b: &Lit) -> std::cmp::Ordering {
    b.score.total_cmp(&a.score).then(a.lamp.cmp(&b.lamp))
}

fn scored(bake: &LampBake, lamps: &[Lit], number: u32, low: Vec3, high: Vec3) -> Option<(u32, Lit)> {
    let index = lamps.binary_search_by_key(&number, |lamp| lamp.lamp).ok()?;
    let score = lamp_score(&lamps[index], low, high);
    (score > 0.0).then(|| (index as u32, Lit { score, lamp: bake.shadow_owner(number), ..lamps[index] }))
}

pub(super) fn strongest_lamp(bake: &LampBake, lamps: &[Lit], low: Vec3, high: Vec3) -> Option<u32> {
    bake.listed(low, high).filter_map(|number| scored(bake, lamps, number, low, high)).map(|(_, lit)| lit).min_by(by_score).map(|lit| lit.lamp)
}

pub(super) fn lit_lamps<'a>(lamps: impl Iterator<Item = (&'a Transform, &'a Placed)>) -> Vec<Lit> {
    let mut lit: Vec<Lit> = lamps.map(|(at, placed)| lit_of(at, placed)).collect();
    lit.sort_unstable_by_key(|lamp| lamp.lamp);
    lit
}

fn lit_of(at: &Transform, placed: &Placed) -> Lit {
    Lit { lamp: placed.number, at: at.translation, falloff: placed.falloff, strength: placed.strength, score: 0.0 }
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

pub(super) fn world_min_max(aabb: &Aabb, placed: &GlobalTransform) -> (Vec3, Vec3) {
    let affine = placed.affine();
    let middle = affine.transform_point3a(aabb.center);
    let axes = affine.matrix3;
    let reach = axes.x_axis.abs() * aabb.half_extents.x + axes.y_axis.abs() * aabb.half_extents.y + axes.z_axis.abs() * aabb.half_extents.z;
    (Vec3::from(middle - reach), Vec3::from(middle + reach))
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
        let [low, high] = bounds.ends();
        let lamps = self.scored.iter().map(|(_, lit)| lit.lamp);
        let fresh = self.reach.as_ref().is_some_and(|reach| {
            reach.lamps_made == lamps_made && reach.sun == sight.sun && reach.within.0.cmple(low).all() && high.cmple(reach.within.1).all() && reach.lamps.iter().copied().eq(lamps.clone())
        });
        if !fresh {
            let within = (low - RECHECK_UNITS, high + RECHECK_UNITS);
            let (min, max) = shadow_box(within.0, within.1, self.scored.iter().map(|(_, lit)| (lit.at, lit.falloff.range)));
            let (min, max) = sight.sun.map_or((min, max), |toward| {
                let fall = -toward * ((within.1.y - within.0.y + SUN_DROP) / toward.y).min(MOVER_REACH);
                (min.min(within.0 + fall), max.max(within.1 + fall))
            });
            let zones = sight.level.map(|(level, origin)| reach_zones(level, origin, min, max)).unwrap_or_default();
            self.reach = Some(ShadowReach { within, lamps: lamps.collect(), lamps_made, sun: sight.sun, min, max, zones });
        }
        let seen = self.reach.as_ref().is_some_and(|reach| sight.sees(reach));
        self.unseen = if seen { 0.0 } else { self.unseen + dt };
        self.unseen < SIGHT_HOLD_SECONDS
    }

}

impl PickState {
    fn recast(&mut self, cast_box: impl Fn(Entity) -> Option<(Entity, Vec3, Vec3)>) {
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
                .map(|(_, min, max)| (min, max))
                .reduce(|(min, max), (more_min, more_max)| (min.min(more_min), max.max(more_max)));
            match merged {
                Some((min, max)) => {
                    self.bounds.insert(root, MoverBox { bounds: Bounds { min: min.to_array().into(), max: max.to_array().into() } });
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

    fn choose_lamps(&mut self, eye: Vec3, dt: f32, sight: &Sight, bake: &LampBake) {
        self.near.clear();
        self.near.extend(self.bounds.iter().map(|(&root, bounds)| (bounds.sphere().0.distance(eye), root)).filter(|&(distance, _)| distance <= MOVER_REACH));
        self.near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        self.order.clear();
        for mover in self.movers.values_mut() {
            mover.in_reach = false;
        }
        for &(_, root) in &self.near {
            if self.order.len() == MOST_MOVERS {
                break;
            }
            let Some(bounds) = self.bounds.get(&root) else { continue };
            let (middle, radius) = bounds.sphere();
            let mover = self.movers.entry(root).or_default();
            mover.in_reach = true;
            let [low, high] = bounds.ends();
            let scored_for = Some((std::array::from_fn(|at| [low, high][at / 3][at % 3].to_bits()), self.lamps_made, sight.sun.map(|sun| sun.to_array().map(f32::to_bits))));
            if mover.scored_for != scored_for {
                mover.scored_for = scored_for;
                mover.scored.clear();
                self.listed.clear();
                self.listed.extend(bake.listed(low, high));
                self.listed.sort_unstable();
                self.listed.dedup();
                mover.scored.extend(self.listed.iter().filter_map(|&number| scored(bake, &self.lamps, number, low, high)));
                mover.scored.sort_unstable_by(|(_, a), (_, b)| by_score(a, b));
                let mut casters: Vec<u32> = Vec::new();
                mover.scored.retain(|(_, lit)| {
                    let new = !casters.contains(&lit.lamp);
                    casters.extend(new.then_some(lit.lamp));
                    new
                });
                mover.sunlit = sight.sun.is_some();
            }
            if mover.in_sight(bounds, self.lamps_made, sight, dt) {
                self.order.push(((middle.distance(eye) - radius).max(0.0), root));
            }
        }
        self.movers.retain(|_, mover| mover.in_reach);
    }

    fn fill_lit(&mut self, out: &mut MoverCasts) {
        self.order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        out.lit.clear();
        out.casters.clear();
        out.joints.clear();
        out.boxes.clear();
        out.sunlit.clear();
        self.numbers.clear();
        let shown = &self.shown;
        for &(_, root) in &self.order {
            let (Some(mover), Some(bounds)) = (self.movers.get_mut(&root), self.bounds.get(&root)) else { continue };
            let [low, high] = bounds.ends();
            let (center, half) = ((low + high) * 0.5, (high - low) * 0.5);
            let number = self.numbers.len() as u32;
            mover.dominant = dominant_lamp(&mover.scored, shown, mover.dominant);
            out.lit.extend(mover.dominant.map(|lamp| MoverLit { mover: number, lamp, center, half }));
            out.boxes.push((center, half));
            out.sunlit.push(mover.sunlit);
            self.numbers.insert(root, number);
        }
        out.lit.sort_unstable_by_key(|lit| (lit.lamp, lit.mover));
    }

    fn number_members(&mut self) {
        self.numbered.clear();
        for (root, &number) in &self.numbers {
            self.numbered.extend(self.members.get(root).into_iter().flatten().map(|&member| (member, number)));
        }
        self.numbered.sort_unstable_by_key(|&(entity, _)| entity);
    }
}

fn empty(out: &mut ResMut<MoverCasts>) {
    if !out.lit.is_empty() || !out.casters.is_empty() || !out.joints.is_empty() || !out.boxes.is_empty() {
        out.lit.clear();
        out.casters.clear();
        out.joints.clear();
        out.boxes.clear();
        out.sunlit.clear();
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn pick_mover_casts(
    (time, mut times, seen_zones, child_sight): (Res<Time>, Option<ResMut<FrameTimes>>, Option<Res<WorldSeenZones>>, Option<Res<ChildSight>>),
    suns: Query<(&GlobalTransform, &SunCasts), With<SunShadow>>,
    mut state: Local<PickState>,
    atlas: Res<LampAtlas>,
    mut out: ResMut<MoverCasts>,
    mut next: Local<MoverCasts>,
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
        (Entity, Option<&ChildOf>, &Mesh3d, &Aabb, &GlobalTransform, &RenderLayers, Option<&Visibility>, Option<&SkinnedMesh>, Option<&BaseModel>),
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
        let mut found: Vec<(Lit, Entity)> = lamps.iter().map(|(entity, at, placed, _)| (lit_of(at, placed), entity)).collect();
        found.sort_unstable_by_key(|(lit, _)| lit.lamp);
        (state.lamps, state.lamp_entities) = found.into_iter().unzip();
        state.lamps_made = state.lamps_made.wrapping_add(1);
    }
    state.shown.clear();
    state.shown.extend(state.lamp_entities.iter().map(|&entity| lamps.get(entity).is_ok_and(|(.., seen)| seen.get())));
    std::mem::swap(&mut state.skins.last, &mut state.skins.now);
    state.skins.now.clear();
    if bindpose_events.read().count() > 0 {
        state.skins.last.clear();
    }
    let bake = atlas.bake.as_ref().map(|bake| Arc::as_ptr(bake).addr());
    if state.made != bake || bake.is_none() {
        state.made = bake;
        state.movers.clear();
        state.mapped = false;
    }
    let casting = RenderLayers::layer(MOVER_LAYER);
    let casts = |layers: &RenderLayers, seen: Option<&Visibility>| layers.intersects(&casting) && seen != Some(&Visibility::Hidden);
    let cast_box = |entity: Entity| {
        let (_, child, _, aabb, placed, layers, seen, _, base) = meshes.get(entity).ok()?;
        if !casts(layers, seen) {
            return None;
        }
        let (min, max) = world_min_max(aabb, placed);
        Some((mover_of(entity, child, base), min, max))
    };
    {
        let (actor, bone, mesh, aabb, placed, layers, seen, base, child, lost_models) = &mut gone;
        state.recheck.extend(changed_meshes.iter());
        state.recheck.extend(actor.read().chain(bone.read()).chain(mesh.read()).chain(aabb.read()).chain(placed.read()));
        state.recheck.extend(layers.read().chain(seen.read()).chain(base.read()).chain(child.read()));
        for model in new_models.iter().chain(lost_models.read()) {
            state.recheck.extend(children.get(model).into_iter().flat_map(|kids| kids.iter().copied()));
        }
    }
    if !state.mapped && bake.is_some() {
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
    timed("mover pick: boxes");
    let Some(bake) = atlas.bake.as_deref() else { return empty(&mut out) };
    let Some(eye) = scene_eye(&cameras) else { return empty(&mut out) };
    let walls = level.as_deref().and_then(|level| level.0.as_deref()).zip(shown.as_deref().map(|shown| shown.origin));
    let toward_sun = suns.iter().filter(|_| atlas.image.is_some()).find(|(_, casts)| casts.0).map(|(place, _)| place.back().as_vec3()).filter(|toward| toward.y > 0.0);
    let sight = Sight::new(cameras.iter().next().map(|(transform, projection, _)| (transform, projection)), child_sight.as_deref(), seen_zones.as_deref(), walls, toward_sun);

    state.choose_lamps(eye, time.delta_secs(), &sight, bake);
    timed("mover pick: lamps");
    let next = &mut *next;
    state.fill_lit(next);
    timed("mover pick: lit");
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
        take_if_new(&mut held.lit, &mut next.lit, |a, b| a == b),
        take_if_new(&mut held.casters, &mut next.casters, |a, b| caster_key(a) == caster_key(b)),
        take_if_new(&mut held.joints, &mut next.joints, |a, b| a.to_cols_array().map(f32::to_bits) == b.to_cols_array().map(f32::to_bits)),
        take_if_new(&mut held.boxes, &mut next.boxes, |a, b| a == b),
        take_if_new(&mut held.sunlit, &mut next.sunlit, |a, b| a == b),
    ];
    count_shadows(state.numbers.len(), held);
    if changed.into_iter().any(|changed| changed) {
        out.set_changed();
    }
    timed("mover pick: casters");
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/lighting/lamps/mover_pick.rs"]
mod tests;
