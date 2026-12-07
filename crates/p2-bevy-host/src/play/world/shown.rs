use std::borrow::Cow;
use std::collections::hash_map::Entry;

use p2_assets::pose::Frame;

use super::*;

pub(crate) struct Shown {
    pub(crate) clock: TickClock,
    glide: Glide,
    pub(crate) places: Places,
    view_from: Option<[(Vector, Rotator); 2]>,
    pose_from: FxHashMap<ObjectId, Vec<ChannelFrom>>,
    ragdoll_from: FxHashMap<ObjectId, [Vec<Frame>; 2]>,
    picked: Vec<Frame>,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            clock: TickClock::default(),
            glide: Glide { to_mid: 1.0, to_newest: 1.0 },
            places: Places::default(),
            view_from: None,
            pose_from: FxHashMap::default(),
            ragdoll_from: FxHashMap::default(),
            picked: Vec::new(),
        }
    }
}

impl Shown {
    pub(in crate::play) fn frame(&mut self, real_delta: f32) {
        self.glide = self.clock.frame(real_delta);
    }

    pub(super) fn tick(&mut self, old: &VmFrame, new: &VmFrame, actors: &FxHashMap<ObjectId, ActorSnapshot>, landed: &mut FxHashSet<ObjectId>) {
        let glide = self.glide;
        self.places.tick(glide, actors, landed);
        let shown = old.view.map(|view| (self.view((view.location, view.rotation)), (view.location, view.rotation)));
        self.view_from = shown.zip(new.view).filter(|((_, mid), to)| (to.location - mid.0).size() <= GLIDE_REACH).map(|((from, mid), _)| [from, mid]);
        let posed = |frame: &VmFrame, actor: &ObjectId| frame.poses.get(actor).is_some_and(Option::is_some);
        self.pose_from.retain(|actor, _| posed(old, actor) && posed(new, actor));
        for (&actor, pose) in &old.poses {
            let Some(pose) = pose.as_ref().filter(|_| posed(new, &actor)) else { continue };
            let shown = self.pose_from.entry(actor).or_default();
            let mut count = 0;
            for (index, channel) in channels(pose).enumerate() {
                let next = ChannelFrom::new(shown.get(index), ChannelTime::of(channel), glide);
                match shown.get_mut(index) {
                    Some(held) => *held = next,
                    None => shown.push(next),
                }
                count = index + 1;
            }
            shown.truncate(count);
        }
        let ragdolled = |actor: &ObjectId, bones: &[Frame]| new.ragdolls.get(actor).is_some_and(|now| now.len() == bones.len());
        self.ragdoll_from.retain(|actor, _| old.ragdolls.get(actor).is_some_and(|bones| ragdolled(actor, bones)));
        for (&actor, bones) in &old.ragdolls {
            if !ragdolled(&actor, bones) {
                continue;
            }
            match self.ragdoll_from.entry(actor) {
                Entry::Occupied(held) => {
                    let [from, mid] = held.into_mut();
                    glide.pick(&from[..], &mid[..], &bones[..], |a, b, t| glide_bones(a, b, t, &mut self.picked));
                    std::mem::swap(from, &mut self.picked);
                    mid.clone_from(bones);
                }
                Entry::Vacant(slot) => {
                    slot.insert([bones.clone(), bones.clone()]);
                }
            }
        }
        self.clock.tick(new.step);
        self.glide = self.clock.glide();
    }

    pub(in crate::play) fn view(&self, to: (Vector, Rotator)) -> (Vector, Rotator) {
        self.view_from.map_or(to, |[from, mid]| self.glide.pick(from, mid, to, glided))
    }

    pub(super) fn actor_place(&self, actor: ObjectId, now: &ActorSnapshot) -> Option<(Vector, Rotator)> {
        self.places.shown(actor, now, self.glide)
    }

    pub(crate) fn channel_time(&self, actor: ObjectId, index: usize, channel: &ChannelPose) -> f32 {
        glided_time(self.pose_from.get(&actor).and_then(|from| from.get(index)), ChannelTime::of(channel), self.glide)
    }

    pub(super) fn ragdoll<'a>(&'a self, actor: ObjectId, to: &'a [Frame]) -> Cow<'a, [Frame]> {
        let from = self.ragdoll_from.get(&actor).filter(|_| self.glide.to_newest < 1.0);
        from.map_or(to.into(), |[from, mid]| {
            let mut shown = Vec::new();
            self.glide.pick(&from[..], &mid[..], to, |a, b, t| glide_bones(a, b, t, &mut shown));
            shown.into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ragdoll_glides_kept_in_place_match_glides_made_anew() {
        let bones = |x: f32, count: usize| (0..count).map(|i| Frame { axes: [[1.0, x, 0.0], [0.0, 1.0, x], [x, 0.0, 1.0]], origin: [x, i as f32, 0.0] }).collect::<Vec<_>>();
        let frame = |entries: &[(u32, f32, usize)]| VmFrame { ragdolls: entries.iter().map(|&(id, x, count)| (ObjectId::from_index(id), bones(x, count))).collect(), ..VmFrame::default() };
        let frames = [
            frame(&[(1, 0.0, 3), (2, 0.0, 2)]),
            frame(&[(1, 1.0, 3), (2, 0.5, 2)]),
            frame(&[(1, 2.5, 3), (2, 0.7, 4)]),
            frame(&[(1, 3.0, 3), (2, 0.9, 4), (3, 1.0, 1)]),
            frame(&[(1, 4.0, 3), (3, 1.5, 1)]),
            frame(&[(1, 4.5, 3), (3, 2.0, 1)]),
        ];
        let glides = [(0.3, 0.0), (1.0, 0.4), (0.6, 0.0), (1.0, 0.9), (0.2, 0.0)].map(|(to_mid, to_newest)| Glide { to_mid, to_newest });
        let mut shown = Shown::default();
        let mut made: FxHashMap<ObjectId, [Vec<Frame>; 2]> = FxHashMap::default();
        for (pair, glide) in frames.windows(2).zip(glides) {
            let [old, new] = pair else { unreachable!() };
            made = old
                .ragdolls
                .iter()
                .filter(|(actor, bones)| new.ragdolls.get(*actor).is_some_and(|now| now.len() == bones.len()))
                .map(|(&actor, bones)| {
                    let mut glided = bones.clone();
                    if let Some([from, mid]) = made.get(&actor) {
                        glide.pick(&from[..], &mid[..], &bones[..], |a, b, t| glide_bones(a, b, t, &mut glided));
                    }
                    (actor, [glided, bones.clone()])
                })
                .collect();
            shown.glide = glide;
            shown.tick(old, new, &FxHashMap::default(), &mut FxHashSet::default());
            assert_eq!(shown.ragdoll_from, made);
        }
    }

    #[test]
    fn the_view_and_an_actor_stand_at_the_same_shown_time() {
        let view = |x: f32| p2_unreal::PlayerView { actor: None, location: [x, 0.0, 0.0].into(), rotation: [0; 3].into(), behind: false, interpolating: false, cutscene: false, bob_time: 0.0 };
        let (old, new) = (VmFrame { view: Some(view(0.0)), ..VmFrame::default() }, VmFrame { view: Some(view(10.0)), ..VmFrame::default() });
        let mover = ObjectId::from_index(1);
        let (before, now) = (ActorSnapshot::kept_at([0.0; 3], None), ActorSnapshot::kept_at([10.0, 0.0, 0.0], None));
        let mut shown = Shown::default();
        shown.tick(&old, &new, &FxHashMap::default(), &mut FxHashSet::default());
        shown.places.changed(mover, Some(&before), &now);
        for (glide, at) in [(Glide { to_mid: 1.0, to_newest: 0.25 }, 2.5), (Glide { to_mid: 1.0, to_newest: 0.5 }, 5.0), (Glide { to_mid: 1.0, to_newest: 1.0 }, 10.0)] {
            shown.glide = glide;
            let seen = shown.view((new.view.unwrap().location, [0; 3].into())).0;
            let stands = shown.actor_place(mover, &now).unwrap().0;
            assert_eq!((seen, stands), (Vector::from([at, 0.0, 0.0]), Vector::from([at, 0.0, 0.0])));
        }
    }
}
