use super::*;
use std::collections::hash_map::Entry;

use bevy::camera::Projection;
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::math::Quat;
use bevy::transform::components::GlobalTransform;
use p2_assets::EDrawType;
use p2_render::world::level_collision::{LevelCollision, StaticCollision};
use p2_render::world::scene::ZoneCulled;
use p2_render::world::view::{BackdropSeen, ChildZoneVolumes, ShownScene};
use p2_render::world::world_pass::{WorldSeenZones, WorldZoneVolumes};
use p2_vm::{NameId, Value, ViewScene, classes};

const DT_NONE: u8 = 0;
const TOUCHING: f32 = 1.0;
const WHOLLY_INSIDE: f32 = -1.0;

/// What the views saw, for actors retail draws that no camera of ours drew.
pub(in crate::play) struct FrameSight {
    frustum: Frustum,
    origin: Vec3,
    volumes: Option<Arc<WorldZoneVolumes>>,
    child_volumes: Arc<[WorldZoneVolumes]>,
    reached: [u32; 8],
    sky: Option<(u8, Frustum)>,
    simulated: Arc<[ObjectId]>,
    level: Arc<StaticCollision>,
}

impl FrameSight {
    fn walked_to(&self, zone: u8) -> bool {
        self.reached[usize::from(zone >> 5)] & (1 << (zone & 31)) != 0
    }

    fn reaches(&self, zones: &[u8]) -> bool {
        zones.is_empty() || zones.iter().any(|&zone| self.sky.as_ref().is_some_and(|&(sky, _)| sky == zone) || self.walked_to(zone))
    }

    fn scene_box(&self, bounds: [Vector; 2]) -> [Vec3; 2] {
        bounds.map(|corner| Vec3::from(to_bevy(corner)) + self.origin)
    }

    fn sees(&self, zones: &[u8], bounds: [Vector; 2]) -> bool {
        let [low, high] = self.scene_box(bounds);
        if zones.is_empty() {
            return framed(&self.frustum, low, high);
        }
        zones.iter().any(|&zone| {
            self.sky.as_ref().is_some_and(|(sky, frustum)| *sky == zone && framed(frustum, low, high))
                || match &self.volumes {
                    Some(volumes) => in_view_volumes(volumes, zone, low, high),
                    None => self.walked_to(zone) && framed(&self.frustum, low, high),
                }
        })
    }

    /// A child walk without volumes sees every zone any walk reached, whole.
    fn child_sees(&self, zones: &[u8], bounds: [Vector; 2]) -> bool {
        let [low, high] = self.scene_box(bounds);
        self.child_volumes.iter().any(|volumes| zones.iter().any(|&zone| if volumes.sets.is_empty() { self.walked_to(zone) } else { in_view_volumes(volumes, zone, low, high) }))
    }
}

fn framed(frustum: &Frustum, low: Vec3, high: Vec3) -> bool {
    frustum.intersects_obb_identity(&Aabb::from_min_max(low, high))
}

/// The world cull's test: the box touches a view volume of the zone and lies wholly inside none of its occluders.
fn in_view_volumes(volumes: &WorldZoneVolumes, zone: u8, low: Vec3, high: Vec3) -> bool {
    let Some(&[first_volume, volume_count, first_occluder, occluder_count]) = volumes.sets.get(usize::from(zone)) else { return false };
    let (center, half) = ((low + high) * 0.5, (high - low) * 0.5);
    let planes = |set: u32| volumes.sets.get(set as usize).and_then(|&[first, count, ..]| volumes.planes.get(first as usize..(first + count) as usize)).unwrap_or_default();
    let kept = |set: u32, side: f32| planes(set).iter().all(|plane| plane.truncate().dot(center) + side * plane.truncate().abs().dot(half) + plane.w >= 0.0);
    (first_volume..first_volume + volume_count).any(|set| kept(set, TOUCHING)) && !(first_occluder..first_occluder + occluder_count).any(|set| kept(set, WHOLLY_INSIDE))
}

/// The sky zone is drawn as seen from the sky zone info's place, turned by its rotation and then the view's.
fn sky_eye(eye: &Transform, sky_place: Option<(Vec3, Quat)>) -> Transform {
    sky_place.map_or(*eye, |(place, turn)| Transform::from_translation(place).with_rotation(turn * eye.rotation))
}

fn held_copy<'a, T: Resource, H>(held: &'a mut Option<(u32, H)>, source: Option<&Res<T>>, copy: impl FnOnce(&T) -> H) -> Option<&'a H> {
    let Some(source) = source else {
        *held = None;
        return None;
    };
    let changed = source.last_changed().get();
    if held.as_ref().is_none_or(|(at, _)| *at != changed) {
        *held = Some((changed, copy(source)));
    }
    held.as_ref().map(|(_, kept)| kept)
}

#[derive(SystemParam)]
pub(in crate::play) struct MarkSight<'w, 's> {
    eyes: Query<'w, 's, (&'static Transform, &'static Projection), With<SceneView>>,
    shown: Option<Res<'w, ShownScene>>,
    volumes: Option<Res<'w, WorldZoneVolumes>>,
    child_volumes: Option<Res<'w, ChildZoneVolumes>>,
    backdrop: Option<Res<'w, BackdropSeen>>,
    reached: Option<Res<'w, WorldSeenZones>>,
    collision: Option<Res<'w, LevelCollision>>,
    roots: Query<'w, 's, (&'static ActorModel, &'static ZoneCulled)>,
    particles: Option<Res<'w, crate::map::Particles>>,
    held: Local<'s, HeldSight>,
}

#[derive(Default)]
pub(in crate::play) struct HeldSight {
    volumes: Option<(u32, Option<Arc<WorldZoneVolumes>>)>,
    child_volumes: Option<(u32, Arc<[WorldZoneVolumes]>)>,
    simulated: Vec<ObjectId>,
    shared_simulated: Arc<[ObjectId]>,
}

impl MarkSight<'_, '_> {
    pub(in crate::play) fn frame_sight(&mut self, show_flags: Option<u32>) -> Option<FrameSight> {
        let (transform, projection) = self.eyes.iter().next().filter(|_| p2_vm::show_bit_on(show_flags, p2_vm::SHOW_ACTORS))?;
        let level = self.collision.as_deref().and_then(|collision| collision.0.clone())?;
        let shown = self.shown.as_deref()?;
        let held = &mut *self.held;
        let volumes = held_copy(&mut held.volumes, self.volumes.as_ref(), |volumes| (!volumes.sets.is_empty()).then(|| Arc::new(volumes.clone()))).cloned().flatten();
        let child_volumes = held_copy(&mut held.child_volumes, self.child_volumes.as_ref(), |child| Arc::from(child.0.as_slice())).cloned().unwrap_or_default();
        held.simulated.clear();
        held.simulated.extend(self.particles.iter().flat_map(|particles| particles.simulated_actors()));
        held.simulated.sort_unstable();
        if *held.simulated != *held.shared_simulated {
            held.shared_simulated = Arc::from(held.simulated.as_slice());
        }
        let sky_shown = self.backdrop.as_deref().is_some_and(|seen| seen.0) && p2_vm::show_bit_on(show_flags, p2_vm::SHOW_SKY);
        let sky = shown.sky_zone.filter(|_| sky_shown).map(|zone| (zone, projection.compute_frustum(&GlobalTransform::from(sky_eye(transform, shown.sky_place)))));
        Some(FrameSight {
            frustum: projection.compute_frustum(&GlobalTransform::from(*transform)),
            origin: shown.origin,
            volumes,
            child_volumes,
            reached: self.reached.as_deref().map_or(WorldSeenZones::default().0, |seen| seen.0),
            sky,
            simulated: Arc::clone(&held.shared_simulated),
            level,
        })
    }

    /// Drawn actors no camera list holds: sky-zone models the sky camera copies, and emitters whose particles were drawn.
    pub(in crate::play) fn drawn_elsewhere(&self, world: &PlayWorld, sight: Option<&FrameSight>, seen: &mut FxHashSet<ObjectId>) {
        if let Some(sight) = sight
            && let Some((sky, frustum)) = &sight.sky
        {
            let shown = |actor: &ObjectId| world.actor(*actor).is_some_and(|frame| frame.seen == Seen::Everywhere && !frame.gone);
            let in_sky = |zone: &ZoneCulled| {
                zone.zones.contains(sky) && {
                    let [low, high] = sight.scene_box([zone.min, zone.max].map(Vector::from));
                    framed(frustum, low, high)
                }
            };
            seen.extend(self.roots.iter().filter(|&(_, zone)| in_sky(zone)).map(|(model, _)| model.0).filter(shown));
        }
        seen.extend(self.particles.iter().flat_map(|particles| particles.drawn_actors()));
    }
}

#[derive(Default)]
pub(in crate::play) struct RenderMarks {
    level: Option<Arc<StaticCollision>>,
    frame: u64,
    held: FxHashMap<ObjectId, Held>,
    candidates: Vec<(ObjectId, Look)>,
    bases: Vec<ObjectId>,
    pub(in crate::play) marked: FxHashSet<ObjectId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    /// Deleted, or hidden and no corona.
    Nothing,
    Corona,
    Particles,
    Primitive,
}

/// What the store says of an actor, good while nothing writes it.
struct Held {
    since: u64,
    used: u64,
    look: Look,
    forced: NameId,
    shape: Option<HeldBox>,
}

/// Good while neither a drawn property nor the collision size changes.
struct HeldBox {
    at: u64,
    cylinder: (f32, f32),
    bounds: [Vector; 2],
    zones: Vec<u8>,
}

impl RenderMarks {
    fn find_candidates(&mut self, vm: &Vm<Arc<Loader>>, sent: &FxHashMap<ObjectId, Sent>, job: &Job) {
        self.frame += 1;
        self.candidates.clear();
        if let Some(sight) = &job.sight
            && self.level.as_ref().is_none_or(|level| !Arc::ptr_eq(level, &sight.level))
        {
            self.level = Some(Arc::clone(&sight.level));
            self.held.clear();
        }
        let (frame, stamp) = (self.frame, vm.store.stamp());
        let read = |actor: ObjectId| {
            let store = &vm.store;
            let look = if store.is_deleted(actor) {
                Look::Nothing
            } else if store.read_or(actor, classes::Actor::bCorona, false) {
                Look::Corona
            } else if store.read_or(actor, classes::Actor::bHidden, false) {
                Look::Nothing
            } else if vm.draw_type_of(actor) == Some(EDrawType::Particle) {
                Look::Particles
            } else {
                Look::Primitive
            };
            Held { since: stamp, used: frame, look, forced: store.read_or(actor, classes::Actor::ForcedVisibilityZoneTag, NameId::NONE), shape: None }
        };
        let modeled = |actor: ObjectId| job.followed.contains(&actor) && !sent.get(&actor).is_some_and(|sent| sent.frame.vertex_mesh_gated);
        let mut touched = 0;
        for actor in vm.actors() {
            touched += 1;
            let written = vm.store.object(actor).written();
            let held = match self.held.entry(actor) {
                Entry::Occupied(held) if written < held.get().since => held.into_mut(),
                Entry::Occupied(held) => {
                    let held = held.into_mut();
                    let shape = held.shape.take().filter(|shape| vm.store.object(actor).drawn() < shape.at && shape.cylinder == vm.store.collision_size(actor));
                    *held = Held { shape, ..read(actor) };
                    held
                }
                Entry::Vacant(entry) => entry.insert(read(actor)),
            };
            held.used = frame;
            let candidate = match held.look {
                Look::Nothing => false,
                Look::Corona => true,
                look => job.sight.as_ref().is_some_and(|sight| {
                    held.shape.as_ref().is_none_or(|shape| sight.reaches(&shape.zones))
                        && !job.visible.contains(&actor)
                        && !(look == Look::Particles && sight.simulated.binary_search(&actor).is_ok())
                        && !modeled(actor)
                }),
            };
            if candidate {
                self.candidates.push((actor, held.look));
            }
        }
        if self.held.len() > touched {
            self.held.retain(|_, held| held.used == frame);
        }
    }
}

impl Simulation {
    /// Corona actors turn to `DT_None`, as retail's filter turns them.
    pub(in crate::play) fn find_drawn_without_model(&mut self, job: &Job) {
        let mut marks = std::mem::take(&mut self.render_marks);
        marks.find_candidates(&self.vm, &self.sent, job);
        marks.marked.clear();
        let stamp = self.vm.store.stamp();
        let view = self.view;
        let view_tag = view.and_then(|view| self.vm.zone_at(view.location)).map(|zone| self.vm.store.read_or(zone, classes::Actor::Tag, NameId::NONE));
        for &(actor, look) in &marks.candidates {
            let corona = look == Look::Corona;
            if corona && self.vm.store.read_or(actor, classes::Actor::DrawType, DT_NONE) != DT_NONE {
                self.vm.store.set(actor, classes::Actor::DrawType, Value::Byte(DT_NONE));
            }
            let Some(sight) = job.sight.as_ref().filter(|_| !job.visible.contains(&actor)) else { continue };
            let Some(held) = marks.held.get_mut(&actor) else { continue };
            let shape = held.shape.get_or_insert_with(|| {
                let bounds = self.vm.render_box(actor);
                let zones = p2_collision::box_zones(&sight.level.model, bounds[0], bounds[1]);
                HeldBox { at: stamp, cylinder: self.vm.store.collision_size(actor), bounds, zones }
            });
            let forced_shown = held.forced == NameId::NONE || view_tag.is_none_or(|tag| tag == held.forced);
            let shown_in = |scene: ViewScene| corona || !self.vm.filtered_from_view(actor, view.as_ref(), scene, &self.hud_drawn);
            if forced_shown
                && sight.reaches(&shape.zones)
                && ((sight.sees(&shape.zones, shape.bounds) && shown_in(ViewScene::Main)) || (sight.child_sees(&shape.zones, shape.bounds) && shown_in(ViewScene::Child)))
            {
                marks.marked.insert(actor);
            }
        }
        marks.bases.clear();
        marks.bases.extend(job.visible.iter().chain(&marks.marked).copied());
        while let Some(base) = marks.bases.pop() {
            for attachment in self.vm.drawn_attachments(base, view.as_ref()) {
                if !job.visible.contains(&attachment) && marks.marked.insert(attachment) {
                    marks.bases.push(attachment);
                }
            }
        }
        self.render_marks = marks;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::{Mat4, Vec4};

    fn walk_of(volume: &[Vec4], occluder: &[Vec4]) -> WorldZoneVolumes {
        let mut sets = vec![[0; 4]; 256];
        let zone = 3;
        sets[zone] = [256, 1, 257, u32::from(!occluder.is_empty())];
        sets.push([0, volume.len() as u32, 0, 0]);
        sets.push([volume.len() as u32, occluder.len() as u32, 0, 0]);
        WorldZoneVolumes { sets, planes: volume.iter().chain(occluder).copied().collect() }
    }

    #[test]
    fn a_box_is_seen_when_it_touches_a_view_volume_and_no_occluder_holds_it_whole() {
        let right_of_zero = [Vec4::new(1.0, 0.0, 0.0, 0.0)];
        let walk = walk_of(&right_of_zero, &[]);
        assert!(in_view_volumes(&walk, 3, Vec3::new(-5.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)));
        assert!(!in_view_volumes(&walk, 3, Vec3::new(-5.0, 0.0, 0.0), Vec3::new(-1.0, 1.0, 1.0)));
        assert!(!in_view_volumes(&walk, 4, Vec3::new(-5.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)));

        let behind_ten = [Vec4::new(1.0, 0.0, 0.0, -10.0)];
        let walk = walk_of(&right_of_zero, &behind_ten);
        assert!(!in_view_volumes(&walk, 3, Vec3::new(11.0, 0.0, 0.0), Vec3::new(12.0, 1.0, 1.0)));
        assert!(in_view_volumes(&walk, 3, Vec3::new(9.0, 0.0, 0.0), Vec3::new(12.0, 1.0, 1.0)));
    }

    #[test]
    fn the_sky_eye_sees_a_sky_point_where_the_view_sees_its_copy() {
        let eye = Transform::from_xyz(5.0, 6.0, 7.0).with_rotation(Quat::from_rotation_y(0.3));
        let (place, turn) = (Vec3::new(100.0, 200.0, 300.0), Quat::from_rotation_z(0.2));
        let copy = Mat4::from_translation(eye.translation) * Mat4::from_quat(turn.inverse()) * Mat4::from_translation(-place);
        let point = Vec3::new(130.0, 190.0, 260.0);
        let through_copy = eye.to_matrix().inverse().transform_point3(copy.transform_point3(point));
        let from_sky = sky_eye(&eye, Some((place, turn))).to_matrix().inverse().transform_point3(point);
        assert!(through_copy.distance(from_sky) < 1e-3, "{through_copy} {from_sky}");
        assert_eq!(sky_eye(&eye, None), eye);
    }
}
