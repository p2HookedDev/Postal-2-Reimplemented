use super::*;

use bevy::camera::Projection;
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::math::Quat;
use bevy::transform::components::GlobalTransform;
use p2_assets::EDrawType;
use p2_collision::StaticWorld;
use p2_render::world::scene::ZoneCulled;
use p2_render::world::view::{BackdropSeen, ChildZoneVolumes, ShownScene};
use p2_render::world::world_pass::{WorldSeenZones, WorldZoneVolumes};
use p2_unreal::{NameId, ViewScene, classes};

const TOUCHING: f32 = 1.0;
const WHOLLY_INSIDE: f32 = -1.0;

pub(in crate::play) struct FrameSight {
    frustum: Frustum,
    origin: Vec3,
    volumes: Option<Arc<WorldZoneVolumes>>,
    child_volumes: Arc<[WorldZoneVolumes]>,
    reached: [u32; 8],
    sky: Option<(u8, Frustum)>,
    simulated: Arc<[ObjectId]>,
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

    fn child_sees(&self, zones: &[u8], bounds: [Vector; 2]) -> bool {
        let [low, high] = self.scene_box(bounds);
        self.child_volumes.iter().any(|volumes| zones.iter().any(|&zone| if volumes.sets.is_empty() { self.walked_to(zone) } else { in_view_volumes(volumes, zone, low, high) }))
    }
}

fn framed(frustum: &Frustum, low: Vec3, high: Vec3) -> bool {
    frustum.intersects_obb_identity(&Aabb::from_min_max(low, high))
}

fn in_view_volumes(volumes: &WorldZoneVolumes, zone: u8, low: Vec3, high: Vec3) -> bool {
    let Some(&[first_volume, volume_count, first_occluder, occluder_count]) = volumes.sets.get(usize::from(zone)) else { return false };
    let (center, half) = ((low + high) * 0.5, (high - low) * 0.5);
    let planes = |set: u32| volumes.sets.get(set as usize).and_then(|&[first, count, ..]| volumes.planes.get(first as usize..(first + count) as usize)).unwrap_or_default();
    let kept = |set: u32, side: f32| planes(set).iter().all(|plane| plane.truncate().dot(center) + side * plane.truncate().abs().dot(half) + plane.w >= 0.0);
    (first_volume..first_volume + volume_count).any(|set| kept(set, TOUCHING)) && !(first_occluder..first_occluder + occluder_count).any(|set| kept(set, WHOLLY_INSIDE))
}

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
    roots: Query<'w, 's, (&'static ActorModel, &'static ZoneCulled)>,
    particles: Option<Res<'w, ParticleSight>>,
    held: Local<'s, HeldSight>,
}

#[derive(Resource, Default)]
pub(crate) struct ParticleSight {
    pub(crate) simulated: Vec<ObjectId>,
    pub(crate) drawn: Vec<ObjectId>,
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
        let (transform, projection) = self.eyes.iter().next().filter(|_| p2_unreal::show_bit_on(show_flags, p2_unreal::SHOW_ACTORS))?;
        let shown = self.shown.as_deref().filter(|shown| shown.portals.is_some())?;
        let held = &mut *self.held;
        let volumes = held_copy(&mut held.volumes, self.volumes.as_ref(), |volumes| (!volumes.sets.is_empty()).then(|| Arc::new(volumes.clone()))).cloned().flatten();
        let child_volumes = held_copy(&mut held.child_volumes, self.child_volumes.as_ref(), |child| Arc::from(child.0.as_slice())).cloned().unwrap_or_default();
        held.simulated.clear();
        held.simulated.extend(self.particles.iter().flat_map(|particles| particles.simulated.iter().copied()));
        held.simulated.sort_unstable();
        if *held.simulated != *held.shared_simulated {
            held.shared_simulated = Arc::from(held.simulated.as_slice());
        }
        let sky_shown = self.backdrop.as_deref().is_some_and(|seen| seen.0) && p2_unreal::show_bit_on(show_flags, p2_unreal::SHOW_SKY);
        let sky = shown.sky_zone.filter(|_| sky_shown).map(|zone| (zone, projection.compute_frustum(&GlobalTransform::from(sky_eye(transform, shown.sky_place)))));
        Some(FrameSight {
            frustum: projection.compute_frustum(&GlobalTransform::from(*transform)),
            origin: shown.origin,
            volumes,
            child_volumes,
            reached: self.reached.as_deref().map_or(WorldSeenZones::default().0, |seen| seen.0),
            sky,
            simulated: Arc::clone(&held.shared_simulated),
        })
    }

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
        seen.extend(self.particles.iter().flat_map(|particles| particles.drawn.iter().copied()));
    }
}

#[derive(Default)]
pub(in crate::play) struct RenderMarks {
    level: Option<Arc<StaticWorld>>,
    frame: u64,
    held: HeldTable,
    visible: ObjectBits,
    followed: ObjectBits,
    candidates: Vec<(ObjectId, Look)>,
    bases: Vec<ObjectId>,
    pub(in crate::play) marked: FxHashSet<ObjectId>,
}

const NO_ENTRY: u32 = u32::MAX;

#[derive(Default)]
struct HeldTable {
    slots: Vec<u32>,
    entries: Vec<(ObjectId, Held)>,
}

impl HeldTable {
    fn clear(&mut self) {
        self.slots.clear();
        self.entries.clear();
    }

    fn index_of(&self, actor: ObjectId) -> Option<usize> {
        self.slots.get(actor.0 as usize).filter(|&&slot| slot != NO_ENTRY).map(|&slot| slot as usize)
    }

    fn get_mut(&mut self, actor: ObjectId) -> Option<&mut Held> {
        let index = self.index_of(actor)?;
        Some(&mut self.entries[index].1)
    }

    fn push(&mut self, actor: ObjectId, held: Held) -> &mut Held {
        let at = actor.0 as usize;
        if at >= self.slots.len() {
            self.slots.resize(at + 1, NO_ENTRY);
        }
        let index = self.entries.len();
        self.slots[at] = index as u32;
        self.entries.push((actor, held));
        &mut self.entries[index].1
    }

    fn retain_used(&mut self, frame: u64) {
        let Self { slots, entries } = self;
        entries.retain(|(actor, held)| {
            let kept = held.used == frame;
            if !kept {
                slots[actor.0 as usize] = NO_ENTRY;
            }
            kept
        });
        for (index, (actor, _)) in entries.iter().enumerate() {
            slots[actor.0 as usize] = index as u32;
        }
    }
}

#[derive(Default)]
struct ObjectBits(Vec<u64>);

impl ObjectBits {
    fn fill<'a>(&mut self, ids: impl IntoIterator<Item = &'a ObjectId>) {
        self.0.fill(0);
        for id in ids {
            let word = id.0 as usize / 64;
            if word >= self.0.len() {
                self.0.resize(word + 1, 0);
            }
            self.0[word] |= 1 << (id.0 % 64);
        }
    }

    fn contains(&self, id: ObjectId) -> bool {
        self.0.get(id.0 as usize / 64).is_some_and(|word| word & (1 << (id.0 % 64)) != 0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Nothing,
    Corona,
    Particles,
    Primitive,
}

struct Held {
    since: u64,
    used: u64,
    look: Look,
    forced: NameId,
    shape: Option<HeldBox>,
}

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
        if self.level.as_ref().is_none_or(|level| !Arc::ptr_eq(level, vm.static_world())) {
            self.level = Some(Arc::clone(vm.static_world()));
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
        if job.sight.is_some() {
            self.visible.fill(&job.visible);
            self.followed.fill(&job.followed);
        }
        let (visible, followed) = (&self.visible, &self.followed);
        let modeled = |actor: ObjectId| followed.contains(actor) && !sent.get(&actor).is_some_and(|sent| sent.frame.vertex_mesh_gated);
        let mut touched = 0;
        for actor in vm.actors() {
            touched += 1;
            let written = vm.store.object(actor).written();
            let held = match self.held.index_of(actor) {
                Some(index) => {
                    let held = &mut self.held.entries[index].1;
                    if written >= held.since {
                        let shape = held.shape.take().filter(|shape| vm.store.object(actor).drawn() < shape.at && shape.cylinder == vm.store.collision_size(actor));
                        *held = Held { shape, ..read(actor) };
                    }
                    held
                }
                None => self.held.push(actor, read(actor)),
            };
            held.used = frame;
            let candidate = match held.look {
                Look::Nothing => false,
                Look::Corona => true,
                look => job.sight.as_ref().is_some_and(|sight| {
                    held.shape.as_ref().is_none_or(|shape| sight.reaches(&shape.zones))
                        && !visible.contains(actor)
                        && !(look == Look::Particles && sight.simulated.binary_search(&actor).is_ok())
                        && !modeled(actor)
                }),
            };
            if candidate {
                self.candidates.push((actor, held.look));
            }
        }
        if self.held.entries.len() > touched {
            self.held.retain_used(frame);
        }
    }
}

impl Simulation {
    pub(in crate::play) fn find_drawn_without_model(&mut self, job: &Job) {
        let mut marks = std::mem::take(&mut self.render_marks);
        marks.find_candidates(&self.vm, &self.actors.sent, job);
        marks.marked.clear();
        let stamp = self.vm.store.stamp();
        let view = self.view;
        let view_tag = view.and_then(|view| self.vm.zone_at(view.location)).map(|zone| self.vm.store.read_or(zone, classes::Actor::Tag, NameId::NONE));
        for &(actor, look) in &marks.candidates {
            let corona = look == Look::Corona;
            if corona {
                self.vm.filter_corona(actor);
            }
            let Some(sight) = job.sight.as_ref().filter(|_| !job.visible.contains(&actor)) else { continue };
            let Some(held) = marks.held.get_mut(actor) else { continue };
            let shape = held.shape.get_or_insert_with(|| {
                let bounds = self.vm.render_box(actor);
                let zones = self.vm.static_world().box_zones(bounds[0], bounds[1]);
                HeldBox { at: stamp, cylinder: self.vm.store.collision_size(actor), bounds, zones }
            });
            let forced_shown = held.forced == NameId::NONE || view_tag.is_none_or(|tag| tag == held.forced);
            let shown_in = |scene: ViewScene| corona || !self.vm.filtered_from_view(actor, view.as_ref(), scene, &self.hud.drawn);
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
    fn the_held_table_keeps_and_drops_entries_as_a_map_would() {
        let held = |used| Held { since: 0, used, look: Look::Primitive, forced: NameId::NONE, shape: None };
        let mut table = HeldTable::default();
        for id in [5, 2, 9, 7] {
            table.push(ObjectId(id), held(1));
        }
        for id in [2, 7] {
            table.get_mut(ObjectId(id)).expect("pushed").used = 2;
        }
        table.retain_used(2);
        let kept: Vec<u32> = (0..12).filter(|&id| table.get_mut(ObjectId(id)).is_some()).collect();
        assert_eq!(kept, [2, 7]);
        table.push(ObjectId(5), held(3));
        assert!(table.get_mut(ObjectId(5)).is_some_and(|held| held.used == 3) && table.get_mut(ObjectId(7)).is_some_and(|held| held.used == 2));
    }

    #[test]
    fn object_bits_hold_exactly_the_last_ids_filled() {
        let mut bits = ObjectBits::default();
        bits.fill(&[ObjectId(3), ObjectId(64), ObjectId(200)]);
        bits.fill(&[ObjectId(64), ObjectId(130)]);
        let held: Vec<u32> = (0..300).filter(|&id| bits.contains(ObjectId(id))).collect();
        assert_eq!(held, [64, 130]);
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
