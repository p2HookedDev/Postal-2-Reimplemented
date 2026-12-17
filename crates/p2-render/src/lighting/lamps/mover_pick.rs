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
use crate::lighting::actor_light::reaches_sky;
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

    fn sun_reaches(&self, at: Vec3) -> bool {
        let (Some(toward), Some((level, origin))) = (self.sun, self.level) else { return false };
        reaches_sky(level, p2_bevy_assets::scene_to_unreal(at, origin), p2_bevy_assets::from_bevy(toward).into())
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
                mover.sunlit = sight.sun_reaches(middle);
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
            // One shadow from one light: a lamp that lights the mover takes it, the sun only where no lamp does.
            mover.dominant = dominant_lamp(&mover.scored, shown, mover.dominant);
            out.lit.extend(mover.dominant.map(|lamp| MoverLit { mover: number, lamp, center, half }));
            out.boxes.push((center, half));
            out.sunlit.push(mover.sunlit && mover.dominant.is_none());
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
mod tests {
    use super::*;
    use super::super::atlas::lamp_bake;
    use super::super::book::{BookHeader, LampRecord};
    use super::super::cells::{CellLamp, book_data, lamp_cells};
    use bevy::math::{Quat, UVec3, Vec3A};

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

    fn listing(lamps: &[u32], owner: impl Fn(u32) -> u32) -> LampBake {
        let header = BookHeader { grid_origin: Vec3::splat(-1e5), cell: 2e5, grid_sides: UVec3::ONE, ..BookHeader::default() };
        let records: Vec<LampRecord> = (0..=lamps.iter().copied().max().unwrap_or(0)).map(|lamp| LampRecord { shadow_owner: owner(lamp), ..LampRecord::default() }).collect();
        let mut bake = lamp_bake(&[], 0, &[], &[]);
        let mut cells = vec![0; 129];
        cells[..3].copy_from_slice(&[1, 129, lamps.len() as u32]);
        cells.extend_from_slice(lamps);
        bake.keep_book(header, &records, &cells);
        bake
    }

    fn baked(lamps: &[(Vec3, f32)], walls: &[[f32; 3]]) -> LampBake {
        let records: Vec<LampRecord> = (0u32..).zip(lamps).map(|(lamp, &(position, radius))| LampRecord { position, radius, color: Vec3::ONE, shadow_reach: radius, shadow_owner: lamp, ..LampRecord::default() }).collect();
        let casters: Vec<u32> = (0..walls.len() as u32).collect();
        let cell_lamps: Vec<CellLamp> = records.iter().map(|record| CellLamp::of(record, 16, Some(&casters))).collect();
        let data = book_data(&lamp_cells(walls, &cell_lamps, 128.0, None), &records, &[], &vec![Vec::new(); records.len()], &[]);
        let mut bake = lamp_bake(&[], 0, &[], &[]);
        bake.keep_book(data.header, &records, &data.lists[data.header.cells_start as usize..]);
        bake
    }

    #[test]
    fn a_box_takes_the_lamp_that_lights_it_most_and_not_a_spot_turned_away() {
        let bake = baked(&[(Vec3::ZERO, 500.0), (Vec3::new(100.0, 0.0, 0.0), 500.0)], &[]);
        let lamp = |lamp: u32, at: Vec3, spot: Option<(Vec3, f32)>, strength: f32| Lit { lamp, at, falloff: LampFalloff { range: 500.0, spot }, strength, score: 0.0 };
        let (low, high) = (Vec3::new(40.0, -10.0, -10.0), Vec3::new(60.0, 10.0, 10.0));
        let turned_away = [lamp(0, Vec3::ZERO, None, 1.0), lamp(1, Vec3::new(100.0, 0.0, 0.0), Some((Vec3::X, 0.5)), 4.0)];
        assert_eq!(strongest_lamp(&bake, &turned_away, low, high), Some(0));
        let facing = [turned_away[0], lamp(1, Vec3::new(100.0, 0.0, 0.0), Some((Vec3::NEG_X, 0.5)), 4.0)];
        assert_eq!(strongest_lamp(&bake, &facing, low, high), Some(1));
        assert_eq!(strongest_lamp(&bake, &[], low, high), None);
    }
    #[test]
    fn a_mover_scores_its_lamps_again_only_when_it_moves_or_the_lamps_change() {
        let brute = |lamps: &[Lit], middle: Vec3| {
            let mut scored: Vec<Lit> = lamps.iter().filter_map(|lamp| {
                let score = lamp_score(lamp, middle - Vec3::splat(20.0), middle + Vec3::splat(20.0));
                (score > 0.0).then_some(Lit { score, ..*lamp })
            }).collect();
            scored.sort_unstable_by(by_score);
            scored
        };
        let lamps = (0..6).map(|number| Lit { lamp: number, at: Vec3::new(number as f32 * 300.0, 100.0, 0.0), falloff: LampFalloff { range: 900.0, spot: None }, strength: 1.0, score: 0.0 }).collect();
        let mut state = PickState { lamps, shown: vec![true; 6], ..PickState::default() };
        let bake = listing(&[0, 1, 2, 3, 4, 5], |lamp| lamp);
        let (still, moving) = (Entity::from_raw_u32(1).unwrap(), Entity::from_raw_u32(2).unwrap());
        let place = |state: &mut PickState, mover: Entity, at: Vec3| {
            state.bounds.insert(mover, MoverBox { bounds: Bounds { min: (at - Vec3::splat(20.0)).to_array().into(), max: (at + Vec3::splat(20.0)).to_array().into() } });
        };
        place(&mut state, still, Vec3::new(100.0, 0.0, 0.0));
        place(&mut state, moving, Vec3::new(1200.0, 0.0, 0.0));
        let all = Sight { frustum: None, seen_zones: WorldSeenZones::default().0, level: None, sun: None };
        state.choose_lamps(Vec3::ZERO, 0.016, &all, &bake);
        let made = |state: &PickState, mover: Entity| state.movers[&mover].scored_for;
        let still_made = made(&state, still);
        place(&mut state, moving, Vec3::new(400.0, 0.0, 0.0));
        state.choose_lamps(Vec3::ZERO, 0.016, &all, &bake);
        assert_eq!(made(&state, still), still_made);
        let held = |state: &PickState, mover: Entity| state.movers[&mover].scored.iter().map(|&(_, lit)| lit).collect::<Vec<Lit>>();
        assert_eq!(held(&state, moving), brute(&state.lamps, Vec3::new(400.0, 0.0, 0.0)));
        state.lamps.truncate(2);
        state.lamps_made += 1;
        state.choose_lamps(Vec3::ZERO, 0.016, &all, &bake);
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
        let boxed = |root, at: f32| (root, Vec3::splat(at), Vec3::splat(at + 10.0));
        let mut meshes: FxHashMap<Entity, (Entity, Vec3, Vec3)> = [(id(1), boxed(one, 1.0)), (id(2), boxed(one, 5.0)), (id(3), boxed(two, -40.0)), (id(4), boxed(two, 30.0))].into_iter().collect();
        let scratch = |meshes: &FxHashMap<Entity, (Entity, Vec3, Vec3)>| {
            let mut fresh = PickState::default();
            fresh.recheck.extend(&all);
            fresh.recast(|entity| meshes.get(&entity).copied());
            fresh.bounds
        };
        let same = |kept: &FxHashMap<Entity, MoverBox>, fresh: &FxHashMap<Entity, MoverBox>| {
            kept.len() == fresh.len() && kept.iter().all(|(root, a)| fresh.get(root).is_some_and(|b| a.bounds == b.bounds))
        };
        let mut state = PickState::default();
        state.recheck.extend(&all);
        state.recast(|entity| meshes.get(&entity).copied());
        assert!(same(&state.bounds, &scratch(&meshes)));
        let steps = [
            (id(1), Some(boxed(one, -90.0))),
            (id(3), Some(boxed(one, 200.0))),
            (id(4), None),
            (id(6), Some(boxed(id(102), 7.0))),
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
        let hidden = boxed(three, 50.0);
        meshes.extend([(id(7), hidden), (id(8), boxed(three, 60.0))]);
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
    fn a_turned_and_scaled_box_is_held_by_its_world_box() {
        let aabb = Aabb { center: Vec3A::new(0.0, 1.0, 0.0), half_extents: Vec3A::new(1.0, 1.0, 2.0) };
        let placed = GlobalTransform::from(Transform::from_xyz(10.0, 0.0, 0.0).with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)).with_scale(Vec3::splat(2.0)));
        let (min, max) = world_min_max(&aabb, &placed);
        assert!(min.abs_diff_eq(Vec3::new(6.0, 0.0, -2.0), 1e-4) && max.abs_diff_eq(Vec3::new(14.0, 4.0, 2.0), 1e-4), "{min} {max}");
    }

    fn lit_from(at: Vec3, range: f32) -> (u32, Lit) {
        (0, Lit { lamp: 0, at, falloff: LampFalloff { range, spot: None }, strength: 1.0, score: 1.0 })
    }

    fn mover_at(at: Vec3) -> MoverBox {
        MoverBox { bounds: Bounds { min: (at - Vec3::splat(10.0)).to_array().into(), max: (at + Vec3::splat(10.0)).to_array().into() } }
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
        let sight = Sight::new(Some((&eye, &lens)), None, None, None, None);
        let box_at = mover_at(Vec3::new(700.0, 0.0, 0.0));
        let mut toward_view = MoverState { scored: vec![lit_from(Vec3::new(1000.0, 0.0, 0.0), 2000.0)], ..MoverState::default() };
        assert!(toward_view.in_sight(&box_at, 0, &sight, 1.0));
        let mut away = MoverState { scored: vec![lit_from(Vec3::ZERO, 1000.0)], ..MoverState::default() };
        assert!(away.in_sight(&box_at, 0, &sight, 0.1));
        assert!(!away.in_sight(&box_at, 0, &sight, SIGHT_HOLD_SECONDS));
        let sunlit = Sight::new(Some((&eye, &lens)), None, None, None, Some(Vec3::new(1.0, 1.0, 0.0).normalize()));
        let mut unlit = MoverState::default();
        assert!(!unlit.in_sight(&box_at, 0, &sight, SIGHT_HOLD_SECONDS) && unlit.in_sight(&box_at, 0, &sunlit, SIGHT_HOLD_SECONDS), "no lamp, its sun shadow in view");
    }

    #[test]
    fn a_shadow_only_in_unseen_zones_is_not_in_sight() {
        let reach = ShadowReach { within: (Vec3::ZERO, Vec3::ZERO), lamps: Vec::new(), lamps_made: 0, sun: None, min: Vec3::splat(-1.0), max: Vec3::ONE, zones: vec![3, 40] };
        let mut seen_zones = [0; 8];
        let sight = |seen_zones| Sight { frustum: None, seen_zones, level: None, sun: None };
        assert!(!sight(seen_zones).sees(&reach));
        seen_zones[1] = 1 << 8;
        assert!(sight(seen_zones).sees(&reach));
    }

    #[test]
    fn a_mover_whose_box_grows_in_place_is_given_a_new_reach() {
        let sight = Sight { frustum: None, seen_zones: WorldSeenZones::default().0, level: None, sun: None };
        let mut mover = MoverState { scored: vec![lit_from(Vec3::new(0.0, 300.0, 0.0), 1000.0)], ..MoverState::default() };
        mover.in_sight(&mover_at(Vec3::ZERO), 0, &sight, 0.0);
        let low_before = mover.reach.as_ref().map(|reach| reach.min);
        let grown = MoverBox { bounds: Bounds { min: [-200.0, -10.0, -10.0].into(), max: [200.0, 10.0, 10.0].into() } };
        mover.in_sight(&grown, 0, &sight, 0.0);
        let reach = mover.reach.as_ref().expect("a reach");
        assert!(reach.within.0.x <= -200.0 && reach.within.1.x >= 200.0);
        assert_ne!(Some(reach.min), low_before);
    }

    fn lamps_at(lamps: &[(u32, Vec3, f32)], shown: Vec<bool>) -> PickState {
        let mut lamps: Vec<Lit> = lamps.iter().map(|&(lamp, at, range)| Lit { lamp, at, falloff: LampFalloff { range, spot: None }, strength: 1.0, score: 0.0 }).collect();
        lamps.sort_unstable_by_key(|lit| lit.lamp);
        PickState { lamps, shown, ..PickState::default() }
    }

    fn picked(state: &mut PickState, bake: &LampBake) -> Vec<MoverLit> {
        state.choose_lamps(Vec3::ZERO, 0.016, &Sight { frustum: None, seen_zones: WorldSeenZones::default().0, level: None, sun: None }, bake);
        let mut out = MoverCasts::default();
        state.fill_lit(&mut out);
        out.lit
    }

    fn picked_lamps(state: &mut PickState, bake: &LampBake) -> Vec<u32> {
        picked(state, bake).iter().map(|lit| lit.lamp).collect()
    }

    fn scored_lamps(state: &PickState) -> Vec<u32> {
        state.movers.values().flat_map(|mover| mover.scored.iter().map(|(_, lit)| lit.lamp)).collect()
    }

    #[test]
    fn a_mover_in_reach_of_four_lamps_scores_all_four_and_casts_from_the_brightest_alone() {
        let corners = [(13, Vec3::new(200.0, 100.0, 200.0)), (11, Vec3::new(-200.0, 100.0, 200.0)), (12, Vec3::new(200.0, 100.0, -200.0)), (10, Vec3::new(-200.0, 100.0, -200.0))];
        let mut state = lamps_at(&corners.map(|(lamp, at)| (lamp, at, 1000.0)), vec![true; 4]);
        let mover = mover_at(Vec3::new(0.0, 0.0, 50.0));
        let (center, half) = (Vec3::new(0.0, 0.0, 50.0), Vec3::splat(10.0));
        state.bounds.insert(Entity::from_raw_u32(1).unwrap(), mover);
        assert_eq!(picked(&mut state, &listing(&[10, 11, 12, 13], |lamp| lamp)), [MoverLit { mover: 0, lamp: 11, center, half }]);
        assert_eq!(scored_lamps(&state), [11, 13, 10, 12]);
    }

    #[test]
    fn a_mover_keeps_its_lamp_until_another_gives_half_again_as_much() {
        let lit = |lamp: u32, score: f32| (lamp, Lit { lamp, at: Vec3::ZERO, falloff: LampFalloff { range: 100.0, spot: None }, strength: 1.0, score });
        let shown = [true; 3];
        assert_eq!(dominant_lamp(&[lit(1, 1.4), lit(2, 1.0)], &shown, Some(2)), Some(2), "1.4 is under 1.5 times");
        assert_eq!(dominant_lamp(&[lit(1, 1.6), lit(2, 1.0)], &shown, Some(2)), Some(1));
        assert_eq!(dominant_lamp(&[lit(1, 1.6), lit(2, 1.0)], &[true, false, true], None), Some(2), "a hidden lamp takes no shadow");
        assert_eq!(dominant_lamp(&[lit(1, 1.6), lit(2, 1.0)], &[true, false, false], None), None);
    }

    #[test]
    fn a_lamp_a_wall_hides_from_every_point_of_the_movers_box_is_left_out() {
        let mut state = lamps_at(&[(0, Vec3::new(100.0, 0.0, 0.0), 1000.0), (1, Vec3::new(500.0, 0.0, 0.0), 1000.0)], vec![true; 2]);
        state.bounds.insert(Entity::from_raw_u32(1).unwrap(), mover_at(Vec3::ZERO));
        let lamps = [(Vec3::new(100.0, 0.0, 0.0), 1000.0), (Vec3::new(500.0, 0.0, 0.0), 1000.0)];
        assert_eq!(picked_lamps(&mut state, &baked(&lamps, &[])), [0]);
        assert_eq!(scored_lamps(&state), [0, 1]);
        let wall = [[300.0, -4000.0, -4000.0], [300.0, 4000.0, -4000.0], [300.0, 4000.0, 4000.0], [300.0, -4000.0, -4000.0], [300.0, 4000.0, 4000.0], [300.0, -4000.0, 4000.0]];
        state.movers.clear();
        picked_lamps(&mut state, &baked(&lamps, &wall));
        assert_eq!(scored_lamps(&state), [0], "both lamps reach the box, the wall hides the far one");
    }

    #[test]
    fn a_long_mover_picks_a_lamp_that_lights_only_its_far_end() {
        let lamps = [(Vec3::new(0.0, 100.0, 0.0), 400.0), (Vec3::new(3000.0, 100.0, 0.0), 400.0)];
        let mut state = lamps_at(&[(0, lamps[0].0, 400.0), (1, lamps[1].0, 400.0)], vec![true; 2]);
        state.bounds.insert(Entity::from_raw_u32(1).unwrap(), MoverBox { bounds: Bounds { min: [-100.0, -10.0, -10.0].into(), max: [3100.0, 10.0, 10.0].into() } });
        assert_eq!(picked_lamps(&mut state, &baked(&lamps, &[])).len(), 1);
        let mut scored = scored_lamps(&state);
        scored.sort_unstable();
        assert_eq!(scored, [0, 1], "neither lamp reaches the box's middle");
    }

    #[test]
    fn lamps_that_share_a_shadow_make_one_pair() {
        let mut state = lamps_at(&[(0, Vec3::new(100.0, 0.0, 0.0), 500.0), (1, Vec3::new(110.0, 0.0, 0.0), 900.0), (2, Vec3::new(-100.0, 0.0, 0.0), 500.0)], vec![true; 3]);
        state.bounds.insert(Entity::from_raw_u32(1).unwrap(), mover_at(Vec3::ZERO));
        picked_lamps(&mut state, &listing(&[0, 1, 2], |lamp| lamp.max(1)));
        let mut scored = scored_lamps(&state);
        scored.sort_unstable();
        assert_eq!(scored, [1, 2]);
    }

    #[test]
    fn a_lamp_that_scores_nothing_or_is_not_shown_is_left_out() {
        let mut state = lamps_at(&[(0, Vec3::new(100.0, 0.0, 0.0), 500.0), (1, Vec3::new(3000.0, 0.0, 0.0), 500.0), (2, Vec3::new(-100.0, 0.0, 0.0), 500.0)], vec![true, true, false]);
        state.bounds.insert(Entity::from_raw_u32(1).unwrap(), mover_at(Vec3::ZERO));
        assert_eq!(picked_lamps(&mut state, &listing(&[0, 1, 2], |lamp| lamp)), [0]);
    }

    #[test]
    fn only_the_nearest_movers_are_lit_and_numbered_nearest_first() {
        let mut state = lamps_at(&[(0, Vec3::ZERO, 100_000.0)], vec![true]);
        let count = MOST_MOVERS as u32 + 10;
        let id = |rank: u32| Entity::from_raw_u32(rank + 1).unwrap();
        for rank in (0..count).rev() {
            state.bounds.insert(id(rank), mover_at(Vec3::new(10.0 * (rank + 1) as f32, 0.0, 0.0)));
        }
        assert_eq!(picked(&mut state, &listing(&[0], |lamp| lamp)).len(), MOST_MOVERS);
        for rank in 0..count {
            let expected = (rank < MOST_MOVERS as u32).then_some(rank);
            assert_eq!(state.numbers.get(&id(rank)).copied(), expected, "{rank}");
        }
    }

    #[test]
    fn lit_pairs_are_sorted_by_lamp_then_mover() {
        let mut state = lamps_at(&[(5, Vec3::new(0.0, 100.0, 0.0), 2000.0), (2, Vec3::new(1000.0, 100.0, 0.0), 2000.0)], vec![true; 2]);
        for (number, x) in [(1, 900.0), (2, 100.0), (3, 200.0)] {
            state.bounds.insert(Entity::from_raw_u32(number).unwrap(), mover_at(Vec3::new(x, 0.0, 0.0)));
        }
        let pairs: Vec<(u32, u32)> = picked(&mut state, &listing(&[2, 5], |lamp| lamp)).iter().map(|lit| (lit.lamp, lit.mover)).collect();
        assert_eq!(pairs, [(2, 2), (5, 0), (5, 1)]);
    }
}
