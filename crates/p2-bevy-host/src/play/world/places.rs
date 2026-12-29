use super::*;
use bevy::math::{Mat4, Vec3};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct BoneFrame {
    pub(crate) location: Vector,
    pub(crate) axes: [Vector; 3],
}

pub(crate) fn axes_matrix(axes: [Vector; 3], origin: Vec3) -> Mat4 {
    let [x, y, z] = axes.map(|axis| Vec3::from_array(axis.into()).extend(0.0));
    Mat4::from_cols(x, y, z, origin.extend(1.0))
}

impl BoneFrame {
    pub(crate) fn of(frame: Mat4) -> Self {
        let axes = [frame.x_axis, frame.y_axis, frame.z_axis].map(|axis| axis.truncate().to_array());
        Self { location: frame.w_axis.truncate().to_array().into(), axes: axes.map(Vector::from) }
    }

    pub(crate) fn placement(self) -> (Vector, Rotator) {
        let [x, y, z] = self.axes;
        (self.location, p2_unreal::orthogonal_rotation(x, y, z))
    }
}

#[derive(Default)]
pub(crate) struct Places {
    gliding: FxHashMap<ObjectId, [(Vector, Rotator); 2]>,
    on_bones: FxHashMap<ObjectId, (ObjectId, BoneFrame, BoneFrame)>,
    untold: FxHashSet<ObjectId>,
}

impl Places {
    pub(super) fn tick(&mut self, glide: Glide, actors: &FxHashMap<ObjectId, ActorSnapshot>, landed: &mut FxHashSet<ObjectId>) {
        self.gliding.retain(|actor, [from, mid]| {
            let on_its_way = actors.get(actor).filter(|_| glide.to_newest < 1.0);
            let kept = on_its_way.is_some_and(|to| {
                let to = (to.location, to.rotation);
                *from = glide.pick(*from, *mid, to, glided);
                *mid = to;
                *from != to
            });
            if !kept {
                landed.insert(*actor);
            }
            kept
        });
    }

    pub(super) fn changed(&mut self, actor: ObjectId, before: Option<&ActorSnapshot>, now: &ActorSnapshot) {
        if let Some(before) = before {
            if now.gone || (now.location - before.location).size() > GLIDE_REACH {
                self.gliding.remove(&actor);
            } else if (before.location, before.rotation) != (now.location, now.rotation) {
                self.gliding.entry(actor).or_insert([(before.location, before.rotation); 2]);
            }
        }
        let base = now.attachment.as_ref().filter(|_| !now.gone).map(|attachment| attachment.base);
        if self.on_bones.get(&actor).is_some_and(|&(placed_on, ..)| Some(placed_on) != base) {
            self.on_bones.remove(&actor);
            self.untold.remove(&actor);
        }
    }

    pub(super) fn limb_transition(&mut self, limb: &p2_unreal::SeveredLimb, now: &ActorSnapshot) -> bool {
        if limb.impacted {
            return self.gliding.remove(&limb.actor).is_some();
        }
        let Some(launch) = limb.launch else { return false };
        if now.gone || now.attachment.is_some() || (launch.0 - now.location).size() > 12.0 || self.glides(limb.actor) {
            return false;
        }
        self.gliding.insert(limb.actor, [launch; 2]);
        true
    }

    pub(crate) fn glides(&self, actor: ObjectId) -> bool {
        self.gliding.contains_key(&actor)
    }

    pub(in crate::play) fn shown(&self, actor: ObjectId, now: &ActorSnapshot, glide: Glide) -> Option<(Vector, Rotator)> {
        if now.attachment.is_some() {
            return self.bone_frame(actor).map(BoneFrame::placement);
        }
        let to = (now.location, now.rotation);
        Some(self.gliding.get(&actor).map_or(to, |&[from, mid]| glide.pick(from, mid, to, glided)))
    }

    pub(in crate::play) fn newest(&self, actor: ObjectId, now: &ActorSnapshot) -> Option<(Vector, Rotator)> {
        if now.attachment.is_some() { self.bone_frame(actor).map(BoneFrame::placement) } else { Some((now.location, now.rotation)) }
    }

    pub(crate) fn bone_frame(&self, actor: ObjectId) -> Option<BoneFrame> {
        self.on_bones.get(&actor).map(|&(.., drawn)| drawn)
    }

    pub(crate) fn put_on_bone(&mut self, actor: ObjectId, base: ObjectId, told: BoneFrame, drawn: BoneFrame) {
        let before = self.on_bones.insert(actor, (base, told, drawn));
        if before.is_none_or(|(was_on, was_told, _)| (was_on, was_told) != (base, told)) {
            self.untold.insert(actor);
        }
    }

    pub(in crate::play) fn tell(&mut self, visible: &FxHashSet<ObjectId>, told: &mut Vec<(ObjectId, BoneFrame)>) {
        let on_bones = &self.on_bones;
        told.extend(self.untold.drain().filter_map(|actor| on_bones.get(&actor).filter(|(base, ..)| visible.contains(base)).map(|&(_, told, _)| (actor, told))));
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/world/places.rs"]
mod tests;
