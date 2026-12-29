use super::*;
use super::drawn_pose::told_bone;
use bevy::camera::visibility::RenderLayers;
use p2_render::world::components::{CanvasDrawn, Mirrored, StaticActor, UNSEEN_LAYER};
use crate::play::{BoneFrame, Seen, axes_matrix};

pub(crate) fn follow_transform(follow: &FollowBone, body: Mat4, bone: Mat4) -> Transform {
    follow_transform_at(follow, follow_frame(follow, body, bone))
}

fn follow_frame(follow: &FollowBone, body: Mat4, bone: Mat4) -> Mat4 {
    attachment_frame(body, bone, follow.relative_location, follow.relative_rotation)
}

fn follow_transform_at(follow: &FollowBone, frame: Mat4) -> Transform {
    skeletal_transform(frame, follow.scale, follow.pre_pivot, (follow.mesh_scale, follow.origin, follow.rot_origin))
}

fn skeletal_transform(frame: Mat4, scale: Vector, pre_pivot: Vector, (mesh_scale, origin, rot_origin): (Vector, Vector, Rotator)) -> Transform {
    let (_, rotation, position) = frame.to_scale_rotation_translation();
    unreal_to_bevy(unreal_mesh_matrix(position.to_array().into(), Mat4::from_quat(rotation), scale, pre_pivot, mesh_scale, origin, rot_origin))
}

pub(super) fn follow_bones(
    mut commands: Commands,
    poses: Res<Poses>,
    mut play: ResMut<Play>,
    mut attached: Query<(Entity, Ref<FollowBone>, &mut Transform, &mut Visibility, Option<&RenderLayers>, Has<Mirrored>)>,
) {
    let mut world = play.world_mut();
    for (entity, follow, mut transform, mut shown, layers, was_mirrored) in &mut attached {
        let world = world.as_deref_mut();
        let base = world.as_deref().and_then(|world| world.actor(follow.base));
        let own = world.as_deref().and_then(|world| world.actor(follow.actor));
        if base.is_some_and(|base| base.gone) || own.is_some_and(|own| own.gone) {
            commands.entity(entity).despawn();
            continue;
        }
        if let Some(own) = own
            && own.attachment.as_ref().is_none_or(|attachment| attachment.base != follow.base)
        {
            let skeletal = Some((follow.mesh_scale, follow.origin, follow.rot_origin));
            let mut detached = commands.entity(entity);
            detached.remove::<FollowBone>().insert(FollowActor { actor: follow.actor, scale: follow.scale, pre_pivot: follow.pre_pivot, skeletal });
            if let Some(layers) = layers.filter(|layers| layers.intersects(&RenderLayers::layer(UNSEEN_LAYER))) {
                detached.insert(layers.clone().without(UNSEEN_LAYER).with(0));
            }
            continue;
        }
        if base.is_some() || own.is_some() {
            let seen = [base, own].into_iter().flatten().map(|frame| frame.seen).max().unwrap_or(Seen::Everywhere);
            shown.set_if_neq(if seen == Seen::Nowhere { Visibility::Hidden } else { Visibility::Inherited });
            let mirrored = seen == Seen::InChildScenes;
            if mirrored != was_mirrored {
                if mirrored {
                    commands.entity(entity).try_insert(Mirrored);
                } else {
                    commands.entity(entity).try_remove::<Mirrored>();
                }
            }
        }
        let Some(&bone) = poses.bones.get(&follow.base).and_then(|pose| pose.get(follow.bone)) else { continue };
        let placed = base.and(world.as_deref()).and_then(|world| Some((world.natives.read(follow.base, p2_unreal::classes::Actor::PrePivot), world.place(follow.base)?)));
        let body = placed
            .and_then(|(pre_pivot, (location, rotation))| FollowActor { pre_pivot, ..follow.base_follow }.mesh_matrix(location, rotation))
            .unwrap_or(follow.body);
        let frame = follow_frame(&follow, body, bone);
        if let Some(world) = world {
            let told = told_bone(&poses.animated, follow.base, follow.bone, bone);
            let told = if told == bone { frame } else { follow_frame(&follow, body, told) };
            world.shown.places.put_on_bone(follow.actor, follow.base, BoneFrame::of(told), BoneFrame::of(frame));
        }
        transform.set_if_neq(follow_transform_at(&follow, frame));
    }
}

pub(super) fn place_attached(
    mut poses: ResMut<Poses>,
    mut play: ResMut<Play>,
    mut models: Query<(Entity, Ref<FollowActor>, &mut Transform), (Without<StaticActor>, Without<CanvasDrawn>)>,
    on_bones: Query<&FollowBone>,
    mut buffers: Local<AttachedBuffers>,
) {
    let play_generation = play.generation();
    let Some(world) = play.world_mut() else { return };
    let poses = &mut *poses;
    let AttachedBuffers { generation, bone_bodies, bases, due_models, skeletal_models, emitters, placed } = &mut *buffers;
    if *generation != play_generation {
        *generation = play_generation;
        poses.slots.clear();
    }
    placed.clear();
    bone_bodies.clear();
    bases.clear();
    due_models.clear();
    skeletal_models.clear();
    emitters.clear();
    bone_bodies.extend(on_bones.iter().filter_map(|follow| {
        let place = world.shown.places.bone_frame(follow.actor)?;
        let rotation = axes_matrix(place.axes, Vec3::ZERO);
        let body = unreal_mesh_matrix(place.location, rotation, follow.scale, follow.pre_pivot, follow.mesh_scale, follow.origin, follow.rot_origin);
        Some((follow.actor, body))
    }));
    let bone_bodies = &*bone_bodies;
    emitters.extend(world.watched().chain(world.arriving_emitters()).filter_map(|actor| Some((actor, world.actor(actor)?.attachment.as_ref()?.base))));
    for (entity, follow, ..) in &models {
        if let Some(attachment) = world.actor(follow.actor).and_then(|actor| actor.attachment.as_ref()) {
            due_models.push(entity);
            bases.insert(attachment.base, None);
        }
        if follow.skeletal.is_some() {
            skeletal_models.push((follow.actor, entity));
        }
    }
    bases.extend(emitters.iter().map(|&(_, base)| (base, None)));
    if bases.is_empty() {
        return;
    }
    for &(actor, entity) in skeletal_models.iter() {
        if let Some(base) = bases.get_mut(&actor)
            && let Ok((_, follow, _)) = models.get(entity)
        {
            *base = Some(*follow);
        }
    }
    let (slots, names, aliases, bones, animated) = (&mut poses.slots, &poses.names, &poses.aliases, &poses.bones, &poses.animated);
    let mut frame_of = |attachment: &crate::actors::BoneAttachment| {
        let (index, tag) = bone_slot(slots, names, aliases, attachment)?;
        let drawn = *bones.get(&attachment.base)?.get(index)?;
        let told = told_bone(animated, attachment.base, index, drawn);
        let body = match bases.get(&attachment.base).copied().flatten() {
            Some(base) => {
                let (location, rotation) = world.place(attachment.base)?;
                base.mesh_matrix(location, rotation)?
            }
            None => *bone_bodies.get(&attachment.base)?,
        };
        let frame = |bone: Mat4| attachment_frame(body, bone * tag, attachment.relative_location, attachment.relative_rotation);
        let drawn_frame = frame(drawn);
        Some((if told == drawn { drawn_frame } else { frame(told) }, drawn_frame))
    };
    for &(actor, _) in emitters.iter() {
        if let Some(attachment) = world.actor(actor).and_then(|actor| actor.attachment.as_ref())
            && let Some((told, drawn)) = frame_of(attachment)
        {
            placed.push((actor, attachment.base, BoneFrame::of(told), BoneFrame::of(drawn)));
        }
    }
    for &entity in due_models.iter() {
        let Ok((_, follow, mut transform)) = models.get_mut(entity) else { continue };
        let Some(attachment) = world.actor(follow.actor).and_then(|actor| actor.attachment.as_ref()) else { continue };
        let Some((told, drawn)) = frame_of(attachment) else { continue };
        placed.push((follow.actor, attachment.base, BoneFrame::of(told), BoneFrame::of(drawn)));
        transform.set_if_neq(attached_transform(&follow, drawn));
    }
    for (actor, base, told, drawn) in placed.drain(..) {
        world.shown.places.put_on_bone(actor, base, told, drawn);
    }
}

#[derive(Default)]
pub(super) struct AttachedBuffers {
    generation: u64,
    bone_bodies: FxHashMap<ObjectId, Mat4>,
    bases: FxHashMap<ObjectId, Option<FollowActor>>,
    due_models: Vec<Entity>,
    skeletal_models: Vec<(ObjectId, Entity)>,
    emitters: Vec<(ObjectId, ObjectId)>,
    placed: Vec<(ObjectId, ObjectId, BoneFrame, BoneFrame)>,
}

fn bone_slot(
    slots: &mut FxHashMap<ObjectId, Vec<(p2_unreal::NameId, usize, Mat4)>>,
    names: &FxHashMap<ObjectId, Arc<[String]>>,
    aliases: &FxHashMap<ObjectId, Arc<[(String, usize, Mat4)]>>,
    attachment: &crate::actors::BoneAttachment,
) -> Option<(usize, Mat4)> {
    let known = slots.entry(attachment.base).or_default();
    if let Some(&(_, index, tag)) = known.iter().find(|(name, ..)| *name == attachment.bone_id) {
        return Some((index, tag));
    }
    let names = names.get(&attachment.base)?;
    let aliases = aliases.get(&attachment.base).map_or(&[][..], AsRef::as_ref);
    let (index, tag) = resolve_bone(names, aliases, &attachment.bone)?;
    known.push((attachment.bone_id, index, tag));
    Some((index, tag))
}

fn resolve_bone(names: &[String], aliases: &[(String, usize, Mat4)], bone: &str) -> Option<(usize, Mat4)> {
    if let Some(&(_, index, tag)) = aliases.iter().find(|(alias, ..)| alias == bone) {
        return Some((index, tag));
    }
    Some((names.iter().position(|name| name == bone)?, Mat4::IDENTITY))
}

impl CanvasPose {
    pub(crate) fn body(&self, mut frame: Mat4, scale: Vector, pre_pivot: Vector) -> Option<Mat4> {
        let mesh = &self.item.mesh;
        let location = frame.w_axis.truncate().to_array().into();
        frame.w_axis = Mat4::IDENTITY.w_axis;
        let body = unreal_mesh_matrix(location, frame, scale, pre_pivot, mesh.scale, mesh.origin, mesh.rot_origin);
        (body.determinant() != 0.0 && body.is_finite()).then_some(body)
    }

    pub(crate) fn child_frame(&self, body: Mat4, attachment: &crate::actors::BoneAttachment) -> Option<Mat4> {
        let (index, tag) = resolve_bone(&self.item.bone_names, &self.item.aliases, &attachment.bone)?;
        let bone = *self.bones.get(index)? * tag;
        Some(attachment_frame(body, bone, attachment.relative_location, attachment.relative_rotation))
    }
}

pub(crate) fn attached_transform(follow: &FollowActor, frame: Mat4) -> Transform {
    if let Some(mesh) = follow.skeletal {
        return skeletal_transform(frame, follow.scale, follow.pre_pivot, mesh);
    }
    let (_, rotation, position) = frame.to_scale_rotation_translation();
    unreal_to_bevy(
        Mat4::from_translation(position)
            * Mat4::from_quat(rotation)
            * Mat4::from_scale(Vec3::from_array(follow.scale.into()))
            * Mat4::from_translation(-Vec3::from_array(follow.pre_pivot.into())),
    )
}

pub fn attachment_frame(body: Mat4, bone: Mat4, relative_location: Vector, relative_rotation: Rotator) -> Mat4 {
    let unreal = |location: Vector, rotation| Mat4::from_translation(Vec3::from_array(location.into())) * p2_bevy_assets::rotator_matrix(rotation);
    // The body's scale and mirroring reach the offset, but the attachment keeps only a rotation.
    let (location, rotation) = BoneFrame::of(body * bone * unreal(relative_location, relative_rotation)).placement();
    unreal(location, rotation)
}
