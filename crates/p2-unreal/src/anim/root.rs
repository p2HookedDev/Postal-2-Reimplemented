use p2_assets::pose::{Frame, LocalBone, mesh_to_world};
use p2_math::{Rotator, Vector};

use crate::native_id::group;
use crate::bones::reference_frame;
use crate::collision::Placement;
use crate::natives::orthogonal_rotation;
use crate::{LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const RELOCK_MODE: i32 = 1;

#[derive(Debug, Clone, Copy)]
pub(super) struct RootLock {
    locked: Frame,
    last: [f32; 3],
    mode: i32,
    pinned: [f32; 3],
    sampled: f32,
    relock: bool,
}

impl RootLock {
    fn new(locked: Frame, root: LocalBone, mode: i32) -> Self {
        let last = locked.then(&reference_frame(0, root.0, root.1)).origin;
        Self { locked, last, mode, pinned: root.1, sampled: 0.0, relock: false }
    }

    fn root(&self, (orientation, position): LocalBone) -> Frame {
        self.locked.then(&reference_frame(0, orientation, position))
    }

    /// A root sample earlier than the last one (the animation wrapped or restarted) asks for a relock.
    fn sample(&mut self, time: f32) {
        self.relock |= time < self.sampled;
        self.sampled = time;
    }

    fn take_delta(&mut self, root: [f32; 3]) -> [f32; 3] {
        let delta = [0, 1, 2].map(|i| root[i] - self.last[i]);
        self.last = root;
        delta
    }

    fn pin(&self) -> Option<[f32; 3]> {
        (self.mode != 0).then_some(self.pinned)
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn lock_root_motion(&mut self, actor: ObjectId, mode: i32) {
        let Some(mesh) = self.store.read_or(actor, classes::Actor::Mesh, None).and_then(|mesh| self.posed_mesh(mesh)) else { return };
        let Placement { location, rotation, scale, pre_pivot } = self.drawn_placement(actor);
        let locked = mesh_to_world(location, rotation, scale, pre_pivot, mesh.mesh.scale, [0.0; 3].into(), mesh.mesh.rot_origin);
        let Some(root) = self.root_bone(actor) else { return };
        if let Some(instance) = self.instance_mut(actor) {
            instance.root_lock = Some(RootLock::new(locked, root, mode));
        }
        self.media.bone_data.forget_pose(actor);
    }

    /// The root bone's local position while `LockRootMotion` holds it with a non-zero mode.
    pub fn root_pin(&self, actor: ObjectId) -> Option<[f32; 3]> {
        self.instance(actor)?.root_lock?.pin()
    }

    pub(crate) fn root_motion(&mut self, native: group::Mesh, actor: ObjectId) -> Value {
        let time = self.anim_channel(actor, 0).map(|(channel, _)| channel.frame);
        if let (Some(time), Some(lock)) = (time, self.root_lock_mut(actor)) {
            lock.sample(time);
        }
        let lock = self.instance(actor).and_then(|instance| instance.root_lock);
        let root = lock.and_then(|lock| Some(lock.root(self.root_bone(actor)?)));
        match native {
            group::Mesh::GetRootLocation => Value::Vector(root.map_or([0.0; 3], |root| root.origin).into()),
            group::Mesh::GetRootRotation => Value::Rotator(root.map_or(Rotator::from([0; 3]), |root| {
                let [x, y, z] = root.axes.map(|axis| Vector::from(axis).normalize());
                orthogonal_rotation(x, y, z)
            })),
            group::Mesh::GetRootLocationDelta => {
                let (Some(root), Some(kept)) = (root, self.root_lock_mut(actor)) else { return Value::Vector([0.0; 3].into()) };
                let (delta, relock) = (kept.take_delta(root.origin), kept.relock);
                if relock {
                    self.lock_root_motion(actor, RELOCK_MODE);
                }
                Value::Vector(delta.into())
            }
            _ => Value::Rotator(Rotator::from([0; 3])),
        }
    }

    fn root_lock_mut(&mut self, actor: ObjectId) -> Option<&mut RootLock> {
        self.media.anims.instances.get_mut(actor)?.root_lock.as_mut()
    }

    fn root_bone(&mut self, actor: ObjectId) -> Option<LocalBone> {
        match self.kept_pose(actor) {
            Some(pose) => pose.first().copied(),
            None => {
                let mesh = self.posed_mesh(self.store.read_or(actor, classes::Actor::Mesh, None)?)?;
                let bone = mesh.mesh.bones.first()?;
                Some((bone.orientation, bone.position))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: LocalBone = ([0.0, 0.0, 0.0, 1.0], [1.0, 2.0, 3.0]);

    fn lock(mode: i32) -> RootLock {
        RootLock::new(Frame { origin: [100.0, 0.0, 0.0], ..Frame::IDENTITY }, ROOT, mode)
    }

    #[test]
    fn a_lock_starts_at_the_root_and_hands_out_moves_since_the_last_read() {
        let mut lock = lock(0);
        assert_eq!(lock.last, [101.0, 2.0, 3.0]);
        let moved = lock.root(([0.0, 0.0, 0.0, 1.0], [4.0, 2.0, 3.0])).origin;
        assert_eq!(lock.take_delta(moved), [3.0, 0.0, 0.0]);
        assert_eq!(lock.take_delta(moved), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn an_earlier_root_sample_asks_for_a_relock() {
        let mut lock = lock(0);
        lock.sample(0.2);
        lock.sample(0.7);
        assert!(!lock.relock);
        lock.sample(0.1);
        assert!(lock.relock);
    }

    #[test]
    fn only_a_non_zero_mode_pins_the_root() {
        assert_eq!(lock(0).pin(), None);
        assert_eq!(lock(1).pin(), Some(ROOT.1));
    }
}
