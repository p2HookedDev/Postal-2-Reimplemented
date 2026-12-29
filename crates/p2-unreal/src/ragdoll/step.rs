use std::sync::Arc;
use p2_assets::pose::Frame;
use p2_physics::RagdollParams;
use p2_math::Vector;
use crate::enums::EPhysics;
use p2_math::matrix_to_quat;
use crate::{Encroachment, Error, LoaderRef, NameId, ObjectId, Value, Vm, Kind};
use super::{Corpse, MAX_JOINT_ERROR, MAX_SPEED, Ragdoll, ResolvedScales};
use super::rig::{body_axes, build, cut_of, frame_scale, scale_frames};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn ragdoll_physics_changed(&mut self, actor: ObjectId, old: Option<EPhysics>) {
        let physics = self.store.physics_of(actor);
        if old == Some(EPhysics::KarmaRagDoll) && physics != Some(EPhysics::KarmaRagDoll) {
            self.end_ragdoll(actor, Corpse::Kept);
        }
        if physics == Some(EPhysics::KarmaRagDoll) && !self.karma.ragdolls.live.contains_key(&actor) {
            let ragdolls = &mut self.karma.ragdolls;
            ragdolls.frozen.remove(&actor);
            ragdolls.failed.remove(&actor);
            let phase = self.profile_start();
            self.init_ragdoll(actor, None);
            self.profile_phase("ragdoll made", phase);
        }
    }

    pub(crate) fn ragdolls_before_step(&mut self, actors: Vec<ObjectId>) {
        let gone: Vec<ObjectId> = self
            .karma
            .ragdolls
            .live
            .keys()
            .copied()
            .filter(|&a| self.store.is_deleted(a) || self.store.physics_of(a) != Some(EPhysics::KarmaRagDoll))
            .collect();
        for actor in gone {
            let corpse = if self.store.is_deleted(actor) { Corpse::Gone } else { Corpse::Kept };
            self.end_ragdoll(actor, corpse);
        }
        let (store, ragdolls) = (&self.store, &mut self.karma.ragdolls);
        ragdolls.kept.retain(|&a, _| !store.is_deleted(a));
        ragdolls.frozen.retain(|&a, _| !store.is_deleted(a));
        ragdolls.failed.retain(|&a| !store.is_deleted(a));
        let ragdolls = &self.karma.ragdolls;
        let wanted: Vec<ObjectId> = actors
            .into_iter()
            .filter(|a| !ragdolls.live.contains_key(a) && !ragdolls.frozen.contains_key(a) && !ragdolls.failed.contains(a))
            .collect();
        for actor in wanted {
            let phase = self.profile_start();
            self.init_ragdoll(actor, None);
            self.profile_phase("ragdoll made", phase);
        }
        self.rebuild_cut_ragdolls();
    }

    fn resolve_ragdoll_scales(&self, scales: Vec<(NameId, f32)>, mesh: &crate::bones::PosedMesh) -> ResolvedScales {
        let own = self.scales_on_mesh(&scales, mesh);
        let cut = cut_of(own.as_deref(), &mesh.parents);
        ResolvedScales { read: scales.into_iter().map(|(bone, scale)| (bone, scale.to_bits())).collect(), own, cut }
    }

    fn rebuild_cut_ragdolls(&mut self) {
        let changed: Vec<(ObjectId, ResolvedScales)> = self
            .karma
            .ragdolls
            .live
            .iter()
            .filter_map(|(&actor, ragdoll)| {
                let scales: Vec<_> = self.bone_scales(actor).collect();
                (!ragdoll.scales.holds(&scales)).then(|| {
                    (actor, self.resolve_ragdoll_scales(scales, &ragdoll.mesh))
                })
            })
            .collect();
        for (actor, scales) in changed {
            if let Some(ragdoll) = self.karma.ragdolls.live.get_mut(&actor) {
                ragdoll.scales = scales;
            }
        }
        let cut: Vec<(ObjectId, usize)> = self
            .karma
            .ragdolls
            .live
            .iter()
            .filter(|(_, ragdoll)| !ragdoll.cut_refused && !ragdoll.scales.cut.is_empty())
            .filter_map(|(&actor, ragdoll)| {
                let cut = &ragdoll.scales.cut;
                let is_cut = |bone: usize| cut.get(bone).copied().unwrap_or(false);
                let bodied = || ragdoll.bodies.iter().enumerate().filter(|(_, body)| body.is_some()).map(|(bone, _)| bone);
                bodied().any(is_cut).then(|| (actor, bodied().filter(|&b| !is_cut(b)).count()))
            })
            .collect();
        for (actor, kept) in cut {
            let Some(ragdoll) = self.karma.ragdolls.live.get_mut(&actor) else { continue };
            if kept < 2 {
                ragdoll.cut_refused = true;
                continue;
            }
            let Some(world) = self.karma.world.as_ref() else { continue };
            let motion: Vec<_> = ragdoll.bodies.iter().map(|body| body.and_then(|id| world.part_motion(id))).collect();
            let frames = ragdoll.frames.to_vec();
            self.end_ragdoll(actor, Corpse::Gone);
            self.init_ragdoll(actor, Some(frames));
            // Body indices change when bones disappear. Match surviving parts by mesh bone.
            if let (Some(world), Some(rebuilt)) = (self.karma.world.as_mut(), self.karma.ragdolls.live.get(&actor)) {
                for (&body, previous) in rebuilt.bodies.iter().zip(motion) {
                    if let (Some(id), Some((velocity, spin))) = (body, previous) {
                        world.set_velocity(id, velocity);
                        world.set_spin(id, spin);
                    }
                }
            }
        }
    }

    pub(crate) fn ragdolls_after_step(&mut self, stepped: bool) -> Vec<(String, Error)> {
        let mut errors = Vec::new();
        let actors: Vec<ObjectId> = self.karma.ragdolls.live.keys().copied().collect();
        for actor in actors {
            let Some((location, velocity, torn)) = self.pose_ragdoll(actor, stepped) else { continue };
            self.store.set_vector(actor, classes::Actor::Velocity, velocity);
            self.store.set(actor, classes::Actor::Rotation, Value::Rotator([0; 3].into()));
            if self.store.vector(actor, classes::Actor::Location) != location
                && let Err(e) = self.place_far_moved(actor, location, Encroachment::Ignored).and_then(|()| self.update_touching(actor)).and_then(|()| self.set_zone(actor, crate::volumes::ZoneEvents::Sent, crate::volumes::OldZone::Region))
            {
                errors.push((self.store.object(actor).path.clone(), e));
            }
            if torn && let Err(e) = self.event(actor, crate::states::Event::KExcessiveJointError, Vec::new()) {
                errors.push((self.store.object(actor).path.clone(), e));
            }
        }
        errors
    }

    fn pose_ragdoll(&mut self, actor: ObjectId, stepped: bool) -> Option<(Vector, Vector, bool)> {
        let world = self.karma.world.as_mut()?;
        let ragdoll = self.karma.ragdolls.live.get_mut(&actor)?;
        // World::pose interpolates between fixed steps, so moving bones are sampled without one.
        if !stepped && (ragdoll.fresh || ragdoll.posed_asleep.is_some()) {
            return None;
        }
        let asleep = ragdoll.all.iter().all(|&id| world.is_sleeping(id));
        if asleep && let Some(torn) = ragdoll.posed_asleep {
            let root = ragdoll.bodies.iter().flatten().next().copied()?;
            return Some(((world.pose(root)?.0), [0.0; 3].into(), torn));
        }
        let (mesh, scale) = (&ragdoll.mesh, ragdoll.scale);
        let root = ragdoll.root_offset.and_then(|(anchor, offset)| {
            let (location, rotation) = world.pose(ragdoll.bodies[anchor]?)?;
            Some(Frame::from_quat(rotation, scale, location.into()).then(&offset))
        });
        let frames = Arc::make_mut(&mut ragdoll.frames);
        for bone in 0..frames.len() {
            frames[bone] = match ragdoll.bodies[bone].and_then(|id| world.pose(id)) {
                Some((location, rotation)) => Frame::from_quat(rotation, scale, location.into()),
                None => match mesh.parents.get(bone).copied().filter(|&p| p < bone) {
                    Some(parent) => frames[parent].then(&mesh.reference.get(bone).copied().unwrap_or(Frame::IDENTITY)),
                    None => root.unwrap_or(frames[bone]),
                },
            };
        }
        if !stepped {
            return None;
        }
        ragdoll.fresh = false;
        ragdoll.ticks += 1;
        for &id in ragdoll.all.iter() {
            world.limit_speed(id, MAX_SPEED);
        }
        let unit = |frame: &Frame| Frame { axes: frame.axes.map(|a| a.map(|c| c / scale)), origin: frame.origin };
        let torn = ragdoll.joints.iter().any(|joint| {
            let (a, b) = (unit(&ragdoll.frames[joint.child]).transform_point(joint.at_child.into()), unit(&ragdoll.frames[joint.parent]).transform_point(joint.at_parent.into()));
            (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>() > MAX_JOINT_ERROR * MAX_JOINT_ERROR
        });
        world.parts_into(&ragdoll.all, &mut ragdoll.parts);
        let root = ragdoll.bodies.iter().flatten().next().copied()?;
        // A rig can go to sleep during its last moving step, before the displayed pose catches up.
        ragdoll.posed_asleep = (asleep && !ragdoll.all.iter().any(|&id| world.is_interpolating(id))).then_some(torn);
        let velocity = if asleep { [0.0; 3] } else { world.velocity(root)?.into() };
        Some((world.pose(root)?.0, velocity.into(), torn))
    }

    fn init_ragdoll(&mut self, actor: ObjectId, pose: Option<Vec<Frame>>) {
        let pose = pose.or_else(|| self.karma.ragdolls.kept.get(&actor).map(|(_, frames)| frames.to_vec()));
        let params = self.store.read_or(actor, classes::Actor::KParams, None).filter(|&k| self.store.is_a(k, Kind::KarmaParamsSkel));
        let Some(params) = params else {
            self.diagnostics.log.push("(Karma): KInitSkeletonKarma: No KParams, or KParams is not a KarmaParamsSkel.".to_owned());
            self.karma.ragdolls.failed.insert(actor);
            return;
        };
        let skeleton = self.store.name(self.store.read_or(params, classes::KarmaParamsSkel::KSkeleton, NameId::NONE)).to_ascii_lowercase();
        let asset = self.karma_assets().get(&skeleton).cloned();
        let (Some(asset), Some((mesh, animated))) = (asset, self.world_bone_frames(actor)) else {
            self.diagnostics.log.push("(Karma): KInitSkeletonKarma: Asset not found.".to_owned());
            self.karma.ragdolls.failed.insert(actor);
            return;
        };
        let scales = self.resolve_ragdoll_scales(self.bone_scales(actor).collect(), &mesh);
        let frames: Arc<[Frame]> = match pose.filter(|pose| pose.len() == animated.len()) {
            Some(mut pose) => {
                if let Some(own) = &scales.own {
                    scale_frames(&mut pose, own, &mesh.parents);
                }
                pose.into()
            }
            None => animated,
        };
        let (linear_damping, angular_damping) = (self.store.read_or(params, classes::KarmaParams::KLinearDamping, 0.0), self.store.read_or(params, classes::KarmaParams::KAngularDamping, 0.0));
        // Level geometry has zero restitution. Dynamic pairs multiply their materials.
        let friction = self.store.read_or(params, classes::KarmaParamsCollision::KFriction, crate::karma::DEFAULT_FRICTION);
        let restitution = self.store.read_or(params, classes::KarmaParamsCollision::KRestitution, crate::karma::DEFAULT_RESTITUTION);
        let asleep = !self.store.read_or(params, classes::KarmaParams::KStartEnabled, false);
        let velocity = self.store.vector(actor, classes::Actor::Velocity);
        let Some(built) = build(&asset, &mesh.names, &frames, velocity, &scales.cut) else {
            self.diagnostics.log.push(format!("(Karma): KInitSkeletonKarma: no part of {} fits a bone of {}", asset.id, self.store.object(actor).path));
            self.karma.ragdolls.failed.insert(actor);
            return;
        };
        let params = RagdollParams { parts: built.parts, joints: built.joint_params, no_collision: built.no_collision, linear_damping, angular_damping, friction, restitution, asleep };
        self.karma_world();
        let Some(world) = self.karma.world.as_mut() else { return };
        let all = world.add_ragdoll(&params);
        let parts = world.parts(&all);
        let bodies = built.part_of_bone.iter().map(|part| part.map(|p| all[p])).collect();
        for &id in &all {
            self.karma.actors.insert(id, actor);
        }
        let scale = frame_scale(&frames[0]);
        let root_offset = built.part_of_bone.iter().position(Option::is_some).and_then(|anchor| {
            let body = Frame::from_quat(matrix_to_quat(body_axes(frames[anchor].axes.map(Vector::from))), scale, frames[anchor].origin);
            Some((anchor, body.inverse()?.then(&frames[0])))
        });
        let ragdoll =
            Ragdoll { bodies, all: all.into(), joints: built.joints, mesh, scale, frames, fresh: true, ticks: 0, posed_asleep: None, parts, scales, cut_refused: false, root_offset, last_hit: None };
        self.karma.ragdolls.live.insert(actor, ragdoll);
        self.karma.ragdolls.kept.remove(&actor);
        for (property, value) in [(classes::Actor::bCollideActors, true), (classes::Actor::bBlockActors, false), (classes::Actor::bBlockPlayers, false), (classes::Actor::bCollideWorld, false), (classes::Actor::bProjTarget, true)] {
            self.store.set(actor, property, Value::Bool(value));
        }
        self.relocate(actor);
        if let Err(e) = self.update_touching(actor) {
            self.diagnostics.log.push(format!("{}: {e}", self.store.object(actor).path));
        }
    }

    pub(super) fn end_ragdoll(&mut self, actor: ObjectId, corpse: Corpse) {
        let Some(ragdoll) = self.karma.ragdolls.live.remove(&actor) else { return };
        if let Some(world) = self.karma.world.as_mut() {
            world.remove_ragdoll(&ragdoll.all);
        }
        for id in ragdoll.all.iter() {
            self.karma.actors.remove(id);
        }
        if corpse == Corpse::Kept {
            self.karma.ragdolls.kept.insert(actor, (ragdoll.mesh, ragdoll.frames));
        }
    }
}
