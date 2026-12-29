use std::sync::Arc;

use rustc_hash::FxHashMap;

use p2_assets::pose::{ChannelLayer, Frame, LocalBone, MeshDirection, actor_to_world, bone_frames, channel_weight, controlled, lay_channel, mesh_direction, mesh_to_world, subtree};
use p2_assets::{MeshAnimation, SKELETAL_MESH_CLASS, SkeletalMesh, VERT_MESH_CLASS, read_mesh_animation, read_primitive_sphere, read_skeletal_mesh, read_vert_mesh};

use p2_math::{Rotator, Vector};
use p2_package::{Loader, PackageId};

use crate::enums::EDrawType;
use crate::anim::{AnimChannel, BoneControl, BoneDirection, MeshKind};
use crate::collision::Placement;
use crate::object_table::ObjectTable;
use crate::{Kind, LoaderRef, NameId, ObjectId, ObjectStore, Value, Vm};
use crate::classes;

pub(crate) struct PosedMesh {
    pub(crate) mesh: SkeletalMesh,
    pub(crate) names: Vec<String>,
    pub(crate) parents: Vec<usize>,
    pub(crate) aliases: Vec<(String, String)>,
    pub(crate) reference: Vec<Frame>,
}

impl PosedMesh {
    pub(crate) fn match_ref_bone(&self, name: &str) -> Option<usize> {
        let name = self.aliases.iter().find(|(alias, _)| alias == name).map_or(name, |(_, bone)| bone.as_str());
        self.names.iter().position(|n| n == name)
    }
}

pub(crate) struct PosedAnimation {
    animation: Arc<MeshAnimation>,
    bones: Vec<String>,
}

#[derive(Default)]
pub(crate) struct BoneData {
    meshes: FxHashMap<ObjectId, Option<Arc<PosedMesh>>>,
    animations: FxHashMap<ObjectId, Option<Arc<PosedAnimation>>>,
    pub(crate) parsed: MeshAnimations,
    poses: ObjectTable<Box<(PoseKey, Arc<[Frame]>)>>,
    bone_maps: FxHashMap<(ObjectId, ObjectId), Arc<[Option<usize>]>>,
    mesh_bones: FxHashMap<(ObjectId, NameId), Option<usize>>,
    ref_bones: FxHashMap<(ObjectId, NameId), Option<usize>>,
    spheres: FxHashMap<(ObjectId, &'static str), [f32; 4]>,
    vertex_frames: FxHashMap<ObjectId, Option<(Vector, Vector, Rotator)>>,
}

const POSE_CACHE_LIMIT: usize = 256;
pub(crate) const MESH_ANIMATION: &str = MeshAnimation::CLASS;
pub(crate) const STATIC_MESH: &str = "StaticMesh";
pub(crate) const MODEL: &str = "Model";

/// Floats compare by bits, so `-0.0` and `0.0` differ and a NaN matches itself.
#[derive(Debug, PartialEq, Eq)]
struct PoseKey {
    mesh: ObjectId,
    channels: Vec<(NameId, NameId, Option<ObjectId>, [u32; 2], Option<usize>)>,
    scales: Vec<(NameId, u32)>,
    controls: Vec<(NameId, [i32; 3], [u32; 5])>,
    directions: Vec<(NameId, [i32; 3], [u32; 4])>,
    rotation: Rotator,
    placement: [[u32; 3]; 3],
}

fn channel_key(&(c, a): &(&AnimChannel, Option<ObjectId>)) -> (NameId, NameId, Option<ObjectId>, [u32; 2], Option<usize>) {
    let weight = channel_weight(c.blend_alpha, c.frame, c.blend_in_time);
    (c.sequence, c.blend_bone, a, [c.frame.to_bits(), weight.to_bits()], c.tween().map(|(from, _)| Arc::as_ptr(from).addr()))
}

fn scale_key((bone, scale): (NameId, f32)) -> (NameId, u32) {
    (bone, scale.to_bits())
}

fn control_key(control: &BoneControl) -> (NameId, [i32; 3], [u32; 5]) {
    let [x, y, z]: [f32; 3] = control.location.into();
    (control.bone, control.rotation.into(), [control.rotation_alpha, x, y, z, control.location_alpha].map(f32::to_bits))
}

fn direction_key(direction: &BoneDirection) -> (NameId, [i32; 3], [u32; 4]) {
    let [x, y, z]: [f32; 3] = direction.translation.into();
    (direction.bone, direction.turn.into(), [x, y, z, direction.alpha].map(f32::to_bits))
}

fn placement_key(Placement { location, scale, pre_pivot, .. }: Placement) -> [[u32; 3]; 3] {
    [location, scale, pre_pivot].map(|v: Vector| <[f32; 3]>::from(v).map(f32::to_bits))
}

impl PoseKey {
    fn new<'a>(
        mesh: ObjectId,
        channels: &[(&AnimChannel, Option<ObjectId>)],
        scales: impl IntoIterator<Item = (NameId, f32)>,
        controls: impl IntoIterator<Item = &'a BoneControl>,
        directions: impl IntoIterator<Item = &'a BoneDirection>,
        placement: Placement,
    ) -> Self {
        Self {
            mesh,
            channels: channels.iter().map(channel_key).collect(),
            scales: scales.into_iter().map(scale_key).collect(),
            controls: controls.into_iter().map(control_key).collect(),
            directions: directions.into_iter().map(direction_key).collect(),
            rotation: placement.rotation,
            placement: placement_key(placement),
        }
    }

    fn matches<'a>(
        &self,
        mesh: ObjectId,
        channels: &[(&AnimChannel, Option<ObjectId>)],
        scales: impl IntoIterator<Item = (NameId, f32)>,
        controls: impl IntoIterator<Item = &'a BoneControl>,
        directions: impl IntoIterator<Item = &'a BoneDirection>,
        placement: Placement,
    ) -> bool {
        self.mesh == mesh
            && self.rotation == placement.rotation
            && self.placement == placement_key(placement)
            && self.channels.iter().copied().eq(channels.iter().map(channel_key))
            && self.scales.iter().copied().eq(scales.into_iter().map(scale_key))
            && self.controls.iter().copied().eq(controls.into_iter().map(control_key))
            && self.directions.iter().copied().eq(directions.into_iter().map(direction_key))
    }
}

#[derive(Clone, Default)]
pub struct MeshAnimations(Arc<FxHashMap<(PackageId, usize), Option<Arc<MeshAnimation>>>>);

impl MeshAnimations {
    pub fn get(&self, package: PackageId, export: usize) -> Option<Option<Arc<MeshAnimation>>> {
        self.0.get(&(package, export)).cloned()
    }

    fn insert(&mut self, key: (PackageId, usize), read: Option<Arc<MeshAnimation>>) {
        Arc::make_mut(&mut self.0).insert(key, read);
    }
}

const SPHERE_SLACK: f32 = 1.001;

fn box_sphere(min: Vector, max: Vector) -> [f32; 4] {
    let center = (min + max) * 0.5;
    [center.x, center.y, center.z, (max - center).size() * SPHERE_SLACK]
}

fn transform_sphere(frame: &Frame, [x, y, z, radius]: [f32; 4]) -> [f32; 4] {
    let [x, y, z] = frame.transform_point([x, y, z]);
    let longest = frame.axes.iter().map(|[x, y, z]| x * x + y * y + z * z).fold(0.0, f32::max);
    [x, y, z, longest.sqrt() * radius]
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/bones/controls/mod.rs"]
pub(crate) mod controls;

const UNIT: Frame = Frame::IDENTITY;

impl BoneData {
    pub(crate) fn forget_pose(&mut self, actor: ObjectId) {
        self.poses.remove(actor);
    }

    fn keep_pose(&mut self, store: &ObjectStore, actor: ObjectId, key: PoseKey, frames: Arc<[Frame]>) {
        if self.poses.get(actor).is_none() && self.poses.count() >= POSE_CACHE_LIMIT {
            let mut poses = std::mem::take(&mut self.poses);
            poses.retain(|posed| !store.is_deleted(posed));
            if poses.count() >= POSE_CACHE_LIMIT {
                poses = ObjectTable::default();
            }
            self.poses = poses;
        }
        self.poses.insert(actor, Box::new((key, frames)));
    }

    fn ref_bone(&mut self, store: &ObjectStore, mesh_object: ObjectId, mesh: &PosedMesh, bone: NameId) -> Option<usize> {
        if bone == NameId::NONE {
            return None;
        }
        *self.ref_bones.entry((mesh_object, bone)).or_insert_with(|| mesh.match_ref_bone(&store.name(bone).to_ascii_lowercase()))
    }

    fn mesh_bone(&mut self, store: &ObjectStore, mesh_object: ObjectId, mesh: &PosedMesh, bone: NameId) -> Option<usize> {
        *self.mesh_bones.entry((mesh_object, bone)).or_insert_with(|| {
            let name = store.name(bone).to_ascii_lowercase();
            mesh.names.iter().position(|n| *n == name)
        })
    }

    fn bone_map(&mut self, mesh_object: ObjectId, mesh: &PosedMesh, animation_object: ObjectId, animation: &PosedAnimation) -> Arc<[Option<usize>]> {
        let key = (mesh_object, animation_object);
        if let Some(map) = self.bone_maps.get(&key) {
            return map.clone();
        }
        let map: Arc<[Option<usize>]> = mesh.names.iter().map(|name| animation.bones.iter().position(|b| b == name)).collect();
        self.bone_maps.insert(key, map.clone());
        map
    }

    pub(crate) fn saved_sphere(&mut self, store: &ObjectStore, loader: &Loader, mesh: ObjectId, class: &'static str) -> Option<[f32; 4]> {
        if let Some(&sphere) = self.spheres.get(&(mesh, class)) {
            return Some(sphere);
        }
        let (package, export) = loader.loaded_export_by_path_of_class(&store.object(mesh).path, class)?;
        let loaded = loader.package(package);
        let sphere = read_primitive_sphere(&loaded.package, &loaded.data, &loaded.package.exports[export]).ok()?;
        self.spheres.insert((mesh, class), sphere);
        Some(sphere)
    }

    fn vertex_frame(&mut self, store: &ObjectStore, loader: &Loader, mesh: ObjectId) -> Option<(Vector, Vector, Rotator)> {
        *self.vertex_frames.entry(mesh).or_insert_with(|| {
            let (package, export) = loader.loaded_export_by_path_of_class(&store.object(mesh).path, VERT_MESH_CLASS)?;
            let loaded = loader.package(package);
            let mesh = read_vert_mesh(&loaded.package, &loaded.data, &loaded.package.exports[export]).ok()?;
            Some((mesh.scale, mesh.origin, mesh.rot_origin))
        })
    }

    fn read_posed_mesh(&mut self, store: &ObjectStore, loader: &Loader, mesh: ObjectId) -> Option<Arc<PosedMesh>> {
        let read = loader.loaded_export_by_path_of_class(&store.object(mesh).path, SKELETAL_MESH_CLASS).and_then(|(id, export)| {
            let loaded = loader.package(id);
            let mesh = read_skeletal_mesh(&loaded.package, &loaded.data, &loaded.package.exports[export]).ok()?;
            let names = mesh.bones.iter().map(|b| loaded.package.name(b.name).to_ascii_lowercase()).collect();
            let parents = mesh.bones.iter().map(|b| b.parent).collect();
            let name = |index: usize| loaded.package.name(index).to_ascii_lowercase();
            let aliases = mesh.attach_aliases.iter().map(|a| (name(a.alias), name(a.bone))).collect();
            let reference = mesh.bones.iter().enumerate().map(|(bone, b)| reference_frame(bone, b.orientation, b.position)).collect();
            Some(Arc::new(PosedMesh { mesh, names, parents, aliases, reference }))
        });
        self.meshes.insert(mesh, read.clone());
        read
    }

    fn prewarm_animations(&mut self, loader: &Loader) {
        let exports: Vec<(PackageId, usize)> = loader
            .package_names()
            .filter_map(|name| loader.loaded_id(name))
            .flat_map(|id| {
                let pkg = &loader.package(id).package;
                MeshAnimation::exports(pkg).map(move |(e, _)| (id, e))
            })
            .filter(|key| !self.parsed.0.contains_key(key))
            .collect();
        let read: Vec<((PackageId, usize), Option<Arc<MeshAnimation>>)> = {
            use rayon::prelude::*;
            exports
                .into_par_iter()
                .map(|(id, export)| {
                    let loaded = loader.package(id);
                    ((id, export), read_mesh_animation(&loaded.package, &loaded.data, &loaded.package.exports[export]).ok().map(Arc::new))
                })
                .collect()
        };
        Arc::make_mut(&mut self.parsed.0).extend(read);
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn get_bone_coords(&mut self, actor: ObjectId, bone: NameId) -> Value {
        let coords = |frame: Frame| {
            let axes = frame.axes.map(|axis| Vector::from(axis).normalize());
            Value::Struct(vec![Value::Vector(frame.origin.into()), Value::Vector(axes[0]), Value::Vector(axes[1]), Value::Vector(axes[2])])
        };
        if self.store.is_deleted(actor) {
            return coords(UNIT);
        }
        match self.requested_skeleton(actor).and_then(|_| self.bone_frame(actor, bone)) {
            Some(Some(frame)) => coords(frame),
            Some(None) => coords(UNIT),
            None => Value::Struct(vec![Value::Vector([0.0; 3].into()); 4]),
        }
    }

    pub(crate) fn get_bone_rotation(&mut self, actor: ObjectId, bone: NameId) -> Value {
        let Some(Some(frame)) = self.requested_skeleton(actor).and_then(|_| self.bone_frame(actor, bone)) else { return Value::Rotator([0; 3].into()) };
        let [x, y, z] = frame.axes.map(Vector::from);
        Value::Rotator(crate::natives::orthogonal_rotation(x, y, z))
    }

    pub(crate) fn bone_frame(&mut self, actor: ObjectId, bone: NameId) -> Option<Option<Frame>> {
        let mesh_object = self.store.read_or(actor, classes::Actor::Mesh, None)?;
        let mesh = self.posed_mesh(mesh_object)?;
        let Some(index) = self.media.bone_data.ref_bone(&self.store, mesh_object, &mesh, bone) else { return Some(None) };
        if let Some(frames) = self.ragdoll_world_frames(actor) {
            return Some(frames.get(index).copied());
        }
        let (_, frames) = self.world_bone_frames(actor)?;
        Some(frames.get(index).copied())
    }

    pub(crate) fn world_bone_frames(&mut self, actor: ObjectId) -> Option<(Arc<PosedMesh>, Arc<[Frame]>)> {
        let mesh_object = self.store.read_or(actor, classes::Actor::Mesh, None)?;
        let mesh = self.posed_mesh(mesh_object)?;
        let key = {
            let mut channels = Vec::new();
            while let Some(channel) = self.anim_channel(actor, channels.len()) {
                channels.push(channel);
            }
            let placement = self.drawn_placement(actor);
            if let Some((kept, frames)) = self.media.bone_data.poses.get(actor).map(Box::as_ref)
                && kept.matches(mesh_object, &channels, self.bone_scales(actor), self.bone_controls(actor), self.bone_directions(actor), placement)
            {
                return Some((mesh, frames.clone()));
            }
            PoseKey::new(mesh_object, &channels, self.bone_scales(actor), self.bone_controls(actor), self.bone_directions(actor), placement)
        };
        let frames: Arc<[Frame]> = self.pose_world_bone_frames(actor, mesh_object, &mesh).into();
        self.media.bone_data.keep_pose(&self.store, actor, key, frames.clone());
        Some((mesh, frames))
    }

    pub(crate) fn kept_pose(&mut self, actor: ObjectId) -> Option<Arc<[LocalBone]>> {
        let mesh_object = self.store.read_or(actor, classes::Actor::Mesh, None)?;
        let mesh = self.posed_mesh(mesh_object)?;
        self.local_bone_pose(actor, mesh_object, &mesh).map(Into::into)
    }

    fn local_bone_pose(&mut self, actor: ObjectId, mesh_object: ObjectId, mesh: &PosedMesh) -> Option<Vec<LocalBone>> {
        let bind: Vec<LocalBone> = mesh.mesh.bones.iter().map(|b| (b.orientation, b.position)).collect();
        let (mut local, mut posed, mut laid) = (bind.clone(), Vec::with_capacity(bind.len()), false);
        for channel in 0.. {
            let Some((state, animation)) = self.anim_channel(actor, channel).map(|(s, a)| (s.clone(), a)) else { break };
            let weight = channel_weight(state.blend_alpha, state.frame, state.blend_in_time);
            if state.sequence == NameId::NONE || (channel > 0 && weight <= 0.0) {
                continue;
            }
            let Some(animation_object) = animation else { continue };
            let Some(animation) = self.posed_animation(animation_object) else { continue };
            let Some(sequence) = self.sequence_index(animation_object, state.sequence) else { continue };
            let frames = animation.animation.sequences[sequence].num_frames.max(1) as f32;
            let pose = animation.animation.pose_at(sequence, state.frame.max(0.0) * frames);
            let tracks = self.media.bone_data.bone_map(mesh_object, mesh, animation_object, &animation);
            posed.clear();
            posed.extend(tracks.iter().zip(&bind).map(|(&track, &bound)| track.and_then(|t| pose.get(t)).unwrap_or(bound)));
            let bones = (channel > 0).then(|| {
                let start = (state.blend_bone != NameId::NONE).then(|| self.media.bone_data.mesh_bone(&self.store, mesh_object, mesh, state.blend_bone)).flatten();
                subtree(&mesh.parents, start)
            });
            let tween = state.tween().map(|(from, weight)| (&from[..], weight));
            lay_channel(&mut local, &mut posed, ChannelLayer { tracks: &tracks, tween, blend: bones.as_deref().map(|bones| (weight, bones)) });
            laid = true;
        }
        laid.then_some(local)
    }

    fn pose_world_bone_frames(&mut self, actor: ObjectId, mesh_object: ObjectId, mesh: &PosedMesh) -> Vec<Frame> {
        let mut local = self.local_bone_pose(actor, mesh_object, mesh).unwrap_or_else(|| mesh.mesh.bones.iter().map(|b| (b.orientation, b.position)).collect());
        if let Some(pin) = self.root_pin(actor)
            && let Some(root) = local.first_mut()
        {
            root.1 = pin;
        }
        let controls: Vec<BoneControl> = self.bone_controls(actor).cloned().collect();
        for control in controls {
            if let Some(index) = self.media.bone_data.mesh_bone(&self.store, mesh_object, mesh, control.bone) {
                local[index] = controlled(local[index], control.rotation.into(), control.rotation_alpha, control.location.into(), control.location_alpha);
            }
        }
        let scales: Vec<(String, f32)> =
            self.bone_scales(actor).map(|(bone, scale)| (self.store.name(bone).to_ascii_lowercase(), scale)).collect();
        let scale = |bone: usize| scales.iter().filter(|(name, _)| *name == mesh.names[bone]).map(|(_, s)| s).product::<f32>();
        let world = self.mesh_to_world(actor, mesh);
        let directions: Vec<(usize, MeshDirection)> = self
            .directions_in_mesh(actor, &world)
            .into_iter()
            .filter_map(|(bone, direction)| Some((self.media.bone_data.mesh_bone(&self.store, mesh_object, mesh, bone)?, direction)))
            .collect();
        let frames = bone_frames(&mesh.parents, &local, scale, &directions);
        frames.iter().map(|frame| world.then(frame)).collect()
    }

    pub fn mesh_directions(&mut self, actor: ObjectId) -> Vec<(NameId, MeshDirection)> {
        if self.bone_directions(actor).next().is_none() {
            return Vec::new();
        }
        let Some(mesh) = self.skeletal_mesh(actor).and_then(|mesh| self.posed_mesh(mesh)) else { return Vec::new() };
        let world = self.mesh_to_world(actor, &mesh);
        self.directions_in_mesh(actor, &world)
    }

    fn directions_in_mesh(&self, actor: ObjectId, world: &Frame) -> Vec<(NameId, MeshDirection)> {
        self.bone_directions(actor).map(|direction| (direction.bone, mesh_direction(world, direction.turn.into(), direction.translation.into(), direction.alpha))).collect()
    }

    pub(crate) fn control_target(&mut self, mesh_object: ObjectId, bone: NameId) -> Option<NameId> {
        let mesh = self.posed_mesh(mesh_object)?;
        let index = self.media.bone_data.ref_bone(&self.store, mesh_object, &mesh, bone)?;
        Some(self.intern(&mesh.names[index]))
    }

    pub(crate) fn mesh_has_bone(&mut self, actor: ObjectId, bone: NameId) -> bool {
        let Some(mesh_object) = self.store.read_or(actor, classes::Actor::Mesh, None) else { return false };
        let Some(mesh) = self.posed_mesh(mesh_object) else { return false };
        self.media.bone_data.ref_bone(&self.store, mesh_object, &mesh, bone).is_some()
    }

    pub(crate) fn mesh_to_world(&self, actor: ObjectId, mesh: &PosedMesh) -> Frame {
        let Placement { location, rotation, scale, pre_pivot } = self.drawn_placement(actor);
        mesh_to_world(
            location,
            rotation,
            scale,
            pre_pivot,
            mesh.mesh.scale,
            mesh.mesh.origin,
            mesh.mesh.rot_origin,
        )
    }

    pub(crate) fn render_bounding_sphere(&mut self, actor: ObjectId) -> Value {
        let Placement { location, rotation, scale, pre_pivot } = self.drawn_placement(actor);
        let mesh = self.store.read_or(actor, classes::Actor::Mesh, None);
        let kind = self.animated_mesh(actor).map(|(_, kind)| kind);
        let drawn_mesh = mesh.zip(kind).filter(|_| self.draw_type_of(actor) == Some(EDrawType::Mesh));
        let collision_bounds = self.store.is_a(actor, Kind::Brush) || self.store.is_a(actor, Kind::Projector);
        let fluid = self.store.is_a(actor, Kind::FluidSurfaceInfo);
        // The mesh primitive also requests its instance when the actor supplies the matrix.
        if drawn_mesh.is_some() || (kind.is_some() && !collision_bounds && !fluid) {
            self.ensure_instance(actor);
        }
        let mesh_frame = match drawn_mesh {
            Some((mesh, MeshKind::Skeletal)) => self.posed_mesh(mesh).map(|posed| (posed.mesh.scale, posed.mesh.origin, posed.mesh.rot_origin)),
            Some((mesh, MeshKind::Vertex)) => self.media.bone_data.vertex_frame(&self.store, &self.loader, mesh),
            None => None,
        };
        let frame = match mesh_frame {
            Some((mesh_scale, origin, rot_origin)) => mesh_to_world(location, rotation, scale, pre_pivot, mesh_scale, origin, rot_origin),
            None => actor_to_world(location, rotation, scale, pre_pivot),
        };
        let saved = if collision_bounds {
            None
        } else if fluid {
            let [min, max] = self.fluid_bounds(actor);
            let [x, y, z, radius] = box_sphere(min, max);
            Some([x - location.x, y - location.y, z - location.z, radius])
        } else if let Some(mesh) = mesh {
            kind.and_then(|kind| self.media.bone_data.saved_sphere(&self.store, &self.loader, mesh, kind.class()))
        } else {
            self.store.read_or(actor, classes::Actor::StaticMesh, None).and_then(|mesh| self.media.bone_data.saved_sphere(&self.store, &self.loader, mesh, STATIC_MESH))
        };
        let sphere = saved.unwrap_or_else(|| {
            let (radius, height) = self.store.collision_size(actor);
            [0.0, 0.0, 0.0, (radius * radius + height * height).sqrt()]
        });
        let [x, y, z, w] = transform_sphere(&frame, sphere);
        Value::Struct([w, x, y, z].map(Value::Float).to_vec())
    }

    pub(crate) fn posed_mesh(&mut self, mesh: ObjectId) -> Option<Arc<PosedMesh>> {
        if let Some(found) = self.media.bone_data.meshes.get(&mesh) {
            return found.clone();
        }
        let phase = self.profile_start();
        let read = self.media.bone_data.read_posed_mesh(&self.store, &self.loader, mesh);
        self.profile_phase("load: skeletal mesh bones", phase);
        read
    }

    fn posed_animation(&mut self, animation: ObjectId) -> Option<Arc<PosedAnimation>> {
        if let Some(found) = self.media.bone_data.animations.get(&animation) {
            return found.clone();
        }
        let loader = self.loader.clone();
        let read = loader.loaded_export_by_path_of_class(&self.store.object(animation).path, MESH_ANIMATION).and_then(|(id, export)| {
            let parsed = self.mesh_animation_at(id, export)?;
            let pkg = &loader.package(id).package;
            let bones = parsed.bones.iter().map(|b| pkg.name(b.name).to_ascii_lowercase()).collect();
            Some(Arc::new(PosedAnimation { animation: parsed, bones }))
        });
        self.media.bone_data.animations.insert(animation, read.clone());
        read
    }

    pub(crate) fn mesh_animation_at(&mut self, package: PackageId, export: usize) -> Option<Arc<MeshAnimation>> {
        if let Some(found) = self.media.bone_data.parsed.get(package, export) {
            return found;
        }
        let phase = self.profile_start();
        let loaded = self.loader.package(package);
        let read = loaded.package.exports.get(export).and_then(|e| read_mesh_animation(&loaded.package, &loaded.data, e).ok()).map(Arc::new);
        self.media.bone_data.parsed.insert((package, export), read.clone());
        self.profile_phase("load: mesh animation", phase);
        read
    }

    pub fn mesh_animations(&self) -> MeshAnimations {
        self.media.bone_data.parsed.clone()
    }

    pub fn mesh_animation(&mut self, animation: ObjectId) -> Option<Arc<MeshAnimation>> {
        let (package, export) = self.loader.loaded_export_by_path_of_class(&self.store.object(animation).path, MESH_ANIMATION)?;
        self.mesh_animation_at(package, export)
    }

    pub fn prewarm(&mut self) {
        self.media.bone_data.prewarm_animations(&self.loader);
        self.karma_assets();
    }
}

pub(crate) fn reference_frame(bone: usize, q: [f32; 4], position: [f32; 3]) -> Frame {
    let q = if bone == 0 { q } else { [-q[0], -q[1], -q[2], q[3]] };
    let length = q.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-8);
    Frame::from_quat(q.map(|c| c / length), 1.0, position)
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/bones.rs"]
mod tests;

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/bones/sphere_tests.rs"]
mod sphere_tests;

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/bones/render_sphere_tests.rs"]
mod render_sphere_tests;
