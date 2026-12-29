use bevy::asset::{AssetId, UntypedAssetId};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::ecs::prelude::{Added, Changed, Component, DetectChanges, Entity, Local, Or, Query, RemovedComponents, Res, ResMut, Resource, With, Without};
use bevy::ecs::system::SystemParam;
use bevy::image::Image;
use bevy::material::AlphaMode;
use bevy::math::Vec3;
use bevy::time::{Real, Time};
use bevy::mesh::Mesh3d;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::RenderApp;
use bevy::transform::components::{GlobalTransform, Transform};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{Lamp, LampAtlas, Placed};
use super::mover_pick::{lit_lamps, strongest_lamp, world_min_max};
use super::movers::{MoverCaster, SectionCasts, SectionChanges};
use crate::modern::{PROP_WAKE_RADIANS, PROP_WAKE_UNITS};
use crate::world::components::{FollowActor, FollowBone, RESTING_PROP_LAYER, StaticActor, StaticMeshLod, SunCasts, SunShadow};

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct RestingProps(pub(super) Vec<RestingProp>);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RestingProp {
    pub(super) entity: Entity,
    pub(super) caster: MoverCaster,
    pub(super) center: Vec3,
    pub(super) half: Vec3,
    pub(super) light: PropLight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PropLight {
    pub(super) lamp: Option<u32>,
    pub(super) sun: bool,
}

fn casts_at_rest(level: Option<usize>, hidden: bool, actor_shown: bool) -> bool {
    match level {
        Some(level) => level == 0 && actor_shown,
        None => !hidden,
    }
}

/// A prop at rest casts from where it was listed, so physics jitter under the wake distance does not redraw every
/// lamp face it touches each frame.
fn at_rest(listed: &GlobalTransform, now: &GlobalTransform) -> bool {
    listed.translation().distance(now.translation()) <= PROP_WAKE_UNITS && listed.rotation().angle_between(now.rotation()) <= PROP_WAKE_RADIANS
}
fn drained<T: Component>(removed: &mut RemovedComponents<T>, follower: &impl Fn(Entity) -> bool) -> bool {
    removed.read().fold(false, |any, entity| any | follower(entity))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PropChange {
    Added,
    Removed,
    Moved,
    Lamp,
    Mesh,
    Cut,
}

impl PropChange {
    const ALL: [Self; 6] = [Self::Added, Self::Removed, Self::Moved, Self::Lamp, Self::Mesh, Self::Cut];

    fn name(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Moved => "moved",
            Self::Lamp => "lamp",
            Self::Mesh => "mesh",
            Self::Cut => "cut",
        }
    }

    fn of(was: &RestingProp, now: &RestingProp) -> Option<Self> {
        if was.caster.mesh != now.caster.mesh {
            Some(Self::Mesh)
        } else if was.caster.world_from_mesh != now.caster.world_from_mesh {
            Some(Self::Moved)
        } else if was.light != now.light {
            Some(Self::Lamp)
        } else if was.caster.cut != now.caster.cut {
            Some(Self::Cut)
        } else {
            None
        }
    }
}

#[derive(Default)]
pub(super) struct RestingLog {
    since: f32,
    listed: u32,
    changed: u32,
    kinds: [u32; PropChange::ALL.len()],
    farthest: f32,
    by_prop: FxHashMap<Entity, (PropChange, u32, Vec3, Option<u32>)>,
}

impl RestingLog {
    fn compare(&mut self, was: &[RestingProp], now: &[RestingProp], actor_of: impl Fn(Entity) -> Option<u32>) {
        self.listed += 1;
        let mut changed = false;
        let mut note = |log: &mut Self, prop: &RestingProp, kind: PropChange| {
            changed = true;
            log.kinds[PropChange::ALL.iter().position(|&at| at == kind).unwrap_or(0)] += 1;
            log.by_prop.entry(prop.entity).or_insert((kind, 0, prop.center, actor_of(prop.entity))).1 += 1;
        };
        let (mut a, mut b) = (was.iter().peekable(), now.iter().peekable());
        loop {
            match (a.peek(), b.peek()) {
                (Some(old), Some(new)) if old.entity == new.entity => {
                    if let Some(kind) = PropChange::of(old, new) {
                        self.farthest = self.farthest.max(old.caster.world_from_mesh.w_axis.distance(new.caster.world_from_mesh.w_axis));
                        note(self, new, kind);
                    }
                    a.next();
                    b.next();
                }
                (Some(old), Some(new)) if old.entity < new.entity => {
                    note(self, old, PropChange::Removed);
                    a.next();
                }
                (_, Some(new)) => {
                    note(self, new, PropChange::Added);
                    b.next();
                }
                (Some(old), None) => {
                    note(self, old, PropChange::Removed);
                    a.next();
                }
                (None, None) => break,
            }
        }
        self.changed += u32::from(changed);
    }

    const EXAMPLES: usize = 5;

    fn report(&mut self, delta: f32) {
        self.since += delta;
        if self.since < 1.0 {
            return;
        }
        let kinds: Vec<String> = PropChange::ALL.iter().zip(self.kinds).filter(|(_, count)| *count > 0).map(|(kind, count)| format!("{} {count}", kind.name())).collect();
        let mut props: Vec<_> = self.by_prop.iter().collect();
        props.sort_unstable_by_key(|(_, (.., count, _, _))| std::cmp::Reverse(*count));
        let examples: Vec<String> = props
            .iter()
            .take(Self::EXAMPLES)
            .map(|(entity, (kind, count, at, actor))| format!("{entity} actor {actor:?} {} x{count} at ({:.0}, {:.0}, {:.0})", kind.name(), at.x, at.y, at.z))
            .collect();
        bevy::log::info!(
            "still props: listed {} times, changed {} times; changes: {}; most moved {:.4}; {} props changed, most often: {}",
            self.listed,
            self.changed,
            kinds.join(", "),
            self.farthest,
            self.by_prop.len(),
            examples.join("; ")
        );
        *self = Self::default();
    }
}
#[derive(SystemParam)]
pub(super) struct RestingChanges<'w, 's> {
    changed: Query<
        'w,
        's,
        (),
        (
            Or<(With<FollowActor>, With<FollowBone>)>,
            Without<StaticActor>,
            Without<SkinnedMesh>,
            Or<(Changed<Mesh3d>, Changed<Aabb>, Changed<RenderLayers>, Changed<Visibility>, Changed<FollowActor>, Changed<FollowBone>, Changed<StaticMeshLod>)>,
        ),
    >,
    moved: Query<'w, 's, (Entity, &'static RenderLayers, &'static GlobalTransform), (Or<(With<FollowActor>, With<FollowBone>)>, Without<StaticActor>, Without<SkinnedMesh>, Changed<GlobalTransform>)>,
    joined: Query<'w, 's, (), (Or<(With<FollowActor>, With<FollowBone>)>, Or<(Added<StaticActor>, Added<SkinnedMesh>)>)>,
    taken: (
        RemovedComponents<'w, 's, Mesh3d>,
        RemovedComponents<'w, 's, Aabb>,
        RemovedComponents<'w, 's, RenderLayers>,
        RemovedComponents<'w, 's, Visibility>,
        RemovedComponents<'w, 's, FollowActor>,
        RemovedComponents<'w, 's, FollowBone>,
        RemovedComponents<'w, 's, StaticMeshLod>,
        RemovedComponents<'w, 's, StaticActor>,
        RemovedComponents<'w, 's, SkinnedMesh>,
    ),
    materials: SectionChanges<'w, 's>,
}

impl RestingChanges<'_, '_> {
    fn any(&mut self, resting: &RenderLayers, used: &FxHashMap<UntypedAssetId, Option<(AlphaMode, Option<AssetId<Image>>)>>, follower: &impl Fn(Entity) -> bool, poses: &FxHashMap<Entity, GlobalTransform>) -> bool {
        let (mesh, aabb, layer, seen, actor, bone, lod, fixed, skinned) = &mut self.taken;
        let taken = [
            drained(mesh, follower),
            drained(aabb, follower),
            drained(layer, follower),
            drained(seen, follower),
            drained(actor, follower),
            drained(bone, follower),
            drained(lod, follower),
            drained(fixed, follower),
            drained(skinned, follower),
        ]
        .contains(&true);
        let moved = self.moved.iter().any(|(entity, layers, placed)| layers.intersects(resting) && !poses.get(&entity).is_some_and(|pose| at_rest(pose, placed)));
        taken | self.materials.any(used, follower) | moved | !self.changed.is_empty() | !self.joined.is_empty()
    }
}

#[expect(clippy::type_complexity, reason = "a Bevy query")]
pub(super) fn list_resting_props(
    meshes: Query<
        (Entity, &Mesh3d, &Aabb, &GlobalTransform, &RenderLayers, Option<&Visibility>, Option<&FollowActor>, Option<&StaticMeshLod>),
        (Or<(With<FollowActor>, With<FollowBone>)>, Without<StaticActor>, Without<SkinnedMesh>),
    >,
    section_casts: SectionCasts,
    mut changes: RestingChanges,
    mut held: ResMut<RestingProps>,
    (mut next, mut used, mut walked, mut listed_sun): (Local<Vec<RestingProp>>, Local<FxHashMap<UntypedAssetId, Option<(AlphaMode, Option<AssetId<Image>>)>>>, Local<FxHashSet<Entity>>, Local<Option<Vec3>>),
    (atlas, suns, lamps): (Res<LampAtlas>, Query<(&GlobalTransform, &SunCasts), With<SunShadow>>, Query<(&Transform, &Placed), With<Lamp>>),
    (time, mut log, mut poses): (Res<Time<Real>>, Local<RestingLog>, Local<FxHashMap<Entity, GlobalTransform>>),
) {
    log.report(time.delta_secs());
    let resting = RenderLayers::layer(RESTING_PROP_LAYER);
    let toward_sun = suns.iter().filter(|_| atlas.image.is_some()).find(|(_, casts)| casts.0).map(|(place, _)| place.back().as_vec3()).filter(|toward| toward.y > 0.0);
    let sun_moved = std::mem::replace(&mut *listed_sun, toward_sun) != toward_sun;
    if !changes.any(&resting, &used, &|entity| walked.contains(&entity) || meshes.contains(entity), &poses) && !atlas.is_changed() && !sun_moved {
        return;
    }
    let lit = lit_lamps(lamps.iter());
    let light_of = |center: Vec3, half: Vec3| PropLight { lamp: atlas.bake.as_ref().and_then(|bake| strongest_lamp(bake, &lit, center - half, center + half)), sun: toward_sun.is_some() };
    walked.clear();
    walked.extend(meshes.iter().map(|(entity, ..)| entity));
    let hidden = |seen: Option<&Visibility>| seen == Some(&Visibility::Hidden);
    let shown: FxHashSet<_> = meshes.iter().filter(|&(.., seen, _, lod)| lod.is_some() && !hidden(seen)).filter_map(|(.., follow, _)| Some(follow?.actor)).collect();
    next.clear();
    used.clear();
    let mut kept = FxHashMap::default();
    for (entity, mesh, aabb, placed, layers, seen, follow, lod) in &meshes {
        let actor_shown = follow.is_some_and(|follow| shown.contains(&follow.actor));
        if !layers.intersects(&resting) || !casts_at_rest(lod.map(|lod| lod.level), hidden(seen), actor_shown) {
            continue;
        }
        used.extend(section_casts.materials(entity));
        let Some(cut) = section_casts.of(entity) else { continue };
        let placed = poses.get(&entity).copied().filter(|pose| at_rest(pose, placed)).unwrap_or(*placed);
        kept.insert(entity, placed);
        let (min, max) = world_min_max(aabb, &placed);
        let caster = MoverCaster { mesh: mesh.0.id(), world_from_mesh: placed.to_matrix(), joints: None, mover: 0, cut };
        let (center, half) = ((min + max) * 0.5, (max - min) * 0.5);
        next.push(RestingProp { entity, caster, center, half, light: light_of(center, half) });
    }
    *poses = kept;
    next.sort_unstable_by_key(|prop| prop.entity);
    log.compare(&held.0, &next, |entity| meshes.get(entity).ok().and_then(|(.., follow, _)| follow).map(|follow| follow.actor.0));
    if held.0 != *next {
        std::mem::swap(&mut held.0, &mut next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resting_lod_tracks_skin_overrides_on_the_original_section() {
        use bevy::asset::Assets;
        use bevy::ecs::world::World;
        use bevy::pbr::{MeshMaterial3d, StandardMaterial};

        let mut world = World::new();
        world.init_resource::<LampAtlas>();
        world.init_resource::<RestingProps>();
        world.init_resource::<Time<Real>>();
        let mut images = Assets::<Image>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let [original, replacement] = [(); 2].map(|()| images.add(Image::default()));
        let [first, second, glass] = [(original.clone(), AlphaMode::Mask(0.25)), (replacement.clone(), AlphaMode::Mask(0.75)), (original.clone(), AlphaMode::Blend)]
            .map(|(image, alpha_mode)| materials.add(StandardMaterial { base_color_texture: Some(image), alpha_mode, ..Default::default() }));
        world.insert_resource(materials);
        let follow = FollowActor { actor: p2_handoff::ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
        let [near, far] = [0, 1].map(|level| world.spawn((
            Mesh3d::default(), MeshMaterial3d(first.clone()), follow, Aabb::default(), GlobalTransform::default(),
            RenderLayers::layer(RESTING_PROP_LAYER), StaticMeshLod { entries: [(500.0, 1)].into(), level },
        )).id());
        let system = world.register_system(list_resting_props);
        let mut check = |distance: f32, skin, expected: Option<(AssetId<Image>, f32)>| {
            for entity in [near, far] {
                let drawn = world.get::<StaticMeshLod>(entity).unwrap().drawn_at(Some(distance));
                let visibility = if drawn { Visibility::Inherited } else { Visibility::Hidden };
                if world.get::<Visibility>(entity) != Some(&visibility) {
                    world.entity_mut(entity).insert(visibility);
                }
            }
            world.entity_mut(near).insert(MeshMaterial3d::<StandardMaterial>(skin));
            world.run_system(system).unwrap();
            let held = &world.resource::<RestingProps>().0;
            assert_eq!(held.iter().map(|prop| (prop.entity, prop.caster.cut)).collect::<Vec<_>>(), expected.map(|cut| (near, Some(cut))).into_iter().collect::<Vec<_>>());
        };
        check(499.0, first.clone(), Some((original.id(), 0.25)));
        check(500.0, second, Some((replacement.id(), 0.75)));
        check(501.0, glass, None);
        check(499.0, first, Some((original.id(), 0.25)));
    }

    #[test]
    fn a_model_with_lod_levels_casts_from_its_own_mesh_while_any_level_is_shown() {
        assert!(casts_at_rest(None, false, false) && !casts_at_rest(None, true, false));
        assert!(casts_at_rest(Some(0), true, true), "its own mesh casts while the eye's distance shows a coarser level");
        assert!(!casts_at_rest(Some(1), false, true), "a coarser level never casts");
        assert!(!casts_at_rest(Some(0), true, false), "a hidden actor casts nothing");
    }

    #[test]
    fn a_prop_jittering_under_the_wake_distance_stays_where_it_was_listed() {
        use bevy::math::Quat;
        let listed = GlobalTransform::from_xyz(100.0, 0.0, 0.0);
        let jittered = GlobalTransform::from(Transform::from_xyz(100.0 + PROP_WAKE_UNITS * 0.5, 0.0, 0.0).with_rotation(Quat::from_rotation_y(PROP_WAKE_RADIANS * 0.5)));
        assert!(at_rest(&listed, &jittered));
        assert!(!at_rest(&listed, &GlobalTransform::from_xyz(100.0 + PROP_WAKE_UNITS * 2.0, 0.0, 0.0)));
        assert!(!at_rest(&listed, &GlobalTransform::from(Transform::from_xyz(100.0, 0.0, 0.0).with_rotation(Quat::from_rotation_y(PROP_WAKE_RADIANS * 2.0)))));
    }
}
