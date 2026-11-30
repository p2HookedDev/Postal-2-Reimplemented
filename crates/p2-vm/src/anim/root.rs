use p2_assets::pose::{Frame, LocalBone, mesh_to_world};
use p2_math::Rotator;

use crate::bones::{normalized, reference_frame};
use crate::collision::Placement;
use crate::native_id::Native;
use crate::natives::orthogonal_rotation;
use crate::{LoaderRef, ObjectId, Prop, Value, Vm};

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

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn lock_root_motion(&mut self, actor: ObjectId, mode: i32) {
        let Some(mesh) = self.store.object_of(actor, Prop::Mesh).and_then(|mesh| self.posed_mesh(mesh)) else { return };
        let Placement { location, rotation, scale, pre_pivot } = self.drawn_placement(actor);
        let locked = mesh_to_world(location, rotation, scale, pre_pivot, mesh.mesh.scale, [0.0; 3].into(), mesh.mesh.rot_origin);
        let Some(root) = self.root_bone(actor) else { return };
        let last = locked.then(&reference_frame(0, root.0, root.1)).origin;
        if let Some(instance) = self.instance_mut(actor) {
            instance.root_lock = Some(RootLock { locked, last, mode, pinned: root.1, sampled: 0.0, relock: false });
        }
        self.media.bone_data.forget_pose(actor);
    }

    /// The root bone's local position while `LockRootMotion` holds it with a non-zero mode.
    pub fn root_pin(&self, actor: ObjectId) -> Option<[f32; 3]> {
        self.instance(actor)?.root_lock.filter(|lock| lock.mode != 0).map(|lock| lock.pinned)
    }

    pub(crate) fn root_motion(&mut self, native: Native, actor: ObjectId) -> Value {
        self.sample_root_time(actor);
        let lock = self.instance(actor).and_then(|instance| instance.root_lock);
        let root = lock.and_then(|lock| {
            let (orientation, position) = self.root_bone(actor)?;
            Some(lock.locked.then(&reference_frame(0, orientation, position)))
        });
        match native {
            Native::GetRootLocation => Value::Vector(root.map_or([0.0; 3], |root| root.origin).into()),
            Native::GetRootRotation => Value::Rotator(root.map_or(Rotator::from([0; 3]), |root| {
                let [x, y, z] = root.axes.map(|axis| normalized(axis.into()));
                orthogonal_rotation(x, y, z)
            })),
            Native::GetRootLocationDelta => {
                let (Some(lock), Some(root)) = (lock, root) else { return Value::Vector([0.0; 3].into()) };
                if let Some(kept) = self.media.anims.instances.get_mut(actor).and_then(|instance| instance.root_lock.as_mut()) {
                    kept.last = root.origin;
                }
                if lock.relock {
                    self.lock_root_motion(actor, RELOCK_MODE);
                }
                Value::Vector([0, 1, 2].map(|i| root.origin[i] - lock.last[i]).into())
            }
            _ => Value::Rotator(Rotator::from([0; 3])),
        }
    }

    /// A root sample earlier than the last one (the animation wrapped or restarted) asks for a relock.
    fn sample_root_time(&mut self, actor: ObjectId) {
        let Some(time) = self.anim_channel(actor, 0).map(|(channel, _)| channel.frame) else { return };
        if let Some(lock) = self.media.anims.instances.get_mut(actor).and_then(|instance| instance.root_lock.as_mut()) {
            lock.relock |= time < lock.sampled;
            lock.sampled = time;
        }
    }

    fn root_bone(&mut self, actor: ObjectId) -> Option<LocalBone> {
        match self.kept_pose(actor) {
            Some(pose) => pose.first().copied(),
            None => {
                let mesh = self.posed_mesh(self.store.object_of(actor, Prop::Mesh)?)?;
                let bone = mesh.mesh.bones.first()?;
                Some((bone.orientation, bone.position))
            }
        }
    }
}
