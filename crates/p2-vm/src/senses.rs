use p2_math::Vector;
use rustc_hash::FxHashSet;
use crate::enums::EProbe;
use crate::{Error, LoaderRef, ObjectId, Value, Vm, Kind};
use crate::classes;
use crate::native::Field;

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
        let Some(instigator) = self.store.object_of(actor, classes::Actor::Instigator) else { return Ok(()) };
        if self.store.object_of(actor, classes::Actor::Owner) == Some(instigator) || instigator == actor {
            loudness *= self.store.float_of(instigator, classes::Pawn::SoundDampening);
        }
        self.check_noise_hearing(actor, instigator, loudness)
    }

    fn check_noise_hearing(&mut self, actor: ObjectId, instigator: ObjectId, loudness: f32) -> Result<(), Error> {
        let Some(controller) = self.store.object_of(instigator, classes::Pawn::Controller) else { return Ok(()) };
        let now = self.level.map_or(0.0, |level| self.store.float_of(level, classes::LevelInfo::TimeSeconds));
        let location = self.store.vector(actor, classes::Actor::Location);
        let slot = |vm: &Self, (spot, time, loud): (Field<Vector>, Field<f32>, Field<f32>)| {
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
            let (spot, time, loud) = NOISE_SLOTS[n];
            self.store.set(instigator, time, Value::Float(now));
            self.set_vector(instigator, spot, location);
            self.store.set(instigator, loud, Value::Float(loudness));
        }
        let everyone = self.is_player(instigator) || self.store.object_of(controller, classes::Controller::Enemy).is_some_and(|enemy| self.is_player(enemy));
        let tag = self.store.name_of(actor, classes::Actor::Tag);
        for listener in self.controllers() {
            if self.store.object_of(listener, classes::Controller::Pawn) == Some(instigator) || (!everyone && self.store.name_of(listener, classes::Actor::Tag) != tag) {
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
        let Some(instigator) = self.store.object_of(other, classes::Actor::Instigator) else { return false };
        let Some(pawn) = self.store.object_of(listener, classes::Controller::Pawn) else { return false };
        if self.store.object_of(instigator, classes::Pawn::Controller).is_none() {
            return false;
        }
        let at = self.store.vector(pawn, classes::Actor::Location);
        let distance_squared = (at - noise).dot(at - noise);
        let threshold = self.store.float_of(pawn, classes::Pawn::HearingThreshold);
        let perceived = (self.store.float_of(pawn, classes::Pawn::Alertness) + 1.0).max(0.0) * threshold * threshold * loudness;
        if distance_squared > perceived {
            return false;
        }
        let zone_hearing = self.store.flag_of(pawn, classes::Pawn::bSameZoneHearing) || self.store.flag_of(pawn, classes::Pawn::bAdjacentZoneHearing);
        if zone_hearing && self.region_zone(pawn) == self.region_zone(other) {
            return true;
        }
        if self.store.flag_of(pawn, classes::Pawn::bAdjacentZoneHearing)
            && let (Some((_, _, own)), Some((_, _, heard))) = (self.region_of(pawn), self.region_of(other))
            && self.zones_connected(own, heard)
        {
            return true;
        }
        if !self.store.flag_of(pawn, classes::Pawn::bLOSHearing) {
            return false;
        }
        let eyes = Vector::new(at.x, at.y, at.z + self.store.float_of(pawn, classes::Pawn::BaseEyeHeight));
        let Some(from_eyes) = self.trace_bsp(eyes, noise, Vector::ZERO) else { return true };
        if self.store.flag_of(pawn, classes::Pawn::bMuffledHearing) && distance_squared * MUFFLED_DISTANCE < perceived {
            let from_noise = self.trace_bsp(noise, eyes, Vector::ZERO).map_or(from_eyes.location, |hit| hit.location);
            let wall = (from_eyes.location - from_noise).dot(from_eyes.location - from_noise);
            if distance_squared * MUFFLED_DISTANCE + wall * wall < perceived {
                return true;
            }
        }
        if !self.store.flag_of(pawn, classes::Pawn::bAroundCornerHearing) {
            return false;
        }
        let corners = self.sound_corners(at, self.store.vector(other, classes::Actor::Location), perceived * CORNER_REACH);
        corners.into_iter().any(|corner| self.trace_bsp(noise, corner, Vector::ZERO).is_none() && self.trace_bsp(eyes, corner, Vector::ZERO).is_none())
    }

    fn sound_corners(&self, listener: Vector, maker: Vector, reach: f32) -> Vec<Vector> {
        let mut corners: Vec<(i32, Vector)> = Vec::new();
        let first = self.level.and_then(|level| self.store.object_of(level, classes::LevelInfo::NavigationPointList));
        for nav in std::iter::successors(first, |&nav| self.store.object_of(nav, classes::NavigationPoint::nextNavigationPoint)).take(MAX_NAVIGATION_POINTS) {
            let spot = self.store.vector(nav, classes::Actor::Location);
            let (to_listener, to_maker) = ((spot - listener).dot(spot - listener), (spot - maker).dot(spot - maker));
            if self.store.flag_of(nav, classes::NavigationPoint::bPropagatesSound) && to_listener < reach && to_maker < reach {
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
        let pawn = self.store.object_of(controller, classes::Controller::Pawn);
        let target = self.store.object_of(controller, classes::PlayerController::ViewTarget).or(pawn).unwrap_or(controller);
        let mut view = self.store.vector(target, classes::Actor::Location);
        if Some(target) == pawn {
            view[2] += self.store.float_of(target, classes::Pawn::BaseEyeHeight);
        }
        let clear = |vm: &Self, from: Vector| vm.trace_world(from, view, Vector::ZERO).is_none();
        let location = self.store.vector(other, classes::Actor::Location);
        let offset = location - self.store.vector(target, classes::Actor::Location);
        let distance_squared = offset.dot(offset);
        let radius = self.store.float_of(other, classes::Actor::CollisionRadius);
        if self.store.object_of(controller, classes::Controller::Enemy) == Some(other) {
            let eyes = [location[0], location[1], location[2] + self.store.float_of(other, classes::Pawn::BaseEyeHeight)];
            if clear(self, location) || clear(self, eyes.into()) {
                let now = self.level.map_or(0.0, |level| self.store.float_of(level, classes::LevelInfo::TimeSeconds));
                self.store.set(controller, classes::Controller::LastSeenTime, Value::Float(now));
                self.set_vector(controller, classes::Controller::LastSeeingPos, self.store.vector(target, classes::Actor::Location));
                self.set_vector(controller, classes::Controller::LastSeenPos, location);
                self.store.set(controller, classes::Controller::bEnemyInfoValid, Value::Bool(true));
                return true;
            }
        } else {
            if clear(self, location) {
                return true;
            }
            let player = self.store.flag_of(controller, classes::Controller::bIsPlayer);
            if distance_squared > SIGHT_FAR_SQUARED || ((!player || !self.store.is_a(other, Kind::Pawn)) && distance_squared > SIGHT_NEAR_SQUARED) {
                return false;
            }
            let los_flag = self.store.flag_of(controller, classes::Controller::bLOSflag);
            if check == SightCheck::Full || !los_flag {
                let head = [location[0], location[1], location[2] + self.store.float_of(other, classes::Actor::CollisionHeight) * SIGHT_HEAD];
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
        const NM_STANDALONE: u8 = 0;
        const NM_CLIENT: u8 = 3;
        let net_mode = self.level.map_or(NM_STANDALONE, |level| self.store.byte_of(level, classes::LevelInfo::NetMode));
        if matches!(net_mode, NM_STANDALONE | NM_CLIENT) {
            let now = self.level.map_or(0.0, |level| self.store.float_of(level, classes::LevelInfo::TimeSeconds));
            return now - self.store.float_of(actor, classes::Actor::LastRenderTime) < SEEN_SECONDS;
        }
        let mut next = self.level.and_then(|level| self.store.object_of(level, classes::LevelInfo::ControllerList));
        for _ in 0..MAX_CONTROLLERS {
            let Some(controller) = next else { break };
            next = self.store.object_of(controller, classes::Controller::nextController);
            if self.store.is_a(controller, Kind::PlayerController) && self.player_sees(controller, actor) {
                return true;
            }
        }
        false
    }

    fn player_sees(&mut self, player: ObjectId, actor: ObjectId) -> bool {
        let viewer = self.store.object_of(player, classes::PlayerController::ViewTarget).unwrap_or_else(|| {
            let target = self.store.object_of(player, classes::Controller::Pawn).filter(|&pawn| !self.store.is_deleted(pawn)).unwrap_or(player);
            self.store.set(player, classes::PlayerController::ViewTarget, Value::Object(Some(target)));
            target
        });
        if viewer == actor {
            return true;
        }
        let offset = self.store.vector(actor, classes::Actor::Location) - self.store.vector(viewer, classes::Actor::Location);
        let facing = (!self.store.flag_of(player, classes::PlayerController::bBehindView)).then(|| self.store.rotator_of(player, classes::Actor::Rotation).vector());
        within_player_view(offset, self.store.float_of(actor, classes::Actor::CollisionRadius), facing)
            && self.line_of_sight_to(player, actor, SightCheck::Full)
    }

    pub(crate) fn line_of_sight_trigger_tick(&mut self, trigger: ObjectId) -> Result<(), Error> {
        if let Some(player) = self.player_seeing(trigger) {
            self.event(trigger, crate::states::Event::PlayerSeesMe, [Value::Object(Some(player))])?;
        }
        let now = self.level.map_or(0.0, |level| self.store.float_of(level, classes::LevelInfo::TimeSeconds));
        self.store.set(trigger, classes::LineOfSightTrigger::OldTickTime, Value::Float(now));
        Ok(())
    }

    fn player_seeing(&mut self, trigger: ObjectId) -> Option<ObjectId> {
        let seen = self.store.object_of(trigger, classes::LineOfSightTrigger::SeenActor).filter(|&seen| !self.store.is_deleted(seen))?;
        if !self.store.flag_of(trigger, classes::LineOfSightTrigger::bEnabled)
            || self.store.flag_of(trigger, classes::LineOfSightTrigger::bTriggered)
            || self.store.float_of(seen, classes::Actor::LastRenderTime) < self.store.float_of(trigger, classes::LineOfSightTrigger::OldTickTime)
        {
            return None;
        }
        let player = self.player()?;
        // Looking up the view target fills an empty ViewTarget with the pawn or the controller, as retail does.
        let viewer = self.store.object_of(player, classes::PlayerController::ViewTarget).unwrap_or_else(|| {
            let target = self.store.object_of(player, classes::Controller::Pawn).filter(|&pawn| !self.store.is_deleted(pawn)).unwrap_or(player);
            self.store.set(player, classes::PlayerController::ViewTarget, Value::Object(Some(target)));
            target
        });
        let eye = self.store.vector(viewer, classes::Actor::Location);
        let seen_at = self.store.vector(seen, classes::Actor::Location);
        let in_view = watched(
            self.store.vector(trigger, classes::Actor::Location),
            self.store.float_of(trigger, classes::LineOfSightTrigger::MaxViewDist),
            eye,
            self.store.rotator_of(player, classes::Actor::Rotation).vector(),
            seen_at,
            self.store.float_of(trigger, classes::LineOfSightTrigger::RequiredViewDir),
        );
        (in_view && self.trace_world(eye, seen_at, Vector::ZERO).is_none()).then_some(player)
    }

    fn sight_paused(&self) -> bool {
        self.level.is_some_and(|level| self.store.object_of(level, classes::LevelInfo::Pauser).is_some())
    }

    pub(crate) fn controller_sight(&mut self, controller: ObjectId, delta: f32) -> Result<(), Error> {
        if self.sight_paused() || self.store.flag_of(controller, classes::Actor::bStasis) {
            return Ok(());
        }
        if self.store.float_of(controller, classes::Controller::SightCounter) < 0.0 {
            let gain = if self.is_probing(controller, EProbe::EnemyNotVisible as u32)? {
                self.check_enemy_visible(controller)?;
                SIGHT_CHECK_SECONDS
            } else {
                SIGHT_IDLE_SECONDS
            };
            let counter = self.store.float_of(controller, classes::Controller::SightCounter) + gain;
            self.store.set(controller, classes::Controller::SightCounter, Value::Float(counter));
        }
        let counter = self.store.float_of(controller, classes::Controller::SightCounter) - delta;
        self.store.set(controller, classes::Controller::SightCounter, Value::Float(counter));
        if self.store.is_deleted(controller) {
            return Ok(());
        }
        if let Some(pawn) = self.store.object_of(controller, classes::Controller::Pawn).filter(|&p| !self.store.is_deleted(p))
            && !self.store.flag_of(pawn, classes::Actor::bHidden)
            && !self.store.flag_of(pawn, classes::Pawn::bAmbientCreature)
        {
            self.show_self(controller)?;
        }
        self.check_monitored_pawn(controller)
    }

    fn check_monitored_pawn(&mut self, controller: ObjectId) -> Result<(), Error> {
        let Some(monitored) = self.store.object_of(controller, classes::Controller::MonitoredPawn) else { return Ok(()) };
        let pawn = self.store.object_of(controller, classes::Controller::Pawn).filter(|&p| !self.store.is_deleted(p));
        let alert = match pawn {
            Some(pawn) if !self.store.is_deleted(monitored) && self.store.object_of(monitored, classes::Pawn::Controller).is_some() => {
                let reach = self.store.float_of(controller, classes::Controller::MonitorMaxDistSq);
                let start = self.store.vector(controller, classes::Controller::MonitorStartLoc);
                let (at, location) = (self.store.vector(pawn, classes::Actor::Location), self.store.vector(monitored, classes::Actor::Location));
                let velocity = self.store.vector(monitored, classes::Actor::Velocity);
                let apart = (location - at).dot(location - at);
                apart > reach
                    || (location - start).dot(location - start) > reach * MONITOR_NEAR
                    || (velocity.dot(velocity) > self.store.float_of(monitored, classes::Pawn::GroundSpeed) * MONITOR_SPEED && velocity.dot(start - at) > 0.0 && apart > reach * MONITOR_NEAR)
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
        let counter = self.store.float_of(controller, classes::Controller::SightCounter);
        let counter = if counter < 0.0 { counter + SIGHT_IDLE_SECONDS } else { counter };
        self.store.set(controller, classes::Controller::SightCounter, Value::Float(counter - seconds));
        let Some(pawn) = self.store.object_of(controller, classes::Controller::Pawn).filter(|&p| !self.store.is_deleted(p)) else { return Ok(()) };
        if !self.store.flag_of(pawn, classes::Actor::bHidden) {
            self.show_self(controller)?;
        }
        Ok(())
    }

    fn check_enemy_visible(&mut self, controller: ObjectId) -> Result<(), Error> {
        let Some(enemy) = self.store.object_of(controller, classes::Controller::Enemy) else { return Ok(()) };
        if !self.line_of_sight_to(controller, enemy, SightCheck::Full) {
            self.event(controller, crate::states::Event::EnemyNotVisible, Vec::new())?;
        }
        Ok(())
    }

    fn show_self(&mut self, controller: ObjectId) -> Result<(), Error> {
        let mut next = self.level.and_then(|level| self.store.object_of(level, classes::LevelInfo::ControllerList));
        for _ in 0..MAX_CONTROLLERS {
            let Some(other) = next else { break };
            let player = self.store.flag_of(controller, classes::Controller::bIsPlayer);
            if other != controller && (player || self.store.flag_of(other, classes::Controller::bIsPlayer)) && self.store.float_of(other, classes::Controller::SightCounter) < 0.0 {
                let (probe, event) = if player { (EProbe::SeePlayer, crate::states::Event::SeePlayer) } else { (EProbe::SeeMonster, crate::states::Event::SeeMonster) };
                if self.is_probing(other, probe as u32)?
                    && let Some(pawn) = self.store.object_of(controller, classes::Controller::Pawn)
                    && self.see_pawn(other, pawn, SightCheck::Periodic)
                {
                    self.event(other, event, [Value::Object(Some(pawn))])?;
                }
            }
            next = self.store.object_of(other, classes::Controller::nextController);
        }
        Ok(())
    }

    pub(crate) fn is_player(&self, pawn: ObjectId) -> bool {
        self.store.object_of(pawn, classes::Pawn::Controller).is_some_and(|controller| self.store.flag_of(controller, classes::Controller::bIsPlayer))
    }

    pub(crate) fn controllers(&self) -> Vec<ObjectId> {
        let (mut list, mut seen) = (Vec::new(), FxHashSet::default());
        let mut next = self.level.and_then(|level| self.store.object_of(level, classes::LevelInfo::ControllerList));
        while let Some(controller) = next {
            if !seen.insert(controller) {
                break;
            }
            list.push(controller);
            next = self.store.object_of(controller, classes::Controller::nextController);
        }
        list
    }

    pub(crate) fn any_controller(&self, test: impl FnMut(ObjectId) -> bool) -> bool {
        let first = self.level.and_then(|level| self.store.object_of(level, classes::LevelInfo::ControllerList));
        std::iter::successors(first, |&controller| self.store.object_of(controller, classes::Controller::nextController)).take(MAX_CONTROLLERS).any(test)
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
