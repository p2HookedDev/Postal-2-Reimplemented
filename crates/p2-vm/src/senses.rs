use p2_math::Vector;
use rustc_hash::FxHashSet;
use crate::enums::EProbe;
use crate::{Error, LoaderRef, NameId, ObjectId, Value, Vm, Kind};
use crate::classes;
use crate::native::Field;
use crate::world::trace;

const SIGHT_CHECK_SECONDS: f32 = 0.1;
const SIGHT_IDLE_SECONDS: f32 = 0.2;
const NOISE_SLOTS: [(Field<Vector>, Field<f32>, Field<f32>); 2] = [(classes::Pawn::noise1spot, classes::Pawn::noise1time, classes::Pawn::noise1loudness), (classes::Pawn::noise2spot, classes::Pawn::noise2time, classes::Pawn::noise2loudness)];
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
        let Some(instigator) = self.store.read_or(actor, classes::Actor::Instigator, None) else { return Ok(()) };
        if self.store.read_or(actor, classes::Actor::Owner, None) == Some(instigator) || instigator == actor {
            loudness *= self.store.read_or(instigator, classes::Pawn::SoundDampening, 0.0);
        }
        self.check_noise_hearing(actor, instigator, loudness)
    }

    fn check_noise_hearing(&mut self, actor: ObjectId, instigator: ObjectId, loudness: f32) -> Result<(), Error> {
        let Some(controller) = self.store.read_or(instigator, classes::Pawn::Controller, None) else { return Ok(()) };
        let now = self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0));
        let location = self.store.vector(actor, classes::Actor::Location);
        let slot = |vm: &Self, (spot, time, loud): (Field<Vector>, Field<f32>, Field<f32>)| {
            let offset = vm.store.vector(instigator, spot) - location;
            (vm.store.read_or(instigator, time, 0.0), offset.dot(offset) < REPEAT_DISTANCE_SQUARED, vm.store.read_or(instigator, loud, 0.0))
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
            let (spot, time, loud) = NOISE_SLOTS[n];
            self.store.set(instigator, time, Value::Float(now));
            self.store.set_vector(instigator, spot, location);
            self.store.set(instigator, loud, Value::Float(loudness));
        }
        let everyone = self.is_player(instigator) || self.store.read_or(controller, classes::Controller::Enemy, None).is_some_and(|enemy| self.is_player(enemy));
        let tag = self.store.read_or(actor, classes::Actor::Tag, NameId::NONE);
        for listener in self.controllers() {
            if self.store.read_or(listener, classes::Controller::Pawn, None) == Some(instigator) || (!everyone && self.store.read_or(listener, classes::Actor::Tag, NameId::NONE) != tag) {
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

    fn can_hear(&mut self, listener: ObjectId, noise: Vector, loudness: f32, other: ObjectId) -> bool {
        let Some(instigator) = self.store.read_or(other, classes::Actor::Instigator, None) else { return false };
        let Some(pawn) = self.store.read_or(listener, classes::Controller::Pawn, None) else { return false };
        if self.store.read_or(instigator, classes::Pawn::Controller, None).is_none() {
            return false;
        }
        let at = self.store.vector(pawn, classes::Actor::Location);
        let distance_squared = (at - noise).dot(at - noise);
        let threshold = self.store.read_or(pawn, classes::Pawn::HearingThreshold, 0.0);
        let perceived = (self.store.read_or(pawn, classes::Pawn::Alertness, 0.0) + 1.0).max(0.0) * threshold * threshold * loudness;
        if distance_squared > perceived {
            return false;
        }
        let zone_hearing = self.store.read_or(pawn, classes::Pawn::bSameZoneHearing, false) || self.store.read_or(pawn, classes::Pawn::bAdjacentZoneHearing, false);
        if zone_hearing && self.region_zone(pawn) == self.region_zone(other) {
            return true;
        }
        if self.store.read_or(pawn, classes::Pawn::bAdjacentZoneHearing, false)
            && let (Some((_, _, own)), Some((_, _, heard))) = (self.region_of(pawn), self.region_of(other))
            && self.zones_connected(own, heard)
        {
            return true;
        }
        if !self.store.read_or(pawn, classes::Pawn::bLOSHearing, false) {
            return false;
        }
        let eyes = Vector::new(at.x, at.y, at.z + self.store.read_or(pawn, classes::Pawn::BaseEyeHeight, 0.0));
        if self.fast_line_clear(eyes, noise) {
            return true;
        }
        if self.store.read_or(pawn, classes::Pawn::bMuffledHearing, false) && distance_squared * MUFFLED_DISTANCE < perceived {
            // A missed line keeps the previous result's location, which starts at the origin.
            let from_eyes = self.first_hit(eyes, noise, Vector::ZERO, Some(listener), trace::LEVEL).map_or(Vector::ZERO, |(_, hit)| hit.location);
            let from_noise = self.first_hit(noise, eyes, Vector::ZERO, Some(listener), trace::LEVEL).map_or(from_eyes, |(_, hit)| hit.location);
            let wall = (from_eyes - from_noise).dot(from_eyes - from_noise);
            if distance_squared * MUFFLED_DISTANCE + wall * wall < perceived {
                return true;
            }
        }
        if !self.store.read_or(pawn, classes::Pawn::bAroundCornerHearing, false) {
            return false;
        }
        let corners = self.sound_corners(at, self.store.vector(other, classes::Actor::Location), perceived * CORNER_REACH);
        corners.into_iter().any(|corner| self.fast_line_clear(noise, corner) && self.fast_line_clear(eyes, corner))
    }

    fn sound_corners(&self, listener: Vector, maker: Vector, reach: f32) -> Vec<Vector> {
        let mut corners: Vec<(i32, Vector)> = Vec::new();
        let first = self.level.and_then(|level| self.store.read_or(level, classes::LevelInfo::NavigationPointList, None));
        for nav in std::iter::successors(first, |&nav| self.store.read_or(nav, classes::NavigationPoint::nextNavigationPoint, None)).take(MAX_NAVIGATION_POINTS) {
            let spot = self.store.vector(nav, classes::Actor::Location);
            let (to_listener, to_maker) = ((spot - listener).dot(spot - listener), (spot - maker).dot(spot - maker));
            if self.store.read_or(nav, classes::NavigationPoint::bPropagatesSound, false) && to_listener < reach && to_maker < reach {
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
        let pawn = self.store.read_or(controller, classes::Controller::Pawn, None);
        let target = self.store.read_or(controller, classes::PlayerController::ViewTarget, None).or(pawn).unwrap_or(controller);
        let mut view = self.store.vector(target, classes::Actor::Location);
        if Some(target) == pawn {
            view[2] += self.store.read_or(target, classes::Pawn::BaseEyeHeight, 0.0);
        }
        let world_target = self.world_trace_can_hit(other);
        let clear = |vm: &mut Self, point: Vector| {
            if !world_target {
                return !vm.any_hit(view, point, Vector::ZERO, Some(controller), trace::WORLD);
            }
            // The BSP and terrain are tested first and end the line, so they block a mover or mesh target even from behind it.
            match vm.first_hit(view, point, Vector::ZERO, Some(controller), trace::LEVEL) {
                Some((hit, _)) => hit == Some(other),
                None => vm.first_hit(view, point, Vector::ZERO, Some(controller), trace::MOVERS | trace::LEVEL_GEOMETRY).is_none_or(|(hit, _)| hit == Some(other)),
            }
        };
        let location = self.store.vector(other, classes::Actor::Location);
        let offset = location - self.store.vector(target, classes::Actor::Location);
        let distance_squared = offset.dot(offset);
        let radius = self.store.read_or(other, classes::Actor::CollisionRadius, 0.0);
        if self.store.read_or(controller, classes::Controller::Enemy, None) == Some(other) {
            let eyes = [location[0], location[1], location[2] + self.store.read_or(other, classes::Pawn::BaseEyeHeight, 0.0)];
            if clear(self, location) || clear(self, eyes.into()) {
                let now = self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0));
                self.store.set(controller, classes::Controller::LastSeenTime, Value::Float(now));
                self.store.set_vector(controller, classes::Controller::LastSeeingPos, self.store.vector(target, classes::Actor::Location));
                self.store.set_vector(controller, classes::Controller::LastSeenPos, location);
                self.store.set(controller, classes::Controller::bEnemyInfoValid, Value::Bool(true));
                return true;
            }
        } else {
            if clear(self, location) {
                return true;
            }
            let player = self.store.read_or(controller, classes::Controller::bIsPlayer, false);
            if distance_squared > SIGHT_FAR_SQUARED || ((!player || !self.store.is_a(other, Kind::Pawn)) && distance_squared > SIGHT_NEAR_SQUARED) {
                return false;
            }
            let los_flag = self.store.read_or(controller, classes::Controller::bLOSflag, false);
            if check == SightCheck::Full || !los_flag {
                let head = [location[0], location[1], location[2] + self.store.read_or(other, classes::Actor::CollisionHeight, 0.0) * SIGHT_HEAD];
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

    pub(crate) fn player_can_see_me(&mut self, actor: ObjectId) -> bool {
        if matches!(self.net_mode(), Some(crate::enums::ENetMode::Standalone | crate::enums::ENetMode::Client)) {
            let now = self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0));
            return now - self.store.read_or(actor, classes::Actor::LastRenderTime, 0.0) < SEEN_SECONDS;
        }
        let mut next = self.level.and_then(|level| self.store.read_or(level, classes::LevelInfo::ControllerList, None));
        for _ in 0..MAX_CONTROLLERS {
            let Some(controller) = next else { break };
            next = self.store.read_or(controller, classes::Controller::nextController, None);
            if self.store.is_a(controller, Kind::PlayerController) && self.player_sees(controller, actor) {
                return true;
            }
        }
        false
    }

    fn player_sees(&mut self, player: ObjectId, actor: ObjectId) -> bool {
        let viewer = self.store.read_or(player, classes::PlayerController::ViewTarget, None).unwrap_or_else(|| {
            let target = self.pawn_or_controller(player);
            self.store.set(player, classes::PlayerController::ViewTarget, Value::Object(Some(target)));
            target
        });
        if viewer == actor {
            return true;
        }
        let offset = self.store.vector(actor, classes::Actor::Location) - self.store.vector(viewer, classes::Actor::Location);
        let facing = (!self.store.read_or(player, classes::PlayerController::bBehindView, false)).then(|| self.store.rotator_of(player, classes::Actor::Rotation).vector());
        within_player_view(offset, self.store.read_or(actor, classes::Actor::CollisionRadius, 0.0), facing)
            && self.line_of_sight_to(player, actor, SightCheck::Full)
    }

    pub(crate) fn line_of_sight_trigger_tick(&mut self, trigger: ObjectId) -> Result<(), Error> {
        if let Some(player) = self.player_seeing(trigger) {
            self.event(trigger, crate::states::Event::PlayerSeesMe, [Value::Object(Some(player))])?;
        }
        let now = self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0));
        self.store.set(trigger, classes::LineOfSightTrigger::OldTickTime, Value::Float(now));
        Ok(())
    }

    fn player_seeing(&mut self, trigger: ObjectId) -> Option<ObjectId> {
        let seen = self.store.read_or(trigger, classes::LineOfSightTrigger::SeenActor, None).filter(|&seen| !self.store.is_deleted(seen))?;
        if !self.store.read_or(trigger, classes::LineOfSightTrigger::bEnabled, false)
            || self.store.read_or(trigger, classes::LineOfSightTrigger::bTriggered, false)
            || self.store.read_or(seen, classes::Actor::LastRenderTime, 0.0) < self.store.read_or(trigger, classes::LineOfSightTrigger::OldTickTime, 0.0)
        {
            return None;
        }
        let player = self.player()?;
        // Looking up the view target fills an empty ViewTarget with the pawn or the controller, as retail does.
        let viewer = self.store.read_or(player, classes::PlayerController::ViewTarget, None).unwrap_or_else(|| {
            let target = self.pawn_or_controller(player);
            self.store.set(player, classes::PlayerController::ViewTarget, Value::Object(Some(target)));
            target
        });
        let eye = self.store.vector(viewer, classes::Actor::Location);
        let seen_at = self.store.vector(seen, classes::Actor::Location);
        let in_view = watched(
            self.store.vector(trigger, classes::Actor::Location),
            self.store.read_or(trigger, classes::LineOfSightTrigger::MaxViewDist, 0.0),
            eye,
            self.store.rotator_of(player, classes::Actor::Rotation).vector(),
            seen_at,
            self.store.read_or(trigger, classes::LineOfSightTrigger::RequiredViewDir, 0.0),
        );
        (in_view && !self.any_hit(eye, seen_at, Vector::ZERO, Some(trigger), trace::WORLD)).then_some(player)
    }

    fn sight_paused(&self) -> bool {
        self.level.is_some_and(|level| self.store.read_or(level, classes::LevelInfo::Pauser, None).is_some())
    }

    pub(crate) fn controller_sight(&mut self, controller: ObjectId, delta: f32) -> Result<(), Error> {
        if self.sight_paused() || self.store.read_or(controller, classes::Actor::bStasis, false) {
            return Ok(());
        }
        if self.store.read_or(controller, classes::Controller::SightCounter, 0.0) < 0.0 {
            let gain = if self.is_probing(controller, EProbe::EnemyNotVisible as u32)? {
                self.check_enemy_visible(controller)?;
                SIGHT_CHECK_SECONDS
            } else {
                SIGHT_IDLE_SECONDS
            };
            let counter = self.store.read_or(controller, classes::Controller::SightCounter, 0.0) + gain;
            self.store.set(controller, classes::Controller::SightCounter, Value::Float(counter));
        }
        let counter = self.store.read_or(controller, classes::Controller::SightCounter, 0.0) - delta;
        self.store.set(controller, classes::Controller::SightCounter, Value::Float(counter));
        if self.store.is_deleted(controller) {
            return Ok(());
        }
        if let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None).filter(|&p| !self.store.is_deleted(p))
            && !self.store.read_or(pawn, classes::Actor::bHidden, false)
            && !self.store.read_or(pawn, classes::Pawn::bAmbientCreature, false)
        {
            self.show_self(controller)?;
        }
        self.check_monitored_pawn(controller)
    }

    fn check_monitored_pawn(&mut self, controller: ObjectId) -> Result<(), Error> {
        let Some(monitored) = self.store.read_or(controller, classes::Controller::MonitoredPawn, None) else { return Ok(()) };
        let pawn = self.store.read_or(controller, classes::Controller::Pawn, None).filter(|&p| !self.store.is_deleted(p));
        let alert = match pawn {
            Some(pawn) if !self.store.is_deleted(monitored) && self.store.read_or(monitored, classes::Pawn::Controller, None).is_some() => {
                let reach = self.store.read_or(controller, classes::Controller::MonitorMaxDistSq, 0.0);
                let start = self.store.vector(controller, classes::Controller::MonitorStartLoc);
                let (at, location) = (self.store.vector(pawn, classes::Actor::Location), self.store.vector(monitored, classes::Actor::Location));
                let velocity = self.store.vector(monitored, classes::Actor::Velocity);
                let apart = (location - at).dot(location - at);
                apart > reach
                    || (location - start).dot(location - start) > reach * MONITOR_NEAR
                    || (velocity.dot(velocity) > self.store.read_or(monitored, classes::Pawn::GroundSpeed, 0.0) * MONITOR_SPEED && velocity.dot(start - at) > 0.0 && apart > reach * MONITOR_NEAR)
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
        let counter = self.store.read_or(controller, classes::Controller::SightCounter, 0.0);
        let counter = if counter < 0.0 { counter + SIGHT_IDLE_SECONDS } else { counter };
        self.store.set(controller, classes::Controller::SightCounter, Value::Float(counter - delta));
        let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None).filter(|&p| !self.store.is_deleted(p)) else { return Ok(()) };
        if !self.store.read_or(pawn, classes::Actor::bHidden, false) {
            self.show_self(controller)?;
        }
        Ok(())
    }

    fn check_enemy_visible(&mut self, controller: ObjectId) -> Result<(), Error> {
        let Some(enemy) = self.store.read_or(controller, classes::Controller::Enemy, None) else { return Ok(()) };
        if !self.line_of_sight_to(controller, enemy, SightCheck::Full) {
            self.event(controller, crate::states::Event::EnemyNotVisible, Vec::new())?;
        }
        Ok(())
    }

    fn show_self(&mut self, controller: ObjectId) -> Result<(), Error> {
        let mut next = self.level.and_then(|level| self.store.read_or(level, classes::LevelInfo::ControllerList, None));
        for _ in 0..MAX_CONTROLLERS {
            let Some(other) = next else { break };
            let player = self.store.read_or(controller, classes::Controller::bIsPlayer, false);
            if other != controller && (player || self.store.read_or(other, classes::Controller::bIsPlayer, false)) && self.store.read_or(other, classes::Controller::SightCounter, 0.0) < 0.0 {
                let (probe, event) = if player { (EProbe::SeePlayer, crate::states::Event::SeePlayer) } else { (EProbe::SeeMonster, crate::states::Event::SeeMonster) };
                if self.is_probing(other, probe as u32)?
                    && let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None)
                    && self.see_pawn(other, pawn, SightCheck::Periodic)
                {
                    self.event(other, event, [Value::Object(Some(pawn))])?;
                }
            }
            next = self.store.read_or(other, classes::Controller::nextController, None);
        }
        Ok(())
    }

    pub(crate) fn is_player(&self, pawn: ObjectId) -> bool {
        self.store.read_or(pawn, classes::Pawn::Controller, None).is_some_and(|controller| self.store.read_or(controller, classes::Controller::bIsPlayer, false))
    }

    pub(crate) fn controllers(&self) -> Vec<ObjectId> {
        let (mut list, mut seen) = (Vec::new(), FxHashSet::default());
        let mut next = self.level.and_then(|level| self.store.read_or(level, classes::LevelInfo::ControllerList, None));
        while let Some(controller) = next {
            if !seen.insert(controller) {
                break;
            }
            list.push(controller);
            next = self.store.read_or(controller, classes::Controller::nextController, None);
        }
        list
    }

    pub(crate) fn any_controller(&self, test: impl FnMut(ObjectId) -> bool) -> bool {
        let first = self.level.and_then(|level| self.store.read_or(level, classes::LevelInfo::ControllerList, None));
        std::iter::successors(first, |&controller| self.store.read_or(controller, classes::Controller::nextController, None)).take(MAX_CONTROLLERS).any(test)
    }
}

/// Retail squares the facing dot, so an actor straight behind a first-person viewer also passes.
fn within_player_view(offset: Vector, radius: f32, facing: Option<Vector>) -> bool {
    const REACH_PER_RADIUS: f64 = 100_000.0;
    const RADIUS_PAD: f64 = 3.6;
    const CONE_RATIO: f32 = 0.25;
    let distance_squared = offset.dot(offset);
    f64::from(distance_squared) < (f64::from(radius) + RADIUS_PAD) * REACH_PER_RADIUS
        && facing.is_none_or(|look| look.dot(offset).powi(2) >= distance_squared * CONE_RATIO)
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

    #[test]
    fn a_player_view_reaches_by_radius_and_squares_the_facing() {
        let ahead = Some(Vector::new(1.0, 0.0, 0.0));
        assert!(within_player_view(Vector::new(1000.0, 0.0, 0.0), 10.0, ahead));
        assert!(!within_player_view(Vector::new(1200.0, 0.0, 0.0), 10.0, ahead));
        assert!(within_player_view(Vector::new(-1000.0, 0.0, 0.0), 10.0, ahead));
        assert!(!within_player_view(Vector::new(0.0, 1000.0, 0.0), 10.0, ahead));
        assert!(within_player_view(Vector::new(0.0, 1000.0, 0.0), 10.0, None));
    }
}
