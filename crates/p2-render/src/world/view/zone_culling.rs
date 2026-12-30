use super::*;
use super::sky_copies::InSky;
use super::child_scenes::{ChildSight, MAX_CHILD_SCENES, PortalViews, far_walk_view, portal_eye, shows_to};

use bevy::camera::visibility::ViewVisibility;
use bevy::ecs::prelude::{Local, RemovedComponents};
use bevy::math::{Affine3A, Vec3A};
use crate::effects::sprites::SpriteLook;
use bevy::light::ClusteredDecal;
use p2_host::trace_sink::{self, NoteKind};

use crate::world::components::SunCasts;
use crate::world::frame_facts::FilteredAntiportals;
use crate::lighting::lamps::sun_caster_reach;
use crate::world::world_pass::WorldZoneVolumes;

const PORTAL_VOLUMES: &str = "portal volumes";
const DECALS_IN_VIEW: &str = "decals in view";
const DECAL_SLACK: f32 = 32.0;
const CHILD_SCENE_SLACK: f32 = 1.0;

pub(super) struct ZoneCullingPlugin;

impl Plugin for ZoneCullingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShadowOnly>().init_resource::<BackdropSeen>().init_resource::<ChildZoneVolumes>().add_systems(Update, (follower_zones, decal_zones, layers_by_zone, zone_visibility, attachments_with_their_base).chain().in_set(SceneViewSystems::Zones));
    }
}

// The absolute linear transform gives exact extents under scale, reflection and shear.
fn affine_box(placed: Affine3A, center: Vec3A, half: Vec3A) -> [Vec3; 2] {
    let center = placed.transform_point3a(center);
    let extent = placed.matrix3.abs() * half;
    [(center - extent).into(), (center + extent).into()]
}

fn billboard_extents(transform: &Transform, aabb: &Aabb) -> [Vec3; 2] {
    // A billboard turns around its pivot. The pivot need not be its centre.
    let radius = (Vec3::from(aabb.center.abs() + aabb.half_extents) * transform.scale).length();
    let reach = Vec3::splat(radius);
    [transform.translation - reach, transform.translation + reach]
}

pub fn restrict_actor_view(commands: &mut Commands, root: Entity, only_from: Option<Vec<u8>>) {
    let Some(zones) = only_from else { return };
    commands.entity(root).queue_silenced(move |mut entity: bevy::ecs::world::EntityWorldMut| {
        let model = entity.world().get_resource::<LevelCollision>().and_then(LevelCollision::model);
        if model.is_some_and(|model| !model.leaves.is_empty()) {
            // The first bounds arrive after the mesh. Keep a restricted root hidden until then.
            entity.insert((Visibility::Hidden, ZoneCulled { zones: Vec::new(), min: [0.0; 3], max: [0.0; 3], only_from: Some(zones) }));
        }
    });
}

pub(super) fn follower_zones(
    mut commands: Commands,
    collision: Res<LevelCollision>,
    moved: Query<&ChildOf, (With<FollowActor>, Or<(Changed<Transform>, Changed<Aabb>, Changed<ChildOf>, Added<FollowActor>, Added<SpriteLook>)>)>,
    regrouped: Query<Entity, (With<ActorModel>, Changed<Children>)>,
    mut roots: Query<(&Children, Option<&mut ZoneCulled>), With<ActorModel>>,
    sections: Query<(&Transform, &Aabb, Has<SpriteLook>), With<FollowActor>>,
    mut dirty: Local<EntityHashSet>,
) {
    let Some(model) = collision.model().filter(|model| !model.leaves.is_empty()) else { return };
    dirty.extend(moved.iter().map(ChildOf::parent));
    dirty.extend(regrouped.iter());
    for root in dirty.drain() {
        let Ok((children, culled)) = roots.get_mut(root) else { continue };
        let corners = children.iter().filter_map(|&child| sections.get(child).ok()).flat_map(|(transform, aabb, sprite)| {
            let bounds = if sprite { billboard_extents(transform, aabb) } else { affine_box(transform.compute_affine(), aabb.center, aabb.half_extents) };
            bounds.map(to_bevy)
        });
        let Some((min, max)) = points_box(corners) else { continue };
        if culled.as_ref().is_some_and(|zone| !zone.zones.is_empty() && zone.min == min && zone.max == max) {
            continue;
        }
        let zones = p2_collision::box_zones(model, min.into(), max.into());
        match culled {
            Some(mut culled) if culled.zones == zones => {
                let held = culled.bypass_change_detection();
                (held.min, held.max) = (min, max);
            }
            Some(mut culled) => (culled.zones, culled.min, culled.max) = (zones, min, max),
            None => {
                commands.entity(root).insert(ZoneCulled { zones, min, max, only_from: None });
            }
        }
    }
}

#[derive(SystemParam)]
struct ChangedDecals<'w, 's> {
    roots: Query<'w, 's, Entity, (With<ClusteredDecal>, Without<ChildOf>, Or<(Changed<Transform>, Without<ZoneCulled>)>)>,
    regrouped: Query<'w, 's, Entity, (With<ClusteredDecal>, Without<ChildOf>, Changed<Children>)>,
    moved: Query<'w, 's, &'static ChildOf, (With<ClusteredDecal>, Or<(Changed<Transform>, Changed<ChildOf>, Added<ClusteredDecal>)>)>,
    emptied: RemovedComponents<'w, 's, Children>,
    dirty: Local<'s, EntityHashSet>,
}

fn decal_zones(
    mut commands: Commands,
    shown: Res<ShownScene>,
    collision: Res<LevelCollision>,
    mut decals: Query<(&Transform, Option<&Children>, Option<&mut ZoneCulled>), (With<ClusteredDecal>, Without<ChildOf>)>,
    pieces: Query<&Transform, (With<ClusteredDecal>, With<ChildOf>)>,
    in_view: Query<&ViewVisibility, With<ClusteredDecal>>,
    mut changed: ChangedDecals,
) {
    if trace_sink::is_collecting() {
        trace_sink::counter(DECALS_IN_VIEW, in_view.iter().filter(|seen| seen.get()).count() as f64);
    }
    let Some(model) = collision.model().filter(|model| !model.leaves.is_empty()) else { return };
    let origin = shown.origin;
    changed.dirty.extend(changed.regrouped.iter());
    changed.dirty.extend(changed.moved.iter().map(ChildOf::parent));
    changed.dirty.extend(changed.emptied.read().filter(|&entity| decals.contains(entity)));
    let moved = changed.roots.iter().filter(|root| !changed.dirty.contains(root)).map(|root| (root, false));
    let regrouped = changed.dirty.iter().copied().map(|root| (root, true));
    for (entity, pieces_changed) in moved.chain(regrouped) {
        let Ok((placed, children, culled)) = decals.get_mut(entity) else { continue };
        let root = placed.compute_affine();
        let boxes = std::iter::once(root).chain(children.into_iter().flatten().filter_map(|&child| pieces.get(child).ok()).map(|piece| root * piece.compute_affine()));
        let corners = boxes.flat_map(|placed| affine_box(placed, Vec3A::ZERO, Vec3A::splat(0.5)).map(|p| to_bevy(p - origin)));
        let Some((min, max)) = points_box(corners) else { continue };
        if !pieces_changed && culled.as_ref().is_some_and(|held| (0..3).all(|k| held.min[k] <= min[k] && max[k] <= held.max[k])) {
            continue;
        }
        let (min, max) = (min.map(|v| v - DECAL_SLACK), max.map(|v| v + DECAL_SLACK));
        let zone = ZoneCulled { zones: p2_collision::box_zones(model, min.into(), max.into()), min, max, only_from: None };
        match culled {
            Some(mut culled) => *culled = zone,
            None => {
                commands.entity(entity).insert(zone);
            }
        }
    }
    changed.dirty.clear();
}

// No near plane: it would clip away a portal closer to the eye than that plane, and lose the zone behind.
pub(super) fn walk_view(transform: &Transform, projection: &Projection, origin: Vec3) -> Vec<Plane> {
    let frustum = projection.compute_frustum(&GlobalTransform::from(*transform));
    let sides = frustum.0.half_spaces.iter().enumerate().filter(|&(index, _)| index != bevy::shape::ViewFrustum::NEAR_PLANE_IDX);
    sides
        .map(|(_, half)| {
            let normal = Vec3::from(half.normal());
            let [x, y, z] = to_bevy(normal);
            Plane::from([x, y, z, -(half.d() + normal.dot(origin))])
        })
        .collect()
}

#[derive(Resource, Default, PartialEq)]
pub struct BackdropSeen(pub bool);

#[derive(Resource, Default, PartialEq)]
pub struct ChildZoneVolumes(pub Vec<WorldZoneVolumes>);

#[derive(Default)]
struct Backdrops {
    level: Option<u32>,
    surfaces: Vec<Backdrop>,
}

impl Backdrops {
    fn of(&mut self, level: u32, model: &p2_assets::Model) -> &[Backdrop] {
        if self.level != Some(level) {
            self.level = Some(level);
            self.surfaces = backdrop_surfaces(model);
        }
        &self.surfaces
    }
}

struct WalkKey {
    portals: std::sync::Weak<ZonePortals>,
    eye: [f32; 3],
    zone: u8,
    planes: Vec<Plane>,
    filtered: Vec<ObjectId>,
}

impl WalkKey {
    fn matches(&self, portals: &Arc<ZonePortals>, eye: [f32; 3], zone: u8, planes: &[Plane], filtered: &[ObjectId]) -> bool {
        self.portals.as_ptr() == Arc::as_ptr(portals) && self.eye == eye && self.zone == zone && self.planes == planes && self.filtered == filtered
    }
}

#[derive(Default)]
struct PortalWalk {
    previous: Option<WalkKey>,
    visible: VisibleZones,
}

impl PortalWalk {
    // The weak reference in the key prevents address reuse on travel.
    fn update(&mut self, portals: &Arc<ZonePortals>, eye: [f32; 3], zone: u8, planes: Vec<Plane>, filtered: &[ObjectId]) -> bool {
        if self.previous.as_ref().is_some_and(|key| key.matches(portals, eye, zone, &planes, filtered)) {
            return false;
        }
        portals.visible(eye.into(), zone, &planes, filtered, &mut self.visible);
        let mut held = self.previous.take().map_or_else(Vec::new, |key| key.filtered);
        filtered.clone_into(&mut held);
        self.previous = Some(WalkKey { portals: Arc::downgrade(portals), eye, zone, planes, filtered: held });
        true
    }
}

#[derive(Default)]
struct FilledVolumes {
    main: WorldZoneVolumes,
    main_origin: Option<Vec3>,
    children: Vec<WorldZoneVolumes>,
    child_origin: Option<Vec3>,
    nearest: Vec<(f32, Entity)>,
    reported: Option<std::time::Instant>,
}

#[derive(Default)]
struct CasterChanges {
    shadows: Vec<Entity>,
    flips: Vec<(Entity, bool)>,
}

#[derive(Clone, Copy)]
struct Backdrop {
    plane: Plane,
    zones: [u8; 2],
    from_behind: bool,
    min: Vector,
    max: Vector,
}

impl Backdrop {
    fn reached(&self, eye: Vector, view_zone: Option<u8>, walk: &VisibleZones) -> bool {
        let facing = self.plane.distance(eye) > 0.0;
        (facing || self.from_behind || view_zone == Some(0)) && walk.sees(self.zones[usize::from(facing)], self.min, self.max)
    }
}

fn backdrop_surfaces(model: &p2_assets::Model) -> Vec<Backdrop> {
    let from_behind = p2_assets::poly_flags::TWO_SIDED | p2_assets::poly_flags::PORTAL;
    (0..model.nodes.len())
        .filter(|&index| p2_collision::is_sky(model, index))
        .filter_map(|index| {
            let node = model.nodes.get(index)?;
            let corners = model.verts.get(node.vert_pool..node.vert_pool + usize::from(node.num_vertices))?.iter().filter_map(|vert| model.points.get(vert.point).copied());
            let (min, max) = points_box(corners)?;
            let flags = model.surfaces.get(node.surface).map_or(0, |surface| surface.poly_flags);
            Some(Backdrop { plane: Plane::from(node.plane), zones: node.zones, from_behind: flags & from_behind != 0, min: min.into(), max: max.into() })
        })
        .collect()
}

/// While the modern sun casts, sun casters stay shown: `Visibility::Hidden` also drops a mesh from the shadow pass.
#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
#[expect(clippy::too_many_lines, reason = "the main walk, the child and portal walks and what they publish, then the cull of every zoned root")]
fn zone_visibility(
    mut commands: Commands,
    shown: Res<ShownScene>,
    collision: Res<LevelCollision>,
    cameras: Query<(&Transform, &Projection), With<SceneView>>,
    suns: Query<&SunCasts, With<SunShadow>>,
    settings: Option<Res<Settings>>,
    layers: Query<&RenderLayers>,
    mut culled: Query<(Entity, &ZoneCulled, &mut Visibility, Option<&Children>, Option<&SeenWithin>, Has<CastsUnseen>)>,
    mut shadow_only: ResMut<ShadowOnly>,
    mut world_seen: ResMut<WorldSeenZones>,
    mut walk: Local<PortalWalk>,
    mut changes: Local<bevy::utils::Parallel<CasterChanges>>,
    (scenes, mut child_sight, mut far_walks, mut zone_volumes, portal_views, main): (
        Query<(Entity, &ChildScene)>,
        Option<ResMut<ChildSight>>,
        Local<Vec<PortalWalk>>,
        Option<ResMut<WorldZoneVolumes>>,
        Option<Res<PortalViews>>,
        Option<Res<MainView>>,
    ),
    (mut child_volumes, mut backdrop_seen, mut backdrops, mut filled, hold, facts): (
        Option<ResMut<ChildZoneVolumes>>,
        Option<ResMut<BackdropSeen>>,
        Local<Backdrops>,
        Local<FilledVolumes>,
        Option<Res<crate::gpu::compiling::LoadHold>>,
        Option<Res<FrameFacts>>,
    ),
) {
    shadow_only.0.clear();
    let model = collision.model();
    let view_zone = model.as_ref().zip(cameras.iter().next()).map(|(model, (transform, _))| {
        p2_collision::point_zone(model, to_bevy(transform.translation - shown.origin).into())
    });
    let mut eye_seen = None;
    let all = VisibleZones::default();
    let holding = hold.is_some_and(|hold| hold.0);
    let unfiltered = FilteredAntiportals::default();
    let filtered = facts.as_deref().map_or(&unfiltered, |facts| &facts.filtered_antiportals);
    let (seen, changed) = match (&shown.portals, cameras.iter().next(), view_zone) {
        (Some(portals), Some((transform, projection)), Some(zone)) if !holding => {
            let eye = to_bevy(transform.translation - shown.origin);
            let view = walk_view(transform, projection, shown.origin);
            eye_seen = Some(eye);
            let changed = walk.update(portals, eye, zone, view, &filtered.main);
            use p2_host::frame_stats::{Stat, add};
            add(if changed { Stat::PortalWalks } else { Stat::PortalWalkHits }, 1);
            (&walk.visible, changed)
        }
        _ => (&all, true),
    };
    trace_sink::counter(PORTAL_VOLUMES, seen.opened() as f64);
    // A hold publishes unrestricted visibility even at the same camera pose.
    let origin = eye_seen.and(zone_volumes.as_ref().map(|_| shown.origin));
    let repack = changed || origin != filled.main_origin;
    filled.main_origin = origin;
    if let Some(volumes) = zone_volumes.as_mut()
        && (repack || volumes.is_changed())
    {
        filled.main.fill(seen, shown.origin);
        if **volumes != filled.main {
            std::mem::swap(&mut **volumes, &mut filled.main);
        }
    }
    if let Some(backdrop) = backdrop_seen.as_mut() {
        let eye = cameras.iter().next().map(|(transform, _)| Vector::from(to_bevy(transform.translation - shown.origin)));
        let surfaces: &[Backdrop] = match model {
            Some(model) if shown.sky_zone.is_some() => backdrops.of(collision.last_changed().get(), model),
            _ => &[],
        };
        let reached = eye.is_some_and(|eye| surfaces.iter().any(|surface| surface.reached(eye, view_zone, seen)));
        backdrop.set_if_neq(BackdropSeen(reached));
    }
    if seen.capped() {
        bevy::log::warn_once!("portal walk passed its cap: no zone culling at such views");
        if let (Some(eye), Some(zone)) = (eye_seen, view_zone) {
            let [x, y, z] = eye.map(f32::round);
            trace_sink::note(NoteKind::PortalCap, format!("eye at ({x}, {y}, {z}) in zone {zone}"), Vec::new(), 0.0);
        }
    }
    let mut far_used = 0;
    let mut far_changed = false;
    let mut visit = |portals: &Arc<ZonePortals>, eye: [f32; 3], zone, planes| {
        if far_walks.len() == far_used {
            far_walks.push(PortalWalk::default());
        }
        let changed = far_walks[far_used].update(portals, eye, zone, planes, &filtered.child);
        use p2_host::frame_stats::{Stat, add};
        add(if changed { Stat::ChildWalks } else { Stat::ChildWalkHits }, 1);
        far_changed |= changed;
        far_used += 1;
    };
    if let Some(sight) = child_sight.as_mut()
        && !(sight.0.is_empty() && scenes.is_empty())
    {
        sight.0.clear();
        if let (Some(zone_portals), Some((transform, projection))) = (&shown.portals, cameras.iter().next()) {
            let frustum = projection.compute_frustum(&GlobalTransform::from(*transform));
            let nearest = &mut filled.nearest;
            nearest.clear();
            nearest.extend(scenes
                .iter()
                .filter(|(_, scene)| {
                    if holding {
                        return true;
                    }
                    let Some((min, max)) = points_box([scene.min, scene.max].map(|corner| to_bevy(corner - shown.origin))) else { return false };
                    let (min, max) = (min.map(|v| v - CHILD_SCENE_SLACK), max.map(|v| v + CHILD_SCENE_SLACK));
                    seen.sees(scene.zone, min.into(), max.into()) && shows_to(scene, transform, shown.origin) && frustum.intersects_obb_identity(&Aabb::from_min_max(scene.min, scene.max))
                })
                .map(|(entity, scene)| (transform.translation.distance_squared((scene.min + scene.max) / 2.0), entity)));
            nearest.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let room = MAX_CHILD_SCENES - usize::from(shown.sky_zone.is_some());
            for &(_, entity) in nearest.iter().take(room) {
                let Ok((_, scene)) = scenes.get(entity) else { continue };
                sight.0.push(entity);
                let (eye, planes) = far_walk_view(scene, transform, projection, shown.origin);
                visit(zone_portals, eye.into(), scene.far_zone, planes);
            }
        }
    }
    let portal_area = main.as_deref().and_then(MainView::bevy_viewport);
    if let (Some(zone_portals), Some(model), Some(area), Some(views)) = (&shown.portals, model, portal_area, portal_views.as_deref()) {
        for portal in &views.0 {
            let Some((placed, lens, _)) = portal_eye(portal, shown.origin, &area) else { continue };
            let eye = to_bevy(placed.translation - shown.origin);
            let planes = walk_view(&placed, &Projection::Perspective(lens), shown.origin);
            visit(zone_portals, eye, p2_collision::point_zone(model, eye.into()), planes);
        }
    }
    let far = &far_walks[..far_used];
    if crate::world::world_pass::audit_enabled() && filled.reported.is_none_or(|at| at.elapsed().as_secs() >= 1) {
        filled.reported = Some(std::time::Instant::now());
        let stats = |view: &VisibleZones| (view.portal_tests(), view.opened(), view.reached_words().iter().map(|word| word.count_ones()).sum::<u32>());
        let children: Vec<_> = far.iter().map(|walk| stats(&walk.visible)).collect();
        bevy::log::info!("portal visibility (portal visits, volumes, reached zones): main {:?}, far {children:?}, loading {holding}", stats(seen));
    }
    let child_origin = child_volumes.as_ref().map(|_| shown.origin);
    let repack = far_changed || child_origin != filled.child_origin;
    filled.child_origin = child_origin;
    if let Some(volumes) = child_volumes.as_mut()
        && (repack || volumes.is_changed() || volumes.0.len() != far.len())
    {
        let children = &mut filled.children;
        children.resize_with(far.len(), WorldZoneVolumes::default);
        for (held, walk) in children.iter_mut().zip(far) {
            held.fill(&walk.visible, shown.origin);
        }
        if volumes.0 != *children {
            std::mem::swap(&mut volumes.0, children);
        }
    }
    let mut seen_bits = seen.reached_words();
    for walk in far {
        for (word, child) in seen_bits.iter_mut().zip(walk.visible.reached_words()) {
            *word |= child;
        }
    }
    world_seen.set_if_neq(WorldSeenZones(seen_bits));
    let sun = eye_seen.filter(|_| suns.iter().any(|casts| casts.0)).zip(settings.as_deref().map(sun_caster_reach));
    let caster = RenderLayers::layer(CASTER_LAYER);
    let cached_caster = RenderLayers::layer(STATIC_CASTER_LAYER);
    culled.par_iter_mut().for_each(|(root, zone, mut visibility, children, within, unseen_caster)| {
        let forced = forced_shown(zone.only_from.as_deref(), view_zone);
        let near = within.is_none_or(|within| eye_seen.is_none_or(|eye| in_reach(eye, zone, within.0)));
        let seen = forced && near && zone.zones.iter().any(|&z| {
            if Some(z) == shown.sky_zone {
                return true;
            }
            let reached = seen_bits[usize::from(z >> 5)] & (1 << (z & 31)) != 0;
            reached && (seen.sees(z, zone.min.into(), zone.max.into()) || far.iter().any(|walk| walk.visible.sees(z, zone.min.into(), zone.max.into())))
        });
        let drawn = seen || (forced && sun.is_some_and(|(eye, reach)| {
            let reaches = sun_reaches(eye, reach, zone);
            let casts = |entity| layers.get(entity).is_ok_and(|layer| layer.intersects(&cached_caster) || (reaches && layer.intersects(&caster)));
            casts(root) || children.is_some_and(|children| children.iter().copied().any(casts))
        }));
        let casts_unseen = drawn && !seen;
        if casts_unseen || unseen_caster {
            changes.scope(|local| {
                if casts_unseen != unseen_caster {
                    local.flips.push((root, casts_unseen));
                }
                if casts_unseen {
                    local.shadows.push(root);
                }
            });
        }
        visibility.set_if_neq(if drawn { Visibility::Inherited } else { Visibility::Hidden });
    });
    for local in changes.iter_mut() {
        shadow_only.0.extend(local.shadows.drain(..));
    }
    for (root, casts_unseen) in changes.iter_mut().flat_map(|local| local.flips.drain(..)) {
        commands.entity(root).queue_silenced(move |mut entity: bevy::ecs::world::EntityWorldMut| {
            if casts_unseen {
                entity.insert(CastsUnseen);
            } else {
                entity.remove::<CastsUnseen>();
            }
            let (from, to) = if casts_unseen { (0, UNSEEN_LAYER) } else { (UNSEEN_LAYER, 0) };
            entity.world_scope(|world| move_draws(world, root, from, to));
        });
    }
}

#[derive(Component)]
pub(super) struct CastsUnseen;

pub(super) fn attachments_with_their_base(
    mut commands: Commands,
    models: Query<(Entity, &ActorModel)>,
    shown: Query<(&Visibility, Has<CastsUnseen>), With<ActorModel>>,
    attached: Query<(Entity, bevy::ecs::change_detection::Ref<FollowBone>, Option<&RenderLayers>, Option<&BaseModel>)>,
    spawned: Query<(), Added<ActorModel>>,
) {
    let retry = !spawned.is_empty();
    let mut by_actor: Option<(FxHashMap<ObjectId, Entity>, FxHashMap<ObjectId, ObjectId>)> = None;
    for (entity, follow, layers, base) in &attached {
        let known = base.filter(|_| !follow.is_changed()).map(|base| base.0).filter(|found| match found {
            Some(model) => shown.contains(*model),
            None => !retry,
        });
        let model = known.unwrap_or_else(|| {
            let (by_actor, bases) = by_actor.get_or_insert_with(|| {
                let mut bases = FxHashMap::default();
                for (_, other, ..) in &attached {
                    bases.entry(other.actor).or_insert(other.base);
                }
                (models.iter().map(|(entity, model)| (model.0, entity)).collect(), bases)
            });
            let mut on = follow.base;
            let mut found = by_actor.get(&on).copied();
            for _ in 0..4 {
                let Some(&under) = bases.get(&on) else { break };
                on = under;
                found = by_actor.get(&on).copied().or(found);
            }
            commands.entity(entity).insert(BaseModel(found));
            found
        });
        let unseen = model.and_then(|model| shown.get(model).ok()).is_some_and(|(visibility, casts_unseen)| *visibility == Visibility::Hidden || casts_unseen);
        let (from, to) = if unseen { (0, UNSEEN_LAYER) } else { (UNSEEN_LAYER, 0) };
        if layers.map_or(from == 0, |layers| layers.intersects(&RenderLayers::layer(from))) {
            commands.entity(entity).insert(layers.cloned().unwrap_or_default().without(from).with(to));
        }
    }
}

pub(super) fn move_draws(world: &mut bevy::ecs::world::World, root: Entity, from: usize, to: usize) {
    let mut draws = vec![root];
    let mut next = 0;
    while let Some(&draw) = draws.get(next) {
        next += 1;
        if let Some(children) = world.get::<Children>(draw) {
            draws.extend(children.iter().copied());
        }
        let unlayered = || world.get::<Mesh3d>(draw).map(|_| RenderLayers::default());
        let Some(layers) = world.get::<RenderLayers>(draw).cloned().or_else(unlayered) else { continue };
        if layers.intersects(&RenderLayers::layer(from)) {
            world.entity_mut(draw).insert(layers.without(from).with(to));
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn layers_by_zone(
    mut commands: Commands,
    shown: Res<ShownScene>,
    changed: Query<Entity, (Or<(With<ActorModel>, With<LayeredByZone>)>, Changed<ZoneCulled>)>,
    joined: Query<Entity, (Or<(Changed<ChildOf>, Added<Mesh3d>)>, Or<(With<Mesh3d>, With<RenderLayers>)>)>,
    parents: Query<&ChildOf>,
    roots: Query<(&ZoneCulled, Has<CastsUnseen>), Or<(With<ActorModel>, With<LayeredByZone>)>>,
    children: Query<&Children>,
    layers: Query<(Option<&RenderLayers>, Has<Mesh3d>, Has<InSky>)>,
) {
    let joined = joined.iter().flat_map(|entity| parents.iter_ancestors(entity)).filter(|&root| roots.contains(root));
    let dirty: EntityHashSet = changed.iter().chain(joined).collect();
    let scene = RenderLayers::layer(0).with(SKY_LAYER).with(UNSEEN_LAYER);
    for root in dirty {
        let Ok((zone, unseen)) = roots.get(root) else { continue };
        let world_layer = if unseen { UNSEEN_LAYER } else { 0 };
        let (in_sky, in_world) = sky_and_world(&zone.zones, shown.sky_zone);
        for draw in children.iter_descendants(root) {
            let (now, was_in_sky) = match layers.get(draw) {
                Ok((Some(now), _, was_in_sky)) => (now.clone(), was_in_sky),
                Ok((None, true, was_in_sky)) => (RenderLayers::default(), was_in_sky),
                _ => continue,
            };
            if !now.intersects(&scene) && !was_in_sky {
                continue;
            }
            let mut next = now.clone().without(0).without(UNSEEN_LAYER).without(SKY_LAYER);
            if in_world {
                next = next.with(world_layer);
            }
            if next != now {
                commands.entity(draw).insert(next);
            }
            if in_sky && !was_in_sky {
                commands.entity(draw).insert(InSky);
            } else if !in_sky && was_in_sky {
                commands.entity(draw).remove::<InSky>();
            }
        }
    }
}

pub(super) fn forced_shown(only_from: Option<&[u8]>, view_zone: Option<u8>) -> bool {
    only_from.is_none_or(|zones| view_zone.is_none_or(|view| zones.contains(&view)))
}

pub(super) fn sun_reaches(eye: [f32; 3], reach: f32, zone: &ZoneCulled) -> bool {
    let gap = |k: usize| eye[k].max(zone.min[k]).min(zone.max[k]) - eye[k];
    gap(0).powi(2) + gap(1).powi(2) + gap(2).powi(2) <= reach * reach
}

#[derive(Component)]
pub struct SeenWithin(pub f32);

fn in_reach(eye: [f32; 3], zone: &ZoneCulled, within: f32) -> bool {
    let mid = |axis: usize| 0.5 * (zone.min[axis] + zone.max[axis]);
    let d = [eye[0] - mid(0), eye[1] - mid(1), eye[2] - mid(2)];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= within * within
}

#[derive(Component, Clone, Copy)]
pub struct NoSunCast;

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/view/zone_culling.rs"]
mod tests;
