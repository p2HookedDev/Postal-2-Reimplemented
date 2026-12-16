use super::*;
use super::sky_copies::InSky;
use super::child_scenes::{ChildSight, MAX_CHILD_SCENES, PortalViews, far_walk_view, portal_eye, shows_to};

use bevy::camera::visibility::ViewVisibility;
use bevy::light::ClusteredDecal;
use p2_host::trace_sink::{self, NoteKind};

use crate::world::components::SunCasts;
use crate::modern::sun_caster_reach;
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

pub(super) fn follower_zones(
    mut commands: Commands,
    collision: Res<LevelCollision>,
    moved: Query<&ChildOf, (With<FollowActor>, Or<(Changed<Transform>, Changed<Aabb>)>)>,
    mut roots: Query<(&Children, Option<&mut ZoneCulled>), With<ActorModel>>,
    sections: Query<(&Transform, &Aabb, Has<crate::effects::sprites::SpriteLook>), With<FollowActor>>,
) {
    let model = collision.model();
    let Some(model) = model.filter(|model| !model.leaves.is_empty()) else { return };
    let dirty: EntityHashSet = moved.iter().map(ChildOf::parent).collect();
    for root in dirty {
        let Ok((children, culled)) = roots.get_mut(root) else { continue };
        let corners = children.iter().filter_map(|&child| sections.get(child).ok()).flat_map(|(transform, aabb, sprite)| {
            let (center, half) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
            let any_facing = (half * transform.scale).length();
            (0..8).map(move |i| {
                let sign = Vec3::new([-1.0, 1.0][i & 1], [-1.0, 1.0][(i >> 1) & 1], [-1.0, 1.0][i >> 2]);
                to_bevy(if sprite { transform.translation + sign * any_facing } else { transform.transform_point(center + sign * half) })
            })
        });
        let Some((min, max)) = points_box(corners) else { continue };
        if culled.as_ref().is_some_and(|zone| zone.min == min && zone.max == max) {
            continue;
        }
        let zones = p2_collision::box_zones(model, min.into(), max.into());
        match culled {
            Some(mut culled) if culled.zones == zones && culled.only_from.is_none() => {
                let held = culled.bypass_change_detection();
                (held.min, held.max) = (min, max);
            }
            Some(mut culled) => *culled = ZoneCulled { zones, min, max, only_from: None },
            None => {
                commands.entity(root).insert(ZoneCulled { zones, min, max, only_from: None });
            }
        }
    }
}

fn decal_zones(
    mut commands: Commands,
    shown: Res<ShownScene>,
    collision: Res<LevelCollision>,
    mut decals: Query<(Entity, &Transform, Option<&Children>, Option<&mut ZoneCulled>), (With<ClusteredDecal>, Without<ChildOf>, Or<(Changed<Transform>, Without<ZoneCulled>)>)>,
    pieces: Query<&Transform, (With<ClusteredDecal>, With<ChildOf>)>,
    in_view: Query<&ViewVisibility, With<ClusteredDecal>>,
) {
    if trace_sink::is_collecting() {
        trace_sink::counter(DECALS_IN_VIEW, in_view.iter().filter(|seen| seen.get()).count() as f64);
    }
    let Some(model) = collision.model().filter(|model| !model.leaves.is_empty()) else { return };
    let origin = shown.origin;
    for (entity, placed, children, culled) in &mut decals {
        let boxes = std::iter::once(*placed).chain(children.into_iter().flatten().filter_map(|&child| pieces.get(child).ok()).map(|piece| placed.mul_transform(*piece)));
        let corners = boxes.flat_map(|placed| {
            (0..8).map(move |i| {
                let sign = Vec3::new([-0.5, 0.5][i & 1], [-0.5, 0.5][(i >> 1) & 1], [-0.5, 0.5][i >> 2]);
                to_bevy(placed.transform_point(sign) - origin)
            })
        });
        let Some((min, max)) = points_box(corners) else { continue };
        if culled.as_ref().is_some_and(|held| (0..3).all(|k| held.min[k] <= min[k] && max[k] <= held.max[k])) {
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

/// Whether the main view's walk reached a sky backdrop surface this frame; retail makes its sky scene only then.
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

#[derive(Default)]
struct FilledVolumes {
    main: WorldZoneVolumes,
    children: Vec<WorldZoneVolumes>,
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
    mut walk: bevy::ecs::system::Local<VisibleZones>,
    mut only_shadows: bevy::ecs::system::Local<bevy::utils::Parallel<Vec<Entity>>>,
    (scenes, mut child_sight, mut far_walks, mut zone_volumes, portal_views, main): (
        Query<(Entity, &ChildScene)>,
        Option<ResMut<ChildSight>>,
        bevy::ecs::system::Local<Vec<VisibleZones>>,
        Option<ResMut<WorldZoneVolumes>>,
        Option<Res<PortalViews>>,
        Option<Res<MainView>>,
    ),
    (mut child_volumes, mut backdrop_seen, mut backdrops, mut filled): (Option<ResMut<ChildZoneVolumes>>, Option<ResMut<BackdropSeen>>, bevy::ecs::system::Local<Backdrops>, bevy::ecs::system::Local<FilledVolumes>),
) {
    shadow_only.0.clear();
    let model = collision.model();
    let view_zone = model.as_ref().zip(cameras.iter().next()).map(|(model, (transform, _))| {
        p2_collision::point_zone(model, to_bevy(transform.translation - shown.origin).into())
    });
    let mut eye_seen = None;
    let all = VisibleZones::default();
    let seen = match (&shown.portals, cameras.iter().next(), view_zone) {
        (Some(portals), Some((transform, projection)), Some(zone)) => {
            let eye = to_bevy(transform.translation - shown.origin);
            let view = walk_view(transform, projection, shown.origin);
            eye_seen = Some(eye);
            portals.visible(eye.into(), zone, &view, &mut walk);
            &*walk
        }
        _ => &all,
    };
    trace_sink::counter(PORTAL_VOLUMES, seen.opened() as f64);
    if let Some(volumes) = zone_volumes.as_mut() {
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
    if let Some(sight) = child_sight.as_mut()
        && !(sight.0.is_empty() && scenes.is_empty())
    {
        sight.0.clear();
        if let (Some(zone_portals), Some((transform, projection))) = (&shown.portals, cameras.iter().next()) {
            let frustum = projection.compute_frustum(&GlobalTransform::from(*transform));
            let mut nearest: Vec<(f32, Entity)> = scenes
                .iter()
                .filter(|(_, scene)| {
                    let Some((min, max)) = points_box([scene.min, scene.max].map(|corner| to_bevy(corner - shown.origin))) else { return false };
                    let (min, max) = (min.map(|v| v - CHILD_SCENE_SLACK), max.map(|v| v + CHILD_SCENE_SLACK));
                    seen.sees(scene.zone, min.into(), max.into()) && shows_to(scene, transform, shown.origin) && frustum.intersects_obb_identity(&Aabb::from_min_max(scene.min, scene.max))
                })
                .map(|(entity, scene)| (transform.translation.distance_squared((scene.min + scene.max) / 2.0), entity))
                .collect();
            nearest.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let room = MAX_CHILD_SCENES - usize::from(shown.sky_zone.is_some());
            for (_, entity) in nearest.into_iter().take(room) {
                let Ok((_, scene)) = scenes.get(entity) else { continue };
                sight.0.push(entity);
                let (eye, planes) = far_walk_view(scene, transform, projection, shown.origin);
                if far_walks.len() == far_used {
                    far_walks.push(VisibleZones::default());
                }
                zone_portals.visible(eye, scene.far_zone, &planes, &mut far_walks[far_used]);
                far_used += 1;
            }
        }
    }
    let portal_area = main.as_deref().and_then(MainView::bevy_viewport);
    if let (Some(zone_portals), Some(model), Some(area), Some(views)) = (&shown.portals, model, portal_area, portal_views.as_deref()) {
        for portal in &views.0 {
            let Some((placed, lens, _)) = portal_eye(portal, shown.origin, &area) else { continue };
            let eye = to_bevy(placed.translation - shown.origin);
            let planes = walk_view(&placed, &Projection::Perspective(lens), shown.origin);
            if far_walks.len() == far_used {
                far_walks.push(VisibleZones::default());
            }
            zone_portals.visible(eye.into(), p2_collision::point_zone(model, eye.into()), &planes, &mut far_walks[far_used]);
            far_used += 1;
        }
    }
    let far = &far_walks[..far_used];
    if let Some(volumes) = child_volumes.as_mut() {
        let children = &mut filled.children;
        children.resize_with(far.len(), WorldZoneVolumes::default);
        for (held, walk) in children.iter_mut().zip(far) {
            held.fill(walk, shown.origin);
        }
        if volumes.0 != *children {
            std::mem::swap(&mut volumes.0, children);
        }
    }
    let mut seen_bits = [0u32; 8];
    for zone in 0..=u8::MAX {
        if seen.reached(zone) || far.iter().any(|walk| walk.reached(zone)) {
            seen_bits[usize::from(zone >> 5)] |= 1 << (zone & 31);
        }
    }
    world_seen.set_if_neq(WorldSeenZones(seen_bits));
    let sun = eye_seen.filter(|_| suns.iter().any(|casts| casts.0)).zip(settings.as_deref().map(sun_caster_reach));
    let caster = RenderLayers::layer(CASTER_LAYER);
    let cached_caster = RenderLayers::layer(STATIC_CASTER_LAYER);
    let unseen_flips = std::sync::Mutex::new(Vec::new());
    culled.par_iter_mut().for_each(|(root, zone, mut visibility, children, within, unseen_caster)| {
        let forced = forced_shown(zone.only_from.as_deref(), view_zone);
        let near = within.is_none_or(|within| eye_seen.is_none_or(|eye| in_reach(eye, zone, within.0)));
        let seen = forced && near && zone.zones.iter().any(|&z| Some(z) == shown.sky_zone || seen.sees(z, zone.min.into(), zone.max.into()) || far.iter().any(|walk| walk.sees(z, zone.min.into(), zone.max.into())));
        let own = layers.get(root).ok();
        let casts_on = |layer: &RenderLayers| {
            own.is_some_and(|own| own.intersects(layer)) || children.is_some_and(|children| children.iter().any(|&child| layers.get(child).is_ok_and(|l| l.intersects(layer))))
        };
        let drawn = seen || (forced && sun.is_some_and(|(eye, reach)| casts_on(&cached_caster) || (sun_reaches(eye, reach, zone) && casts_on(&caster))));
        let casts_unseen = drawn && !seen;
        if casts_unseen != unseen_caster
            && let Ok(mut flips) = unseen_flips.lock()
        {
            flips.push((root, casts_unseen));
        }
        if casts_unseen {
            only_shadows.scope(|roots| roots.push(root));
        }
        visibility.set_if_neq(if drawn { Visibility::Inherited } else { Visibility::Hidden });
    });
    for roots in only_shadows.iter_mut() {
        shadow_only.0.extend(roots.drain(..));
    }
    for (root, casts_unseen) in unseen_flips.into_inner().unwrap_or_default() {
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
            // The outermost model up the chain: a hat on a head that is a model of its own still goes with the body,
            // so they make one mover with one shadow.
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
    joined: Query<Entity, (Or<(Added<ChildOf>, Added<Mesh3d>)>, Or<(With<Mesh3d>, With<RenderLayers>)>)>,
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

#[derive(Component)]
pub struct NoSunCast;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_is_measured_to_the_middle_of_the_box() {
        let zone = ZoneCulled { zones: Vec::new(), min: [90.0, 0.0, 0.0], max: [110.0, 0.0, 0.0], only_from: None };
        assert!(in_reach([0.0; 3], &zone, 100.0));
        assert!(!in_reach([0.0; 3], &zone, 99.0));
    }

    fn two_zone_collision() -> LevelCollision {
        use crate::world::level_collision::StaticCollision;
        let collision = StaticCollision {
            model: two_zone_model(),
            terrains: Vec::new(),
            meshes: Vec::new(),
            mesh_set: p2_collision::MeshSet::default(),
            solid_meshes: Vec::new(),
            solid_set: p2_collision::MeshSet::default(),
            lamp_casters: Vec::new(),
            lamp_masked: Vec::new(),
            fixtures: Vec::new(),
        };
        LevelCollision(Some(Arc::new(collision)))
    }

    #[test]
    fn a_box_moving_within_its_zones_leaves_them_unchanged() {
        let mut app = App::new();
        app.insert_resource(two_zone_collision());
        app.add_systems(Update, follower_zones);
        let follow = FollowActor { actor: ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
        let root = app.world_mut().spawn(ActorModel(follow.actor)).id();
        let aabb = Aabb::from_min_max(Vec3::splat(-10.0), Vec3::splat(10.0));
        let section = app.world_mut().spawn((follow, Transform::from_xyz(0.0, 50.0, 0.0), aabb, ChildOf(root))).id();
        let move_to = |app: &mut App, y: f32| {
            if let Some(mut transform) = app.world_mut().get_mut::<Transform>(section) {
                transform.translation.y = y;
            }
            app.update();
        };
        let changed = |app: &App| app.world().entity(root).get_change_ticks::<ZoneCulled>().map(|ticks| ticks.changed);
        let held = |app: &App| app.world().get::<ZoneCulled>(root).map(|zone| (zone.zones.clone(), zone.max));
        app.update();
        let (first, before) = (changed(&app), held(&app));
        move_to(&mut app, 51.0);
        let after = held(&app);
        assert_eq!(changed(&app), first);
        assert_eq!(after.as_ref().map(|(zones, _)| zones), before.as_ref().map(|(zones, _)| zones));
        assert_ne!(after.map(|(_, max)| max), before.map(|(_, max)| max), "the box follows");
        move_to(&mut app, -50.0);
        assert_ne!(changed(&app), first);
    }

    #[test]
    fn a_decal_takes_the_zones_of_its_grown_box_and_keeps_them_while_inside_it() {
        let mut app = App::new();
        app.insert_resource(two_zone_collision()).insert_resource(ShownScene::default()).add_systems(Update, decal_zones);
        let decal = app.world_mut().spawn((ClusteredDecal::default(), Transform::from_xyz(0.0, 200.0, 0.0).with_scale(Vec3::splat(20.0)))).id();
        let place = |app: &mut App, y: f32| {
            if let Some(mut transform) = app.world_mut().get_mut::<Transform>(decal) {
                transform.translation.y = y;
            }
            app.update();
        };
        let held = |app: &App| app.world().get::<ZoneCulled>(decal).map(|zone| (zone.zones.clone(), zone.min));
        app.update();
        let first = held(&app).expect("the decal is zoned");
        assert_eq!(first.0.len(), 1);
        place(&mut app, 220.0);
        assert_eq!(held(&app), Some(first.clone()));
        place(&mut app, -200.0);
        let below = held(&app).expect("still zoned");
        assert_eq!(below.0.len(), 1);
        assert_ne!(below.0, first.0);
        place(&mut app, 0.0);
        assert_eq!(held(&app).map(|(zones, _)| zones.len()), Some(2));
    }

    #[test]
    fn a_projectors_pieces_widen_its_zones() {
        let mut app = App::new();
        app.insert_resource(two_zone_collision()).insert_resource(ShownScene::default()).add_systems(Update, decal_zones);
        let projector = app.world_mut().spawn((ClusteredDecal::default(), Transform::from_xyz(0.0, 200.0, 0.0).with_scale(Vec3::splat(20.0)))).id();
        app.world_mut().spawn((ClusteredDecal::default(), Transform::from_xyz(0.0, -20.0, 0.0), ChildOf(projector)));
        app.update();
        assert_eq!(app.world().get::<ZoneCulled>(projector).map(|zone| zone.zones.len()), Some(2));
    }

    #[test]
    fn a_backdrop_is_reached_from_its_front_unless_two_sided_or_zoneless() {
        let surface = Backdrop { plane: Plane::from([1.0, 0.0, 0.0, 0.0]), zones: [2, 1], from_behind: false, min: Vector::new(0.0, -1.0, -1.0), max: Vector::new(0.0, 1.0, 1.0) };
        let unwalked = VisibleZones::default();
        let [front, behind] = [10.0, -10.0].map(|x| Vector::new(x, 0.0, 0.0));
        assert!(surface.reached(front, Some(1), &unwalked));
        assert!(!surface.reached(behind, Some(2), &unwalked));
        assert!(surface.reached(behind, Some(0), &unwalked));
        assert!(Backdrop { from_behind: true, ..surface }.reached(behind, Some(2), &unwalked));
    }
}
