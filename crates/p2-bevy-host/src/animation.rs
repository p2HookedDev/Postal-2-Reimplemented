use p2_render::world::components::{CanvasDrawn, FollowBone, Mirrored};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use bevy::app::{App, Plugin, PostUpdate, Update};
use bevy::asset::{Assets, Handle};
use bevy::camera::primitives::Aabb;
use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
use bevy::ecs::prelude::{Added, ChildOf, Commands, Entity, Has, Local, Query, Ref, Res, ResMut, Resource, SystemSet, With, Without};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::camera::visibility::{Visibility, VisibilitySystems, calculate_bounds};
use bevy::transform::TransformSystems;
use bevy::transform::components::{GlobalTransform, Transform};
use bevy::math::{Mat4, Quat, Vec3};
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes, entity_aabb_from_skinned_mesh_bounds};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::time::Time;
use p2_math::{Rotator, Vector};
use p2_assets::pose::{ChannelLayer, MeshDirection, controlled, lay_channel, subtree};
use p2_assets::{MeshAnimation, SkeletalMesh};
use p2_bevy_assets::{bone_matrices, frame_matrix, scaled_bone_matrices_into, to_bevy, unreal_mesh_matrix, unreal_to_bevy};
use p2_unreal::ObjectId;
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};

use p2_render::effects::liquids::kicks::body_kicks;
use p2_render::effects::liquids::{LiquidMover, LiquidMovers, MoverPart, PlayerBob, Side};
use p2_render::world::frame_facts::FrameFacts;
use p2_render::lighting::lamps::MoverTiles;
use p2_render::world::view::{ActorModel, ChildCamera, FollowActor};
use p2_render::world::world_pass::WorldCamera;
use p2_render::world::scene::{SkinJoint, ZoneCulled};
use p2_host::frame_times::FrameTimes;
use p2_host::settings::{ModernLevel, Settings};
use crate::play::{ActorPose, ChannelPose, Play, PlayWorld};
use attachments::{follow_bones, place_attached};
pub(crate) use attachments::{attached_transform, follow_transform};
pub use attachments::attachment_frame;

mod attachments;
mod drawn_pose;
mod foot_placement;
mod hit_reaction;
mod tessellation;
mod vertex_mesh;
pub use vertex_mesh::{VertexMeshItem, VertexMeshes};

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum AnimationSystems {
    Pose,
}

pub struct AnimationPlugin;

impl Plugin for AnimationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Animated>()
            .init_resource::<VertexMeshes>()
            .init_resource::<Poses>()
            .add_plugins(foot_placement::FootPlacementPlugin)
            .add_plugins(hit_reaction::HitReactionPlugin)
            .add_plugins(tessellation::TessellationPlugin)
            .add_systems(Update, (animate, drawn_pose::apply_layers, pose_joints, follow_bones, place_attached).chain().in_set(AnimationSystems::Pose))
            .add_systems(Update, vertex_mesh::morph_vertex_meshes.in_set(AnimationSystems::Pose))
            .add_systems(
                PostUpdate,
                (
                    skinned_bounds.in_set(VisibilitySystems::CalculateBounds).after(TransformSystems::Propagate).after(calculate_bounds),
                    publish_liquid_movers.after(TransformSystems::Propagate).before(body_kicks),
                    publish_player_bob.before(body_kicks),
                ),
            );
    }
}

const MOST_LIQUID_MOVERS: usize = 48;
const CUT_SCALE: f32 = 0.05;
const CUT_LIMB_RADIUS: f32 = 4.0;
const LIQUID_MOVER_PARTS: [(&str, f32, MoverPart); 8] = [
    ("pelvis", 9.0, MoverPart::Pelvis),
    ("spine", 8.0, MoverPart::Torso),
    ("head", 6.0, MoverPart::Head),
    ("thigh", 5.0, MoverPart::Limb),
    ("calf", 4.0, MoverPart::Limb),
    ("foot", 4.0, MoverPart::Foot(Side::Left)),
    ("forearm", 3.0, MoverPart::Limb),
    ("hand", 3.0, MoverPart::Limb),
];

fn liquid_mover_part(bone: &str) -> Option<(f32, MoverPart)> {
    let has = |name: &str| bone.as_bytes().windows(name.len()).any(|w| w.eq_ignore_ascii_case(name.as_bytes()));
    let &(_, radius, part) = LIQUID_MOVER_PARTS.iter().find(|(name, ..)| has(name))?;
    let part = match part {
        MoverPart::Foot(_) if has(" r ") || has("r foot") => MoverPart::Foot(Side::Right),
        part => part,
    };
    Some((radius, part))
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn publish_liquid_movers(
    poses: Res<Poses>,
    facts: Option<Res<FrameFacts>>,
    play: Res<Play>,
    settings: Option<Res<Settings>>,
    joints: Query<&ChildOf, With<SkinJoint>>,
    sections: Query<(&Visibility, Has<CanvasDrawn>, Has<Mirrored>, &GlobalTransform)>,
    eyes: Query<&GlobalTransform, (With<WorldCamera>, Without<ChildCamera>)>,
    movers: Option<ResMut<LiquidMovers>>,
    mut near: Local<Vec<(f32, LiquidMover)>>,
) {
    let (Some(facts), Some(mut movers)) = (facts, movers) else { return };
    let eye = eyes.iter().next().map_or(Vec3::ZERO, GlobalTransform::translation);
    near.clear();
    for (actor, list) in &poses.joints {
        let (Some(parts), Some(pose)) = (poses.liquid_parts.get(actor), poses.bones.get(actor)) else { continue };
        let body = body_of(*actor);
        let mut section: Option<(Entity, bool, bool, GlobalTransform)> = None;
        for &(bone, entity) in list {
            let (Some(&Some((radius, part))), Some(&matrix)) = (parts.get(bone), pose.get(bone)) else { continue };
            let Ok(parent) = joints.get(entity).map(ChildOf::parent) else { continue };
            if section.is_none_or(|(held, ..)| held != parent) {
                // A model seen only in mirrors is the first-person body: its feet are not posed, so it steps by cadence.
                section = sections.get(parent).ok().map(|(shown, canvas, mirrored, global)| (parent, *shown != Visibility::Hidden && !mirrored, canvas, *global));
            }
            let Some((_, seen, false, global)) = section else { continue };
            // From the pose, not the joint: a hidden model's joints are not written while it stays unseen.
            let local = joint_transform(matrix);
            if local.scale.min_element() < CUT_SCALE || (!seen && part != MoverPart::Pelvis) {
                continue;
            }
            let at = global.transform_point(local.translation);
            let mut key = FxHasher::default();
            (actor, bone).hash(&mut key);
            near.push((at.distance_squared(eye), LiquidMover { key: key.finish(), body, at: Vector::from(to_bevy(at - facts.origin)), radius, seen, part }));
        }
    }
    let gore = settings.is_some_and(|settings| settings.modern_level(ModernLevel::Gore) > 0);
    for limb in play.world().filter(|_| gore).map_or(&[][..], |world| world.severed_limbs()) {
        let body = body_of(limb.actor);
        let at = Vec3::from(to_bevy(limb.at)) + facts.origin;
        near.push((at.distance_squared(eye), LiquidMover { key: body, body, at: limb.at, radius: CUT_LIMB_RADIUS, seen: true, part: MoverPart::Limb }));
    }
    if near.len() > MOST_LIQUID_MOVERS {
        near.select_nth_unstable_by(MOST_LIQUID_MOVERS, |a, b| a.0.total_cmp(&b.0));
        near.truncate(MOST_LIQUID_MOVERS);
    }
    movers.0.clear();
    movers.0.extend(near.iter().map(|&(_, mover)| mover));
}

fn body_of(actor: ObjectId) -> u64 {
    let mut body = FxHasher::default();
    actor.hash(&mut body);
    body.finish()
}

fn publish_player_bob(play: Res<Play>, bob: Option<ResMut<PlayerBob>>) {
    if let Some(mut bob) = bob {
        bob.0 = play.world().and_then(PlayWorld::view_bob).map(|(actor, time)| (body_of(actor), time));
    }
}

#[derive(Resource, Default)]
pub struct Animated(pub Vec<AnimatedMesh>);

#[derive(Resource, Default)]
struct Poses {
    bones: FxHashMap<ObjectId, Vec<Mat4>>,
    changed: FxHashSet<ObjectId>,
    names: FxHashMap<ObjectId, Arc<[String]>>,
    liquid_parts: FxHashMap<ObjectId, Arc<[Option<(f32, MoverPart)>]>>,
    aliases: FxHashMap<ObjectId, Arc<[(String, usize, Mat4)]>>,
    joints: FxHashMap<ObjectId, Vec<(usize, Entity)>>,
    slots: FxHashMap<ObjectId, Vec<(p2_unreal::NameId, usize, Mat4)>>,
    moved: FxHashSet<ObjectId>,
    relayer: FxHashSet<ObjectId>,
    animated: FxHashMap<ObjectId, Vec<Mat4>>,
}

impl Poses {
    fn note(&mut self, actor: ObjectId, item: &AnimatedMesh) {
        self.names.entry(actor).or_insert_with(|| Arc::clone(&item.bone_names));
        self.liquid_parts.entry(actor).or_insert_with(|| Arc::clone(&item.liquid_parts));
        self.aliases.entry(actor).or_insert_with(|| Arc::clone(&item.aliases));
    }

    fn forget(&mut self, actor: ObjectId) {
        self.bones.remove(&actor);
        self.names.remove(&actor);
        self.liquid_parts.remove(&actor);
        self.aliases.remove(&actor);
        self.joints.remove(&actor);
        self.slots.remove(&actor);
        self.animated.remove(&actor);
    }
}

#[derive(Clone)]
pub struct AnimatedMesh {
    pub meshes: Vec<Handle<Mesh>>,
    pub mesh: Arc<SkeletalMesh>,
    pub animation: Arc<MeshAnimation>,
    pub sequence: usize,
    pub bone_map: Vec<Option<usize>>,
    pub inverse_bind: Vec<Mat4>,
    pub actor: Option<ObjectId>,
    parents: Arc<[usize]>,
    bone_names: Arc<[String]>,
    liquid_parts: Arc<[Option<(f32, MoverPart)>]>,
    aliases: Arc<[(String, usize, Mat4)]>,
    vm_bone_maps: FxHashMap<Arc<str>, Arc<[Option<usize>]>>,
    subtrees: FxHashMap<Arc<str>, Arc<[bool]>>,
    last_pose: Option<u64>,
    bone_indices: FxHashMap<Arc<str>, Option<usize>>,
    bone_scales: Vec<f32>,
    local_scratch: Vec<LocalBone>,
    channel_scratch: Vec<LocalBone>,
    frame_scratch: Vec<p2_assets::pose::Frame>,
    spare_pose: Vec<Mat4>,
}

impl AnimatedMesh {
    pub fn new(
        meshes: Vec<Handle<Mesh>>,
        mesh: Arc<SkeletalMesh>,
        animation: Arc<MeshAnimation>,
        sequence: usize,
        mesh_bone_name: impl Fn(usize) -> String,
        animation_bone_name: impl Fn(usize) -> String,
    ) -> Self {
        let animation_names: Vec<String> =
            (0..animation.bones.len()).map(|i| animation_bone_name(i).to_ascii_lowercase()).collect();
        let bone_names: Arc<[String]> = (0..mesh.bones.len()).map(|i| mesh_bone_name(i).to_ascii_lowercase()).collect();
        let bone_map = map_bones(&bone_names, &animation_names);
        let parents: Arc<[usize]> = mesh.bones.iter().map(|b| b.parent).collect();
        let local: Vec<_> = mesh.bones.iter().map(|b| (b.orientation, b.position)).collect();
        let inverse_bind = bone_matrices(&parents, &local).iter().map(Mat4::inverse).collect();
        let liquid_parts = bone_names.iter().map(|name| liquid_mover_part(name)).collect();
        Self {
            meshes,
            mesh,
            animation,
            sequence,
            bone_map,
            inverse_bind,
            actor: None,
            parents,
            bone_names,
            liquid_parts,
            aliases: Arc::new([]),
            vm_bone_maps: FxHashMap::default(),
            subtrees: FxHashMap::default(),
            last_pose: None,
            bone_indices: FxHashMap::default(),
            bone_scales: Vec::new(),
            local_scratch: Vec::new(),
            channel_scratch: Vec::new(),
            frame_scratch: Vec::new(),
            spare_pose: Vec::new(),
        }
    }

    pub fn with_aliases(mut self, name: impl Fn(usize) -> String) -> Self {
        self.aliases = self
            .mesh
            .attach_aliases
            .iter()
            .filter_map(|a| {
                let bone = name(a.bone).to_ascii_lowercase();
                let index = self.bone_names.iter().position(|n| *n == bone)?;
                let [origin, x, y, z] = a.coords.map(Vec3::from_array);
                let tag = Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), origin.extend(1.0));
                Some((name(a.alias).to_ascii_lowercase(), index, tag))
            })
            .collect();
        self
    }

    pub fn bone_pose(&self, frame: f32) -> Vec<Mat4> {
        let mut local = Vec::new();
        self.local_pose(&self.animation, self.sequence, frame, &self.bone_map, &mut local);
        bone_matrices(&self.parents, &local)
    }

    fn local_pose(&self, animation: &MeshAnimation, sequence: usize, frame: f32, bone_map: &[Option<usize>], out: &mut Vec<LocalBone>) {
        let pose = animation.pose_at(sequence, frame);
        out.clear();
        out.extend(
            self.mesh
                .bones
                .iter()
                .zip(bone_map)
                .map(|(bone, track)| track.and_then(|t| pose.get(t)).unwrap_or((bone.orientation, bone.position))),
        );
    }

    fn bone_index(&mut self, name: &Arc<str>) -> Option<usize> {
        let bone_names = &self.bone_names;
        *self.bone_indices.entry(Arc::clone(name)).or_insert_with(|| bone_names.iter().position(|bone| **bone == **name))
    }

    fn scale_bones(&mut self, scales: &[(Arc<str>, f32)]) {
        self.bone_scales.clear();
        self.bone_scales.resize(self.bone_names.len(), 1.0);
        for (bone, scale) in scales {
            if let Some(index) = self.bone_index(bone)
                && let Some(factor) = self.bone_scales.get_mut(index)
            {
                *factor *= scale;
            }
        }
    }

    fn subtree(&mut self, start: &str) -> Arc<[bool]> {
        if let Some(inside) = self.subtrees.get(start) {
            return Arc::clone(inside);
        }
        let inside: Arc<[bool]> = subtree(&self.parents, self.bone_names.iter().position(|name| name == start)).into();
        self.subtrees.insert(Arc::from(start), Arc::clone(&inside));
        inside
    }
}

type LocalBone = ([f32; 4], [f32; 3]);

fn map_bones(bone_names: &[String], animation_names: &[String]) -> Vec<Option<usize>> {
    bone_names.iter().map(|name| animation_names.iter().position(|n| n == name)).collect()
}

const POSED_AT_ONCE: usize = 16;

#[derive(Default)]
struct PoseScratch {
    times: Vec<f32>,
    posed: Vec<Option<Vec<Mat4>>>,
    generation: u64,
}

#[derive(Resource, Default)]
pub struct FreeRunPoses;

enum PoseWork<'a> {
    Keep,
    Ragdoll(std::borrow::Cow<'a, [p2_assets::pose::Frame]>),
    Channels(&'a ActorPose, usize),
    Reference,
    Free,
}

fn pose_mesh(item: &mut AnimatedMesh, work: &PoseWork, shown_times: &[f32], elapsed: f32) -> Option<Vec<Mat4>> {
    match work {
        PoseWork::Keep => None,
        PoseWork::Ragdoll(bones) => {
            let mut key = FxHasher::default();
            bones.iter().for_each(|b| b.axes.iter().chain([&b.origin]).flatten().for_each(|c| c.to_bits().hash(&mut key)));
            let key = Some(key.finish());
            if key == item.last_pose {
                return None;
            }
            item.last_pose = key;
            let mut pose = std::mem::take(&mut item.spare_pose);
            pose.clear();
            pose.extend(bones.iter().map(frame_matrix));
            Some(pose)
        }
        PoseWork::Channels(actor_pose, from) => {
            let ActorPose { scales, controls, directions, root_pin, .. } = actor_pose;
            let shown = |index: usize, channel: &ChannelPose| shown_times.get(from + index).copied().unwrap_or(channel.time);
            let mut key = FxHasher::default();
            for (index, (channel, alpha, bone)) in pose_channels(actor_pose).enumerate() {
                (Arc::as_ptr(&channel.animation), channel.sequence, shown(index, channel).to_bits(), alpha.to_bits(), bone).hash(&mut key);
                channel.tween.as_ref().map(|(from, weight)| (Arc::as_ptr(from).addr(), weight.to_bits())).hash(&mut key);
            }
            scales.iter().for_each(|(bone, scale)| (&**bone, scale.to_bits()).hash(&mut key));
            for (bone, control) in controls {
                let location: [f32; 3] = control.location.into();
                (&**bone, <[i32; 3]>::from(control.rotation), control.rotation_alpha.to_bits(), location.map(f32::to_bits), control.location_alpha.to_bits()).hash(&mut key);
            }
            for (bone, direction) in directions {
                (&**bone, direction.axes.map(|axis| axis.map(f32::to_bits)), direction.offset.map(f32::to_bits)).hash(&mut key);
            }
            root_pin.map(|pin| pin.map(f32::to_bits)).hash(&mut key);
            let key = Some(key.finish());
            if key == item.last_pose {
                return None;
            }
            item.last_pose = key;
            let mut local = std::mem::take(&mut item.local_scratch);
            let mut channel_pose = std::mem::take(&mut item.channel_scratch);
            local.clear();
            local.extend(item.mesh.bones.iter().map(|bone| (bone.orientation, bone.position)));
            let based = actor_pose.base.is_some();
            for (index, (channel, alpha, bone)) in pose_channels(actor_pose).enumerate() {
                let map = Arc::clone(item.vm_bone_maps.entry(Arc::clone(&channel.animation.path)).or_insert_with(|| map_bones(&item.bone_names, &channel.animation.bone_names).into()));
                item.local_pose(&channel.animation.animation, channel.sequence, shown(index, channel), &map, &mut channel_pose);
                let bones = (!based || index > 0).then(|| item.subtree(bone));
                let tween = channel.tween.as_ref().map(|(from, weight)| (&from[..], *weight));
                lay_channel(&mut local, &mut channel_pose, ChannelLayer { tracks: &map, tween, blend: bones.as_deref().map(|bones| (alpha, bones)) });
            }
            if let Some(pin) = root_pin
                && let Some(root) = local.first_mut()
            {
                root.1 = *pin;
            }
            item.scale_bones(scales);
            for (bone, control) in controls {
                if let Some(index) = item.bone_index(bone)
                    && let Some(posed) = local.get_mut(index)
                {
                    *posed = controlled(*posed, control.rotation.into(), control.rotation_alpha, control.location.into(), control.location_alpha);
                }
            }
            let directions: Vec<(usize, MeshDirection)> = directions.iter().filter_map(|(bone, direction)| Some((item.bone_index(bone)?, *direction))).collect();
            let mut pose = std::mem::take(&mut item.spare_pose);
            let factors = &item.bone_scales;
            scaled_bone_matrices_into(&item.parents, &local, |bone| factors.get(bone).copied().unwrap_or(1.0), &directions, &mut item.frame_scratch, &mut pose);
            item.local_scratch = local;
            item.channel_scratch = channel_pose;
            Some(pose)
        }
        PoseWork::Reference => {
            const REFERENCE: Option<u64> = Some(0);
            if item.last_pose == REFERENCE {
                return None;
            }
            item.last_pose = REFERENCE;
            let mut local = std::mem::take(&mut item.local_scratch);
            local.clear();
            local.extend(item.mesh.bones.iter().map(|bone| (bone.orientation, bone.position)));
            let mut pose = std::mem::take(&mut item.spare_pose);
            let factors = &item.bone_scales;
            scaled_bone_matrices_into(&item.parents, &local, |bone| factors.get(bone).copied().unwrap_or(1.0), &[], &mut item.frame_scratch, &mut pose);
            item.local_scratch = local;
            Some(pose)
        }
        PoseWork::Free => {
            let frame = elapsed * item.animation.sequences.get(item.sequence)?.rate;
            let mut local = std::mem::take(&mut item.local_scratch);
            item.local_pose(&item.animation, item.sequence, frame, &item.bone_map, &mut local);
            let mut pose = std::mem::take(&mut item.spare_pose);
            scaled_bone_matrices_into(&item.parents, &local, |_| 1.0, &[], &mut item.frame_scratch, &mut pose);
            item.local_scratch = local;
            Some(pose)
        }
    }
}

fn pose_channels(pose: &ActorPose) -> impl Iterator<Item = (&ChannelPose, f32, &str)> {
    pose.base.iter().map(|channel| (channel, 1.0, "")).chain(pose.blends.iter().map(|(channel, alpha, bone)| (channel, *alpha, &**bone)))
}

fn pose_work<'a>(item: &AnimatedMesh, world: &'a PlayWorld, shown_times: &mut Vec<f32>) -> PoseWork<'a> {
    let Some(actor) = item.actor else { return PoseWork::Keep };
    if let Some(bones) = world.shown_ragdoll(actor) {
        return PoseWork::Ragdoll(bones);
    }
    match world.pose(actor) {
        None => PoseWork::Keep,
        Some(None) => PoseWork::Reference,
        Some(Some(pose)) => {
            let from = shown_times.len();
            shown_times.extend(pose_channels(pose).enumerate().map(|(index, (channel, ..))| world.shown.channel_time(actor, index, channel)));
            PoseWork::Channels(pose, from)
        }
    }
}

pub(crate) fn first_joints(item: &mut AnimatedMesh, world: &PlayWorld) -> Option<Arc<[Transform]>> {
    let mut shown_times = Vec::new();
    let work = pose_work(item, world, &mut shown_times);
    let bones = pose_mesh(item, &work, &shown_times, 0.0)?;
    item.last_pose = None;
    Some(bones.into_iter().map(joint_transform).collect())
}

fn animate(
    time: Res<Time>,
    mut animated: ResMut<Animated>,
    play: Res<Play>,
    free_run: Option<Res<FreeRunPoses>>,
    mut poses: ResMut<Poses>,
    mut times: ResMut<FrameTimes>,
    mut scratch: Local<PoseScratch>,
) {
    let started = std::time::Instant::now();
    let world = play.world();
    let poses = &mut *poses;
    let scratch = &mut *scratch;
    poses.changed.clear();
    if let Some(world) = world {
        animated.0.retain(|item| match item.actor {
            Some(actor) if world.is_gone(actor) => {
                poses.forget(actor);
                false
            }
            _ => true,
        });
    }
    if scratch.generation != play.generation() {
        scratch.generation = play.generation();
        poses.names.clear();
        poses.liquid_parts.clear();
        poses.aliases.clear();
        let live: FxHashSet<ObjectId> = animated.0.iter().filter_map(|item| item.actor).collect();
        poses.bones.retain(|actor, _| live.contains(actor));
        poses.joints.retain(|actor, _| live.contains(actor));
        poses.animated.retain(|actor, _| live.contains(actor));
        for item in &animated.0 {
            if let Some(actor) = item.actor {
                poses.note(actor, item);
            }
        }
    }
    let shown_times = &mut scratch.times;
    shown_times.clear();
    let work: Vec<PoseWork> = animated
        .0
        .iter()
        .map(|item| match world {
            Some(world) => pose_work(item, world, shown_times),
            None if free_run.is_some() && item.actor.is_some() => PoseWork::Free,
            None => PoseWork::Keep,
        })
        .collect();
    let (shown_times, elapsed) = (&*shown_times, time.elapsed_secs());
    let posed = &mut scratch.posed;
    posed.clear();
    posed.resize_with(work.len(), || None);
    let pose_all = |items: &mut [AnimatedMesh], work: &[PoseWork], posed: &mut [Option<Vec<Mat4>>]| {
        for ((item, work), posed) in items.iter_mut().zip(work).zip(posed) {
            *posed = pose_mesh(item, work, shown_times, elapsed);
        }
    };
    if work.len() < POSED_AT_ONCE {
        pose_all(&mut animated.0, &work, posed);
    } else {
        let pool = bevy::tasks::ComputeTaskPool::get();
        let share = work.len().div_ceil(pool.thread_num().max(1)).max(POSED_AT_ONCE / 2);
        let pose_all = &pose_all;
        pool.scope(|scope| {
            for ((items, work), posed) in animated.0.chunks_mut(share).zip(work.chunks(share)).zip(posed.chunks_mut(share)) {
                scope.spawn(async move { pose_all(items, work, posed) });
            }
        });
    }
    drop(work);
    for (item, pose) in animated.0.iter_mut().zip(posed.drain(..)) {
        if let (Some(actor), Some(pose)) = (item.actor, pose) {
            if let Some(spare) = poses.bones.insert(actor, pose) {
                item.spare_pose = spare;
            }
            poses.animated.remove(&actor);
            poses.changed.insert(actor);
            poses.note(actor, item);
        }
    }
    times.add("animate", started);
}

/// As retail, culled models stay unposed, except while lamp shadow tiles draw and for actors the HUD draws.
#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn pose_joints(
    mut poses: ResMut<Poses>,
    mut times: ResMut<FrameTimes>,
    new_joints: Query<(Entity, &SkinJoint), Added<SkinJoint>>,
    mut transforms: Query<&mut Transform, With<SkinJoint>>,
    (models, on_hud): (Query<(&ActorModel, &Visibility), With<ZoneCulled>>, Query<&FollowActor, With<CanvasDrawn>>),
    lamp_tiles: Option<Res<MoverTiles>>,
    mut hidden: Local<FxHashSet<ObjectId>>,
    mut unposed: Local<FxHashSet<ObjectId>>,
    mut shown_again: Local<Vec<ObjectId>>,
) {
    let started = std::time::Instant::now();
    let poses = &mut *poses;
    poses.moved.clear();
    for (entity, joint) in &new_joints {
        poses.joints.entry(joint.actor).or_default().push((joint.bone, entity));
        if let Some(&bone) = poses.bones.get(&joint.actor).and_then(|pose| pose.get(joint.bone))
            && let Ok(mut transform) = transforms.get_mut(entity)
        {
            transform.set_if_neq(joint_transform(bone));
        }
        poses.moved.insert(joint.actor);
    }
    hidden.clear();
    if lamp_tiles.is_none_or(|tiles| tiles.counts().0 == 0) {
        hidden.extend(models.iter().filter(|(_, shown)| **shown == Visibility::Hidden).map(|(model, _)| model.0));
        for follow in &on_hud {
            hidden.remove(&follow.actor);
        }
    }
    shown_again.clear();
    shown_again.extend(unposed.extract_if(|actor| !hidden.contains(actor)));
    for actor in poses.changed.iter().chain(shown_again.iter()) {
        if hidden.contains(actor) {
            unposed.insert(*actor);
            continue;
        }
        let (Some(pose), Some(joints)) = (poses.bones.get(actor), poses.joints.get_mut(actor)) else { continue };
        joints.retain(|&(bone, entity)| {
            let Ok(mut transform) = transforms.get_mut(entity) else { return false };
            if let Some(&matrix) = pose.get(bone) {
                transform.set_if_neq(joint_transform(matrix));
            }
            true
        });
        poses.moved.insert(*actor);
    }
    times.add("pose joints", started);
}

/// A zero-scaled bone keeps no rotation: glam would divide by the scale, and NaN bounds hide the body.
fn joint_transform(matrix: Mat4) -> Transform {
    let transform = unreal_to_bevy(matrix);
    if transform.rotation.is_finite() { transform } else { Transform { rotation: Quat::IDENTITY, ..transform } }
}

fn skinned_bounds(
    poses: Res<Poses>,
    inverse_bindposes: Res<Assets<SkinnedMeshInverseBindposes>>,
    meshes: Res<Assets<Mesh>>,
    mut sections: Query<(&mut Aabb, &Mesh3d, &SkinnedMesh, &GlobalTransform, &FollowActor)>,
    joints: Query<&GlobalTransform>,
    mut times: ResMut<FrameTimes>,
) {
    let started = std::time::Instant::now();
    for (mut aabb, mesh, skinned, global, follow) in &mut sections {
        if !(aabb.is_added() || poses.moved.contains(&follow.actor)) {
            continue;
        }
        let (Some(bindposes), Some(mesh)) = (inverse_bindposes.get(&skinned.inverse_bindposes), meshes.get(mesh)) else { continue };
        if let Ok(bounds) = entity_aabb_from_skinned_mesh_bounds(&joints, mesh, skinned, bindposes, Some(global)) {
            aabb.set_if_neq(bounds.into());
        }
    }
    times.add("skinned bounds", started);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_liquid_mover_sits_where_the_pose_puts_its_bone_even_while_the_joint_is_not_written() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = bevy::ecs::world::World::new();
        let actor = ObjectId::from_index(1);
        let section = world.spawn((Visibility::Inherited, GlobalTransform::from_translation(Vec3::new(10.0, 0.0, 0.0)))).id();
        let joint = world.spawn((Transform::default(), SkinJoint { actor, bone: 0 }, ChildOf(section))).id();
        let bone = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        let mut poses = Poses::default();
        poses.bones.insert(actor, vec![bone]);
        poses.joints.insert(actor, vec![(0, joint)]);
        poses.liquid_parts.insert(actor, Arc::from([Some((9.0, MoverPart::Pelvis))]));
        world.insert_resource(poses);
        world.init_resource::<FrameFacts>();
        world.init_resource::<Play>();
        world.init_resource::<LiquidMovers>();
        world.run_system_once(publish_liquid_movers).expect("the movers are published");
        let movers = &world.resource::<LiquidMovers>().0;
        let at = Vector::from(to_bevy(Vec3::new(10.0, 0.0, 0.0) + joint_transform(bone).translation));
        assert_eq!(movers.iter().map(|mover| (mover.at, mover.part)).collect::<Vec<_>>(), vec![(at, MoverPart::Pelvis)]);
    }

    #[test]
    fn the_first_person_body_seen_only_in_mirrors_is_published_unseen_by_its_pelvis_alone() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = bevy::ecs::world::World::new();
        let actor = ObjectId::from_index(1);
        let section = world.spawn((Visibility::Inherited, Mirrored, GlobalTransform::IDENTITY)).id();
        let joints = [0, 1].map(|bone| world.spawn((Transform::default(), SkinJoint { actor, bone }, ChildOf(section))).id());
        let mut poses = Poses::default();
        poses.bones.insert(actor, vec![Mat4::IDENTITY; 2]);
        poses.joints.insert(actor, vec![(0, joints[0]), (1, joints[1])]);
        poses.liquid_parts.insert(actor, Arc::from([Some((9.0, MoverPart::Pelvis)), Some((4.0, MoverPart::Limb))]));
        world.insert_resource(poses);
        world.init_resource::<FrameFacts>();
        world.init_resource::<Play>();
        world.init_resource::<LiquidMovers>();
        world.run_system_once(publish_liquid_movers).expect("the movers are published");
        let movers = &world.resource::<LiquidMovers>().0;
        assert_eq!(movers.iter().map(|mover| (mover.part, mover.seen)).collect::<Vec<_>>(), vec![(MoverPart::Pelvis, false)]);
    }

    #[test]
    fn a_skeleton_hidden_by_zone_culling_keeps_its_joints_until_shown_then_takes_the_whole_pose() {
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<Poses>();
        world.init_resource::<FrameTimes>();
        let actor = ObjectId::from_index(1);
        let model = world.spawn((ActorModel(actor), culled(), Visibility::Hidden)).id();
        let joint = world.spawn((Transform::default(), SkinJoint { actor, bone: 0 })).id();
        let system = world.register_system(pose_joints);

        set_pose(&mut world, actor, 1.0);
        world.run_system(system).expect("the joints are posed");
        assert_eq!(joint_at(&world, joint), Some(joint_transform(posed(1.0)).translation));

        set_pose(&mut world, actor, 2.0);
        world.run_system(system).expect("the joints are posed");
        assert_eq!(joint_at(&world, joint), Some(joint_transform(posed(1.0)).translation));

        world.resource_mut::<Poses>().changed.clear();
        world.entity_mut(model).insert(Visibility::Inherited);
        world.run_system(system).expect("the joints are posed");
        assert_eq!(joint_at(&world, joint), Some(joint_transform(posed(2.0)).translation));
    }

    #[test]
    fn an_actor_the_hud_draws_is_posed_while_its_world_model_is_culled() {
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<Poses>();
        world.init_resource::<FrameTimes>();
        let actor = ObjectId::from_index(1);
        world.spawn((ActorModel(actor), culled(), Visibility::Hidden));
        let follow = FollowActor { actor, scale: Vector::default(), pre_pivot: Vector::default(), skeletal: None };
        world.spawn((follow, CanvasDrawn(0)));
        let joint = world.spawn((Transform::default(), SkinJoint { actor, bone: 0 })).id();
        let system = world.register_system(pose_joints);

        set_pose(&mut world, actor, 1.0);
        world.run_system(system).expect("the joints are posed");
        set_pose(&mut world, actor, 2.0);
        world.run_system(system).expect("the joints are posed");
        assert_eq!(joint_at(&world, joint), Some(joint_transform(posed(2.0)).translation));
    }

    fn culled() -> ZoneCulled {
        ZoneCulled { zones: Vec::new(), min: [0.0; 3], max: [0.0; 3], only_from: None }
    }

    fn posed(x: f32) -> Mat4 {
        Mat4::from_translation(Vec3::new(x, 0.0, 0.0))
    }

    fn set_pose(world: &mut bevy::ecs::world::World, actor: ObjectId, x: f32) {
        let mut poses = world.resource_mut::<Poses>();
        poses.bones.insert(actor, vec![posed(x)]);
        poses.changed.insert(actor);
    }

    fn joint_at(world: &bevy::ecs::world::World, joint: Entity) -> Option<Vec3> {
        world.get::<Transform>(joint).map(|placed| placed.translation)
    }

    #[test]
    fn body_bones_push_liquid_by_their_size_and_part() {
        let parts = ["Bip01 Pelvis", "Bip01 Spine2", "Bip01 Head", "Bip01 L Forearm", "bip01 r foot", "Bip01 L Foot", "R Foot", "Bip01 L Finger0", "Bip01 Neck"].map(liquid_mover_part);
        let expected = [
            Some((9.0, MoverPart::Pelvis)),
            Some((8.0, MoverPart::Torso)),
            Some((6.0, MoverPart::Head)),
            Some((3.0, MoverPart::Limb)),
            Some((4.0, MoverPart::Foot(Side::Right))),
            Some((4.0, MoverPart::Foot(Side::Left))),
            Some((4.0, MoverPart::Foot(Side::Right))),
            None,
            None,
        ];
        assert_eq!(parts, expected);
    }

    #[test]
    fn the_drawn_pose_is_the_game_pose_bit_for_bit() {
        let local = [([0.1, 0.2, 0.3, 0.927], [1.0, 2.0, 3.0]), ([0.0, 0.0, 0.383, 0.924], [10.0, 0.0, 0.0]), ([0.5, 0.0, 0.0, 0.866], [0.0, 5.0, 0.0])];
        let parents = [0, 0, 1];
        let scale = |bone: usize| [1.0_f32, 1.5, 0.5][bone];
        let directions = [(1, MeshDirection { axes: [[0.0, 0.6, 0.8], [0.0, -0.8, 0.6], [1.0, 0.0, 0.0]], offset: [1.0, -2.0, 3.0] })];
        let bits = |matrices: &[Mat4]| matrices.iter().map(|m| m.to_cols_array().map(f32::to_bits)).collect::<Vec<_>>();
        let (mut frames, mut drawn) = (Vec::new(), Vec::new());
        scaled_bone_matrices_into(&parents, &local, scale, &directions, &mut frames, &mut drawn);
        let game: Vec<Mat4> = p2_assets::pose::bone_frames(&parents, &local, scale, &directions).iter().map(frame_matrix).collect();
        assert_eq!(bits(&drawn), bits(&game));
        let reference: Vec<Mat4> = p2_assets::pose::bone_frames(&parents, &local, |_| 1.0, &[]).iter().map(frame_matrix).collect();
        assert_eq!(bits(&bone_matrices(&parents, &local)), bits(&reference));
    }

    #[test]
    fn a_bone_scaled_to_nothing_gives_a_finite_joint() {
        let matrix = Mat4::from_scale_rotation_translation(Vec3::ZERO, Quat::from_rotation_z(0.7), Vec3::new(1.0, 2.0, 3.0));
        assert!(!unreal_to_bevy(matrix).rotation.is_finite(), "glam no longer makes NaN here");
        let joint = joint_transform(matrix);
        assert!(joint.rotation.is_finite() && joint.scale == Vec3::ZERO && joint.translation.is_finite(), "{joint:?}");
        let attached = attachment_frame(Mat4::IDENTITY, matrix, [0.0; 3].into(), [0; 3].into());
        assert!(attached.is_finite(), "{attached}");
    }

    #[test]
    fn blending_reaches_only_the_marked_bones() {
        let base = vec![([0.0, 0.0, 0.0, 1.0], [0.0; 3]); 2];
        let over = vec![([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0]); 2];
        let mut blended = base.clone();
        p2_assets::pose::blend_local(&mut blended, &over, 0.5, &[false, true]);
        assert_eq!(blended[0], base[0]);
        assert_eq!(blended[1].1, [5.0, 0.0, 0.0]);
    }

    #[test]
    fn an_actor_without_animation_stands_in_its_reference_pose() {
        use p2_assets::Bone;
        let bone = |parent, position| Bone { name: 0, parent, num_children: 0, orientation: [0.0, 0.0, 0.0, 1.0], position };
        let mesh = SkeletalMesh {
            materials: Vec::new(),
            scale: Vector::new(1.0, 1.0, 1.0),
            origin: Vector::ZERO,
            rot_origin: Rotator::ZERO,
            positions: Vec::new(),
            influences: Vec::new(),
            influence_starts: Vec::new(),
            wedges: Vec::new(),
            indices: Vec::new(),
            sections: Vec::new(),
            bones: vec![bone(0, [0.0; 3]), bone(0, [10.0, 0.0, 0.0])],
            default_animation: 0,
            attach_aliases: Vec::new(),
        };
        let walk = MeshAnimation { version: 0, bones: Vec::new(), sequences: Vec::new() };
        let mut item = AnimatedMesh::new(Vec::new(), Arc::new(mesh), Arc::new(walk), 0, |i| format!("b{i}"), |i| format!("b{i}"));
        let actor = ObjectId::from_index(1);
        item.actor = Some(actor);
        let mut world = PlayWorld::with_actors([]);
        world.read_pose(actor, None);
        let mut times = Vec::new();
        let work = pose_work(&item, &world, &mut times);
        let bones = pose_mesh(&mut item, &work, &times, 1.0).expect("the first frame poses");
        assert!(bones[1].abs_diff_eq(item.inverse_bind[1].inverse(), 1e-5), "{}", bones[1]);
        assert!(pose_mesh(&mut item, &work, &times, 2.0).is_none(), "an unchanged pose is not posed again");
    }
}