use p2_math::Vector;
use rustc_hash::FxHashSet;
use crate::enums::EProbe;
use crate::{Error, LoaderRef, ObjectId, Value, Vm, Prop, Kind};

const SIGHT_CHECK_SECONDS: f32 = 0.1;
const SIGHT_IDLE_SECONDS: f32 = 0.2;
const NOISE_SLOTS: [[Prop; 3]; 2] = [[Prop::noise1spot, Prop::noise1time, Prop::noise1loudness], [Prop::noise2spot, Prop::noise2time, Prop::noise2loudness]];
const MAX_CONTROLLERS: usize = 100_000;

const REPEAT_DISTANCE_SQUARED: f32 = 2500.0;
const REPEAT_SECONDS: f32 = 0.2;
const REPEAT_LOUDNESS: f32 = 0.9;
const SLOT_SECONDS: f32 = 0.18;
const SIGHT_FAR_SQUARED: f32 = 64_000_000.0;
const SIGHT_NEAR_SQUARED: f32 = 4_000_000.0;
const SIGHT_SIDE_RATIO: f32 = 0.0001;
const SIGHT_HEAD: f32 = 0.8;
const SEEN_SECONDS: f32 = 1.0;
const MUFFLED_DISTANCE: f32 = 4.0;
const CORNER_REACH: f32 = 0.125;
const MAX_SOUND_CORNERS: usize = 32;
const MAX_NAVIGATION_POINTS: usize = 100_000;
const MONITOR_NEAR: f32 = 0.25;
const MONITOR_SPEED: f32 = 0.6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SightCheck {
    Full,
    Periodic,
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn make_noise(&mut self, actor: ObjectId, mut loudness: f32) -> Result<(), Error> {
        let Some(instigator) = self.store.object_of(actor, Prop::Instigator) else { return Ok(()) };
        if self.store.object_of(actor, Prop::Owner) == Some(instigator) || instigator == actor {
            loudness *= self.store.float_of(instigator, Prop::SoundDampening);
        }
        self.check_noise_hearing(actor, instigator, loudness)
    }

    fn check_noise_hearing(&mut self, actor: ObjectId, instigator: ObjectId, loudness: f32) -> Result<(), Error> {
        let Some(controller) = self.store.object_of(instigator, Prop::Controller) else { return Ok(()) };
        let now = self.level.map_or(0.0, |level| self.store.float_of(level, Prop::TimeSeconds));
        let location = self.store.vector(actor, Prop::Location);
        let slot = |vm: &Self, [spot, time, loud]: [Prop; 3]| {
            let offset = vm.store.vector(instigator, spot) - location;
            (vm.store.float_of(instigator, time), offset.dot(offset) < REPEAT_DISTANCE_SQUARED, vm.store.float_of(instigator, loud))
        };
        let (first, second) = (slot(self, NOISE_SLOTS[0]), slot(self, NOISE_SLOTS[1]));
        for (time, near, louder) in [first, second] {
            if now - REPEAT_SECONDS < time && near && loudness * REPEAT_LOUDNESS <= louder {
                return Ok(());
            }
        }
        let taken = if now - SLOT_SECONDS > first.0 {
            Some(0)
        } else if now - SLOT_SECONDS > second.0 {
            Some(1)
        } else {
            ((first.1 && first.2 <= loudness) || second.2 <= loudness).then_some(0)
        };
        if let Some(n) = taken {
            let [spot, time, loud] = NOISE_SLOTS[n];
            self.store.set(instigator, time, Value::Float(now));
            self.set_vector(instigator, spot, location);
            self.store.set(instigator, loud, Value::Float(loudness));
        }
        let everyone = self.is_player(instigator) || self.store.object_of(controller, Prop::Enemy).is_some_and(|enemy| self.is_player(enemy));
        let tag = self.store.name_of(actor, Prop::Tag);
        for listener in self.controllers() {
            if self.store.object_of(listener, Prop::Pawn) == Some(instigator) || (!everyone && self.store.name_of(listener, Prop::Tag) != tag) {
                continue;
            }
            if !self.is_probing(listener, EProbe::HearNoise as u32)? {
                continue;
            }
            if self.can_hear(listener, location, loudness, actor) {
                self.event(listener, crate::states::Event::HearNoise, [Value::Float(loudness), Value::Object(Some(actor))])?;
            }
        }
        Ok(())
    }

    fn can_hear(&self, listener: ObjectId, noise: Vector, loudness: f32, other: ObjectId) -> bool {
        let Some(instigator) = self.store.object_of(other, Prop::Instigator) else { return false };
        let Some(pawn) = self.store.object_of(listener, Prop::Pawn) else { return false };
        if self.store.object_of(instigator, Prop::Controller).is_none() {
            return false;
        }
        let at = self.store.vector(pawn, Prop::Location);
        let distance_squared = (at - noise).dot(at - noise);
        let threshold = self.store.float_of(pawn, Prop::HearingThreshold);
        let perceived = (self.store.float_of(pawn, Prop::Alertness) + 1.0).max(0.0) * threshold * threshold * loudness;
        if distance_squared > perceived {
            return false;
        }
        let zone_hearing = self.store.flag_of(pawn, Prop::bSameZoneHearing) || self.store.flag_of(pawn, Prop::bAdjacentZoneHearing);
        if zone_hearing && self.region_zone(pawn) == self.region_zone(other) {
            return true;
        }
        if self.store.flag_of(pawn, Prop::bAdjacentZoneHearing)
            && let (Some((_, _, own)), Some((_, _, heard))) = (self.region_of(pawn), self.region_of(other))
            && self.zones_connected(own, heard)
        {
            return true;
        }
        if !self.store.flag_of(pawn, Prop::bLOSHearing) {
            return false;
        }
        let eyes = Vector::new(at.x, at.y, at.z + self.store.float_of(pawn, Prop::BaseEyeHeight));
        let Some(from_eyes) = self.trace_bsp(eyes, noise, Vector::ZERO) else { return true };
        if self.store.flag_of(pawn, Prop::bMuffledHearing) && distance_squared * MUFFLED_DISTANCE < perceived {
            let from_noise = self.trace_bsp(noise, eyes, Vector::ZERO).map_or(from_eyes.location, |hit| hit.location);
            let wall = (from_eyes.location - from_noise).dot(from_eyes.location - from_noise);
            if distance_squared * MUFFLED_DISTANCE + wall * wall < perceived {
                return true;
            }
        }
        if !self.store.flag_of(pawn, Prop::bAroundCornerHearing) {
            return false;
        }
        let corners = self.sound_corners(at, self.store.vector(other, Prop::Location), perceived * CORNER_REACH);
        corners.into_iter().any(|corner| self.trace_bsp(noise, corner, Vector::ZERO).is_none() && self.trace_bsp(eyes, corner, Vector::ZERO).is_none())
    }

    fn sound_corners(&self, listener: Vector, maker: Vector, reach: f32) -> Vec<Vector> {
        let mut corners: Vec<(i32, Vector)> = Vec::new();
        let first = self.level.and_then(|level| self.store.object_of(level, Prop::NavigationPointList));
        for nav in std::iter::successors(first, |&nav| self.store.object_of(nav, Prop::nextNavigationPoint)).take(MAX_NAVIGATION_POINTS) {
            let spot = self.store.vector(nav, Prop::Location);
            let (to_listener, to_maker) = ((spot - listener).dot(spot - listener), (spot - maker).dot(spot - maker));
            if self.store.flag_of(nav, Prop::bPropagatesSound) && to_listener < reach && to_maker < reach {
                let cost = (to_listener + to_maker) as i32;
                corners.insert(corners.partition_point(|&(other, _)| other < cost), (cost, spot));
            }
        }
        corners.into_iter().take(MAX_SOUND_CORNERS).map(|(_, spot)| spot).collect()
    }

    pub(crate) fn region_zone(&self, actor: ObjectId) -> Option<ObjectId> {
        self.region_of(actor).and_then(|(zone, _, _)| zone)
    }

    pub(crate) fn line_of_sight_to(&mut self, controller: ObjectId, other: ObjectId, check: SightCheck) -> bool {
        let pawn = self.store.object_of(controller, Prop::Pawn);
        let target = self.store.object_of(controller, Prop::ViewTarget).or(pawn).unwrap_or(controller);
        let mut view = self.store.vector(target, Prop::Location);
        if Some(target) == pawn {
            view[2] += self.store.float_of(target, Prop::BaseEyeHeight);
        }
        let clear = |vm: &Self, from: Vector| vm.trace_world(from, view, Vector::ZERO).is_none();
        let location = self.store.vector(other, Prop::Location);
        let offset = location - self.store.vector(target, Prop::Location);
        let distance_squared = offset.dot(offset);
        let radius = self.store.float_of(other, Prop::CollisionRadius);
        if self.store.object_of(controller, Prop::Enemy) == Some(other) {
            let eyes = [location[0], location[1], location[2] + self.store.float_of(other, Prop::BaseEyeHeight)];
            if clear(self, location) || clear(self, eyes.into()) {
                let now = self.level.map_or(0.0, |level| self.store.float_of(level, Prop::TimeSeconds));
                self.store.set(controller, Prop::LastSeenTime, Value::Float(now));
                self.set_vector(controller, Prop::LastSeeingPos, self.store.vector(target, Prop::Location));
                self.set_vector(controller, Prop::LastSeenPos, location);
                self.store.set(controller, Prop::bEnemyInfoValid, Value::Bool(true));
                return true;
            }
        } else {
            if clear(self, location) {
                return true;
            }
            let player = self.store.flag_of(controller, Prop::bIsPlayer);
            if distance_squared > SIGHT_FAR_SQUARED || ((!player || !self.store.is_a(other, Kind::Pawn)) && distance_squared > SIGHT_NEAR_SQUARED) {
                return false;
            }
            let los_flag = self.store.flag_of(controller, Prop::bLOSflag);
            if check == SightCheck::Full || !los_flag {
                let head = [location[0], location[1], location[2] + self.store.float_of(other, Prop::CollisionHeight) * SIGHT_HEAD];
                if clear(self, head.into()) {
                    return true;
                }
            }
            if check == SightCheck::Periodic && !los_flag {
                return false;
            }
        }
        if radius * radius / distance_squared < SIGHT_SIDE_RATIO {
            return false;
        }
        let Vector { x, y, z } = location;
        let points = [Vector::new(x - radius, y + radius, z), Vector::new(x + radius, y + radius, z), Vector::new(x - radius, y - radius, z), Vector::new(x + radius, y - radius, z)];
        let (mut nearest, mut farthest) = (0, 0);
        let (mut min, mut max) = (points[0].dot(points[0]), points[0].dot(points[0]));
        for (index, point) in points.iter().enumerate().skip(1) {
            let size = (*point).dot(*point);
            if size > max {
                (max, farthest) = (size, index);
            } else if size < min {
                (min, nearest) = (size, index);
            }
        }
        (0..3).any(|index| index != nearest && index != farthest && clear(self, points[index]))
    }

    pub(crate) fn player_can_see_me(&self, actor: ObjectId) -> bool {
        let now = self.level.map_or(0.0, |level| self.store.float_of(level, Prop::TimeSeconds));
        now - self.store.float_of(actor, Prop::LastRenderTime) < SEEN_SECONDS
    }

    pub(crate) fn line_of_sight_trigger_tick(&mut self, trigger: ObjectId) -> Result<(), Error> {
        if let Some(player) = self.player_seeing(trigger) {
            self.event(trigger, crate::states::Event::PlayerSeesMe, [Value::Object(Some(player))])?;
        }
        let now = self.level.map_or(0.0, |level| self.store.float_of(level, Prop::TimeSeconds));
        self.store.set(trigger, Prop::OldTickTime, Value::Float(now));
        Ok(())
    }

    fn player_seeing(&mut self, trigger: ObjectId) -> Option<ObjectId> {
        let seen = self.store.object_of(trigger, Prop::SeenActor).filter(|&seen| !self.store.is_deleted(seen))?;
        if !self.store.flag_of(trigger, Prop::bEnabled)
            || self.store.flag_of(trigger, Prop::bTriggered)
            || self.store.float_of(seen, Prop::LastRenderTime) < self.store.float_of(trigger, Prop::OldTickTime)
        {
            return None;
        }
        let player = self.player()?;
        // Looking up the view target fills an empty ViewTarget with the pawn or the controller, as retail does.
        let viewer = self.store.object_of(player, Prop::ViewTarget).unwrap_or_else(|| {
            let target = self.store.object_of(player, Prop::Pawn).filter(|&pawn| !self.store.is_deleted(pawn)).unwrap_or(player);
            self.store.set(player, Prop::ViewTarget, Value::Object(Some(target)));
            target
        });
        let eye = self.store.vector(viewer, Prop::Location);
        let seen_at = self.store.vector(seen, Prop::Location);
        let in_view = watched(
            self.store.vector(trigger, Prop::Location),
            self.store.float_of(trigger, Prop::MaxViewDist),
            eye,
            self.store.rotator_of(player, Prop::Rotation).vector(),
            seen_at,
            self.store.float_of(trigger, Prop::RequiredViewDir),
        );
        (in_view && self.trace_world(eye, seen_at, Vector::ZERO).is_none()).then_some(player)
    }

    fn sight_paused(&self) -> bool {
        self.level.is_some_and(|level| self.store.object_of(level, Prop::Pauser).is_some())
    }

    pub(crate) fn controller_sight(&mut self, controller: ObjectId, delta: f32) -> Result<(), Error> {
        if self.sight_paused() || self.store.flag_of(controller, Prop::bStasis) {
            return Ok(());
        }
        if self.store.float_of(controller, Prop::SightCounter) < 0.0 {
            let gain = if self.is_probing(controller, EProbe::EnemyNotVisible as u32)? {
                self.check_enemy_visible(controller)?;
                SIGHT_CHECK_SECONDS
            } else {
                SIGHT_IDLE_SECONDS
            };
            let counter = self.store.float_of(controller, Prop::SightCounter) + gain;
            self.store.set(controller, Prop::SightCounter, Value::Float(counter));
        }
        let counter = self.store.float_of(controller, Prop::SightCounter) - delta;
        self.store.set(controller, Prop::SightCounter, Value::Float(counter));
        if self.store.is_deleted(controller) {
            return Ok(());
        }
        if let Some(pawn) = self.store.object_of(controller, Prop::Pawn).filter(|&p| !self.store.is_deleted(p))
            && !self.store.flag_of(pawn, Prop::bHidden)
            && !self.store.flag_of(pawn, Prop::bAmbientCreature)
        {
            self.show_self(controller)?;
        }
        self.check_monitored_pawn(controller)
    }

    fn check_monitored_pawn(&mut self, controller: ObjectId) -> Result<(), Error> {
        let Some(monitored) = self.store.object_of(controller, Prop::MonitoredPawn) else { return Ok(()) };
        let pawn = self.store.object_of(controller, Prop::Pawn).filter(|&p| !self.store.is_deleted(p));
        let alert = match pawn {
            Some(pawn) if !self.store.is_deleted(monitored) && self.store.object_of(monitored, Prop::Controller).is_some() => {
                let reach = self.store.float_of(controller, Prop::MonitorMaxDistSq);
                let start = self.store.vector(controller, Prop::MonitorStartLoc);
                let (at, location) = (self.store.vector(pawn, Prop::Location), self.store.vector(monitored, Prop::Location));
                let velocity = self.store.vector(monitored, Prop::Velocity);
                let apart = (location - at).dot(location - at);
                apart > reach
                    || (location - start).dot(location - start) > reach * MONITOR_NEAR
                    || (velocity.dot(velocity) > self.store.float_of(monitored, Prop::GroundSpeed) * MONITOR_SPEED && velocity.dot(start - at) > 0.0 && apart > reach * MONITOR_NEAR)
            }
            _ => true,
        };
        if alert {
            self.event(controller, crate::states::Event::MonitoredPawnAlert, Vec::new())?;
        }
        Ok(())
    }

    pub(crate) fn player_sight(&mut self, controller: ObjectId, delta: f32) -> Result<(), Error> {
        if self.sight_paused() {
            return Ok(());
        }
        let dilation = self.time_dilation();
        let seconds = if dilation > 0.0 { delta / dilation } else { delta };
        let counter = self.store.float_of(controller, Prop::SightCounter);
        let counter = if counter < 0.0 { counter + SIGHT_IDLE_SECONDS } else { counter };
        self.store.set(controller, Prop::SightCounter, Value::Float(counter - seconds));
        let Some(pawn) = self.store.object_of(controller, Prop::Pawn).filter(|&p| !self.store.is_deleted(p)) else { return Ok(()) };
        if !self.store.flag_of(pawn, Prop::bHidden) {
            self.show_self(controller)?;
        }
        Ok(())
    }

    fn check_enemy_visible(&mut self, controller: ObjectId) -> Result<(), Error> {
        let Some(enemy) = self.store.object_of(controller, Prop::Enemy) else { return Ok(()) };
        if !self.line_of_sight_to(controller, enemy, SightCheck::Full) {
            self.event(controller, crate::states::Event::EnemyNotVisible, Vec::new())?;
        }
        Ok(())
    }

    fn show_self(&mut self, controller: ObjectId) -> Result<(), Error> {
        let mut next = self.level.and_then(|level| self.store.object_of(level, Prop::ControllerList));
        for _ in 0..MAX_CONTROLLERS {
            let Some(other) = next else { break };
            let player = self.store.flag_of(controller, Prop::bIsPlayer);
            if other != controller && (player || self.store.flag_of(other, Prop::bIsPlayer)) && self.store.float_of(other, Prop::SightCounter) < 0.0 {
                let (probe, event) = if player { (EProbe::SeePlayer, crate::states::Event::SeePlayer) } else { (EProbe::SeeMonster, crate::states::Event::SeeMonster) };
                if self.is_probing(other, probe as u32)?
                    && let Some(pawn) = self.store.object_of(controller, Prop::Pawn)
                    && self.see_pawn(other, pawn, SightCheck::Periodic)
                {
                    self.event(other, event, [Value::Object(Some(pawn))])?;
                }
            }
            next = self.store.object_of(other, Prop::nextController);
        }
        Ok(())
    }

    pub(crate) fn is_player(&self, pawn: ObjectId) -> bool {
        self.store.object_of(pawn, Prop::Controller).is_some_and(|controller| self.store.flag_of(controller, Prop::bIsPlayer))
    }

    pub(crate) fn controllers(&self) -> Vec<ObjectId> {
        let (mut list, mut seen) = (Vec::new(), FxHashSet::default());
        let mut next = self.level.and_then(|level| self.store.object_of(level, Prop::ControllerList));
        while let Some(controller) = next {
            if !seen.insert(controller) {
                break;
            }
            list.push(controller);
            next = self.store.object_of(controller, Prop::nextController);
        }
        list
    }

    pub(crate) fn any_controller(&self, test: impl FnMut(ObjectId) -> bool) -> bool {
        let first = self.level.and_then(|level| self.store.object_of(level, Prop::ControllerList));
        std::iter::successors(first, |&controller| self.store.object_of(controller, Prop::nextController)).take(MAX_CONTROLLERS).any(test)
    }
}

fn watched(trigger: Vector, reach: f32, eye: Vector, look: Vector, seen: Vector, cone: f32) -> bool {
    (eye - trigger).size_squared() < reach * reach && (seen - eye).safe_normal().dot(look) > cone
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trigger_is_watched_only_strictly_inside_its_reach_and_cone() {
        let (trigger, seen, ahead) = (Vector::ZERO, Vector::new(1000.0, 0.0, 0.0), Vector::new(1.0, 0.0, 0.0));
        assert!(watched(trigger, 3000.0, Vector::new(-2999.0, 0.0, 0.0), ahead, seen, 0.96));
        assert!(!watched(trigger, 3000.0, Vector::new(-3000.0, 0.0, 0.0), ahead, seen, 0.96));
        assert!(!watched(trigger, 3000.0, Vector::ZERO, Vector::new(-1.0, 0.0, 0.0), seen, 0.96));
        assert!(!watched(trigger, 3000.0, Vector::ZERO, ahead, seen, 1.0));
        assert!(watched(trigger, 3000.0, Vector::ZERO, Vector::new(0.98, 0.199, 0.0), seen, 0.96));
        assert!(!watched(trigger, 3000.0, Vector::ZERO, Vector::new(0.95, 0.312, 0.0), seen, 0.96));
    }
}
