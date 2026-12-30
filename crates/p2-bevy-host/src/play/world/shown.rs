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
    canvas_from: FxHashMap<DrawKey, Vec<ChannelFrom>>,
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
            canvas_from: FxHashMap::default(),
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
        let same_shot = |before: &p2_unreal::PlayerView, now: &p2_unreal::PlayerView| (before.actor, before.behind, before.cutscene) == (now.actor, now.behind, now.cutscene);
        let continued = old.view.zip(new.view).filter(|(before, now)| same_shot(before, now) && (now.location - before.location).size() <= GLIDE_REACH);
        self.view_from = continued.map(|(before, now)| {
            let mid = (before.location, before.rotation);
            let mut turns = [self.view(mid), mid];
            if old.takes_mouse_look() && !new.takes_mouse_look() && !now.behind && !now.interpolating && !now.cutscene {
                for (_, rotation) in &mut turns {
                    *rotation = now.rotation;
                }
            }
            turns
        });
        let posed = |frame: &VmFrame, actor: &ObjectId| frame.poses.get(actor).is_some_and(Option::is_some);
        self.pose_from.retain(|actor, _| posed(old, actor) && posed(new, actor));
        for (&actor, pose) in &old.poses {
            let Some(pose) = pose.as_ref().filter(|_| posed(new, &actor)) else { continue };
            remember_channels(self.pose_from.entry(actor).or_default(), pose, glide);
        }
        let continuing = |key: &DrawKey| {
            let from = old.hud.draws.get(key)?;
            let to = new.hud.draws.get(key)?;
            to.pose.as_ref()?;
            (from.root == to.root && from.model == to.model).then_some(from.pose.as_deref()?)
        };
        self.canvas_from.retain(|key, _| continuing(key).is_some());
        for &key in old.hud.draws.keys() {
            if let Some(pose) = continuing(&key) {
                remember_channels(self.canvas_from.entry(key).or_default(), pose, glide);
            }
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

    pub(crate) fn canvas_time(&self, key: DrawKey, index: usize, channel: &ChannelPose) -> f32 {
        glided_time(self.canvas_from.get(&key).and_then(|from| from.get(index)), ChannelTime::of(channel), self.glide)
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

fn remember_channels(shown: &mut Vec<ChannelFrom>, pose: &ActorPose, glide: Glide) {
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

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/world/shown.rs"]
mod tests;
