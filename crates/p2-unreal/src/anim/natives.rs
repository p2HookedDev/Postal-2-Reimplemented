use crate::native_id::group;
use crate::natives::{bool_arg, float_arg, int_arg, name_arg, object_arg, optional_float};
use crate::{Error, LoaderRef, NameId, ObjectId, Value, Vm};
use super::{MeshKind, Playback, channel_animating};

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn anim_native(
        &mut self,
        native: group::Anim,
        this: ObjectId,
        args: &mut [Value],
    ) -> Result<Option<Value>, Error> {
        Ok(Some(match native {
            group::Anim::PlayAnim | group::Anim::LoopAnim | group::Anim::PlayAnimAt => {
                let channel = int_arg(args, 3);
                let (rate, tween) = (optional_float(args, 1, 1.0), optional_float(args, 2, 0.0));
                self.play(this, channel, name_arg(args, 0), rate, tween, if native == group::Anim::LoopAnim { Playback::Looping } else { Playback::Once });
                if native == group::Anim::PlayAnimAt {
                    self.set_anim_frame(this, channel, optional_float(args, 4, 0.0));
                }
                return Ok(None);
            }
            group::Anim::TweenAnim => {
                self.play(this, int_arg(args, 2), name_arg(args, 0), 0.0, optional_float(args, 1, 0.0), Playback::Once);
                return Ok(None);
            }
            group::Anim::IsAnimating => Value::Bool(self.is_animating(this, int_arg(args, 0))),
            group::Anim::IsTweening => Value::Bool(
                self.requested_channel(this, int_arg(args, 0)).is_some_and(|state| state.frame < 0.0 && channel_animating(state))
                    && self.skeletal_mesh(this).is_some(),
            ),
            group::Anim::HasAnim => {
                if self.store.read_or(this, crate::classes::Actor::Mesh, None).is_none() {
                    self.diagnostics.log.push("HasAnim: No mesh".to_owned());
                    return Ok(None);
                }
                Value::Bool(self.find_sequence_with(this, name_arg(args, 0), |_| ()).is_some())
            }
            group::Anim::AnimIsInGroup => {
                let sequence = self.requested_channel(this, int_arg(args, 0)).map_or(NameId::NONE, |state| state.sequence);
                let group = name_arg(args, 1);
                Value::Bool(
                    sequence != NameId::NONE
                        && self.find_sequence_with(this, sequence, |s| s.groups.contains(&group)).is_some_and(|(_, in_group)| in_group),
                )
            }
            group::Anim::GetAnimParams => {
                let vertex = self.animated_mesh(this).is_some_and(|(_, kind)| kind == MeshKind::Vertex);
                let (sequence, frame, rate) = match self.requested_channel(this, int_arg(args, 0)) {
                    Some(s) if vertex => (s.sequence, s.frame, s.rate),
                    Some(s) => (s.sequence, s.frame, if s.orig_rate == 0.0 { 1.0 } else { s.rate / s.orig_rate }),
                    None => (NameId::NONE, 0.0, 0.0),
                };
                for (slot, value) in args.iter_mut().skip(1).zip([Value::Name(sequence), Value::Float(frame), Value::Float(rate)]) {
                    *slot = value;
                }
                return Ok(None);
            }
            group::Anim::FinishAnim => {
                self.finish_anim(this, int_arg(args, 0));
                return Ok(None);
            }
            group::Anim::StopAnimating => {
                self.stop_animating(this);
                return Ok(None);
            }
            group::Anim::FreezeAnimAt => {
                self.freeze_anim_at(this, float_arg(args, 0), int_arg(args, 1));
                return Ok(None);
            }
            group::Anim::LinkSkelAnim => {
                if self.skeletal_mesh(this).is_some()
                    && let Some(instance) = self.instance_mut(this)
                    && let Some(animation) = object_arg(args, 0)
                    && !instance.linked.contains(&animation)
                {
                    instance.linked.push(animation);
                    instance.rates.clear();
                }
                return Ok(None);
            }
            group::Anim::GetDefaultAnim => Value::Object(object_arg(args, 0).and_then(|mesh| self.default_anim(mesh))),
            group::Anim::AnimBlendParams => {
                let stage = int_arg(args, 0);
                let Some(state) = self.skeletal_mesh(this).and_then(|_| self.valid_channel(this, stage)) else { return Ok(None) };
                if stage == 0 {
                    self.diagnostics.log.push("Warning: attempt to set blending parameters for base stage".to_owned());
                } else {
                    state.blend_alpha = float_arg(args, 1);
                    state.blend_in_time = float_arg(args, 2).min(1.0);
                    state.blend_out_time = float_arg(args, 3).min(1.0);
                    state.blend_bone = name_arg(args, 4);
                    state.global_pose = bool_arg(args, 5);
                }
                return Ok(None);
            }
            group::Anim::AnimBlendToAlpha => {
                let (target, time) = (optional_float(args, 1, 0.0), optional_float(args, 2, 0.0));
                if let Some(state) = self.skeletal_mesh(this).and_then(|_| self.requested_channel(this, int_arg(args, 0))) {
                    state.blending = Some((target, time));
                }
                return Ok(None);
            }
            group::Anim::SetBoneScale => {
                let (slot, scale, bone) = (int_arg(args, 0), optional_float(args, 1, 1.0), name_arg(args, 2));
                let Some(mesh) = self.requested_skeleton(this) else { return Ok(None) };
                let Ok(slot @ 0..=256) = usize::try_from(slot) else { return Ok(None) };
                let entry = if scale == 1.0 || bone == NameId::NONE {
                    Some((NameId::NONE, 1.0))
                } else {
                    self.control_target(mesh, bone).map(|target| (target, scale))
                };
                let Some(instance) = self.media.anims.instances.get_mut(this) else { return Ok(None) };
                if instance.bone_scales.len() <= slot {
                    instance.bone_scales.resize(slot + 1, (NameId::NONE, 1.0));
                }
                if let Some(entry) = entry {
                    instance.bone_scales[slot] = entry;
                }
                return Ok(None);
            }
            group::Anim::EnableChannelNotify => {
                let enable = optional_float(args, 1, 1.0) != 0.0;
                if let Some(state) = self.skeletal_mesh(this).and_then(|_| self.valid_channel(this, int_arg(args, 0))) {
                    state.notify_disabled = !enable;
                }
                return Ok(None);
            }
        }))
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-unreal/anim/natives.rs"]
mod tests;
