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
                self.skeletal_mesh(this).is_some() && self.channel(this, int_arg(args, 0)).is_some_and(|state| state.frame < 0.0 && channel_animating(state)),
            ),
            group::Anim::HasAnim => Value::Bool(self.find_sequence_with(this, name_arg(args, 0), |_| ()).is_some()),
            group::Anim::AnimIsInGroup => {
                let sequence = self.channel(this, int_arg(args, 0)).map_or(NameId::NONE, |state| state.sequence);
                let group = name_arg(args, 1);
                Value::Bool(
                    sequence != NameId::NONE
                        && self.find_sequence_with(this, sequence, |s| s.groups.contains(&group)).is_some_and(|(_, in_group)| in_group),
                )
            }
            group::Anim::GetAnimParams => {
                let vertex = self.animated_mesh(this).is_some_and(|(_, kind)| kind == MeshKind::Vertex);
                let state = self.channel(this, int_arg(args, 0)).cloned();
                let (sequence, frame, rate) = match state {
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
                if let (Some(animation), Some(instance)) = (object_arg(args, 0), self.instance_mut(this))
                    && instance.kind == MeshKind::Skeletal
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
                let (alpha, bone, global) = (optional_float(args, 1, 0.0), name_arg(args, 4), bool_arg(args, 5));
                let (blend_in, blend_out) = (optional_float(args, 2, 0.0).min(1.0), optional_float(args, 3, 0.0).min(1.0));
                let skeletal = self.animated_mesh(this).is_some_and(|(_, kind)| kind == MeshKind::Skeletal);
                if skeletal && stage == 0 {
                    self.diagnostics.log.push("Warning: attempt to set blending parameters for base stage".to_owned());
                } else if skeletal && let Some(state) = self.valid_channel(this, stage) {
                    state.blend_alpha = alpha;
                    state.blend_in_time = blend_in;
                    state.blend_out_time = blend_out;
                    state.blend_bone = bone;
                    state.global_pose = global;
                }
                return Ok(None);
            }
            group::Anim::AnimBlendToAlpha => {
                let (target, time) = (optional_float(args, 1, 0.0), optional_float(args, 2, 0.0));
                if let Some(state) = self.skeletal_mesh(this).and_then(|_| self.channel_mut(this, int_arg(args, 0))) {
                    state.blending = Some((target, time));
                }
                return Ok(None);
            }
            group::Anim::SetBoneScale => {
                let (slot, scale, bone) = (int_arg(args, 0), optional_float(args, 1, 1.0), name_arg(args, 2));
                let scaled = scale != 1.0 && bone != NameId::NONE;
                let known = !scaled || self.mesh_has_bone(this, bone);
                if self.skeletal_mesh(this).is_some()
                    && let (Ok(slot @ 0..=256), Some(instance)) = (usize::try_from(slot), self.instance_mut(this))
                {
                    if instance.bone_scales.len() <= slot {
                        instance.bone_scales.resize(slot + 1, (NameId::NONE, 1.0));
                    }
                    if known {
                        instance.bone_scales[slot] = if scaled { (bone, scale) } else { (NameId::NONE, 1.0) };
                    }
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
mod tests {
    use std::sync::Arc;

    use p2_package::Loader;
    use p2_test_package::{PackageBuilder, PropertyType};

    use super::super::{Playback, Sequence};
    use p2_assets::{SKELETAL_MESH_CLASS, VERT_MESH_CLASS};
    use crate::native_id::group;
    use crate::{NameId, ObjectId, Value, Vm, classes};

    fn meshed_actor(dir: &str, mesh_class: &str) -> (Vm<Arc<Loader>>, ObjectId, NameId) {
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.property(actor, "Mesh", PropertyType::Object, 0);
        let dir = package.write_to_temp(dir).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let actor = vm.new_object(class, None);
        let mesh = vm.stub("Meshes.Doll", mesh_class);
        let idle = vm.intern("Idle");
        let sequence = Sequence { name: idle, groups: Vec::new(), frames: 10.0, rate: 10.0, has_notifies: false, notifies: Vec::new() };
        vm.media.anims.default_anims.insert(mesh, Some(mesh));
        vm.media.anims.sequences.insert(mesh, Some(Arc::from([sequence])));
        vm.store.set(actor, classes::Actor::Mesh, Value::Object(Some(mesh)));
        (vm, actor, idle)
    }

    #[test]
    fn freeze_anim_at_holds_a_skeletal_channel_at_its_share_of_the_sequence_and_skips_a_vertex_mesh() {
        let (mut vm, actor, idle) = meshed_actor("anim-freeze-skeletal", SKELETAL_MESH_CLASS);
        vm.play(actor, 0, idle, 1.0, 0.0, Playback::Looping);
        vm.anim_native(group::Anim::FreezeAnimAt, actor, &mut [Value::Float(7.0)]).unwrap();
        let state = vm.channel(actor, 0).cloned().unwrap();
        assert_eq!((state.frame, state.rate, state.tween_rate), (0.7, 0.0, 0.0));
        vm.anim_native(group::Anim::FreezeAnimAt, actor, &mut [Value::Float(30.0)]).unwrap();
        assert_eq!(vm.channel(actor, 0).map(|state| state.frame), Some(1.0));

        let (mut vm, actor, idle) = meshed_actor("anim-freeze-vertex", VERT_MESH_CLASS);
        vm.play(actor, 0, idle, 1.0, 0.0, Playback::Looping);
        let playing = vm.channel(actor, 0).cloned();
        vm.anim_native(group::Anim::FreezeAnimAt, actor, &mut [Value::Float(7.0)]).unwrap();
        assert_eq!(vm.channel(actor, 0).cloned(), playing);
    }

    #[test]
    fn a_vertex_mesh_stops_without_its_sequence_and_ignores_the_skeletal_channel_natives() {
        let (mut vm, actor, idle) = meshed_actor("anim-vertex-stop", VERT_MESH_CLASS);
        vm.play(actor, 0, idle, 1.0, 0.0, Playback::Once);
        vm.play(actor, 0, idle, 1.0, 0.5, Playback::Once);
        assert_eq!(vm.anim_native(group::Anim::IsTweening, actor, &mut []).unwrap(), Some(Value::Bool(false)));
        vm.anim_native(group::Anim::EnableChannelNotify, actor, &mut [Value::Int(0), Value::Int(0)]).unwrap();
        vm.anim_native(group::Anim::AnimBlendToAlpha, actor, &mut [Value::Int(0), Value::Float(1.0), Value::Float(0.5)]).unwrap();
        let state = vm.channel(actor, 0).cloned().unwrap();
        assert!(!state.notify_disabled && state.blending.is_none());
        vm.anim_native(group::Anim::StopAnimating, actor, &mut []).unwrap();
        let state = vm.channel(actor, 0).cloned().unwrap();
        assert_eq!((state.sequence, state.frame, state.rate, state.tween_rate), (NameId::NONE, 0.0, 0.0, 0.2));
    }

    #[test]
    fn play_anim_at_sets_a_vertex_mesh_frame_whatever_the_channel() {
        let (mut vm, actor, idle) = meshed_actor("anim-vertex-play-at", VERT_MESH_CLASS);
        let mut args = [Value::Name(idle), Value::Float(1.0), Value::Float(0.0), Value::Int(2), Value::Float(0.4)];
        vm.anim_native(group::Anim::PlayAnimAt, actor, &mut args).unwrap();
        assert_eq!(vm.channel(actor, 0).map(|state| state.frame), Some(0.4));
    }
}
