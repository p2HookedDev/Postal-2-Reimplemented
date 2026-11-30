//! Injury reactions: every effect runs a retail script function, our code only picks when.

use p2_math::Vector;

use crate::enums::EPhysics;
use crate::natives::{object_arg, vec3};
use crate::{Error, Kind, LoaderRef, ObjectId, Prop, Value, Vm};

const FIRST_LEG_JOINT: usize = 4;
const STRONG_HIT: i32 = 18;
const LOW_HEALTH_SHARE: f32 = 0.4;
const BLEED_DAMAGE: i32 = 3;
const BLEED_TICKS: u8 = 5;
const BLEED_PERIOD: f32 = 1.0;
const SAME_FLOOR: f32 = 35.0;
const EST_ICE: u8 = 7;
const DEATH_CRAWL_AWAY: &str = "DoDeathCrawlAway";
const MODERN_INJURIES: &str = "ModernInjuries";
const BLOOD_MAKING_DAMAGE: &str = "BloodMakingDamage";

#[derive(Default)]
pub(crate) struct Injuries {
    bleeds: Vec<Bleed>,
    pub(crate) struck: Vec<ObjectId>,
}

struct Bleed {
    victim: ObjectId,
    instigator: Option<ObjectId>,
    momentum: Vector,
    left: u8,
    wait: f32,
}

impl Bleed {
    fn new(victim: ObjectId, instigator: Option<ObjectId>, momentum: Vector) -> Self {
        Self { victim, instigator, momentum, left: BLEED_TICKS, wait: BLEED_PERIOD }
    }

    fn due(&mut self, delta: f32) -> bool {
        if self.left == 0 {
            return false;
        }
        self.wait -= delta;
        if self.wait > 0.0 {
            return false;
        }
        self.wait += BLEED_PERIOD;
        self.left -= 1;
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wound {
    Arm,
    Leg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reaction {
    Disarm,
    Fall,
}

fn reaction(damage: i32, wound: impl FnOnce() -> Option<Wound>, armed: bool, may_fall: bool) -> Option<Reaction> {
    if damage < STRONG_HIT {
        return None;
    }
    match wound()? {
        Wound::Arm => armed.then_some(Reaction::Disarm),
        Wound::Leg => may_fall.then_some(Reaction::Fall),
    }
}

fn wounded_limb(hit: Vector, joints: &[Vector], reach: f32) -> Option<Wound> {
    let (index, distance) = joints.iter().map(|&joint| (joint - hit).size()).enumerate().min_by(|a, b| a.1.total_cmp(&b.1))?;
    (distance <= reach).then_some(if index < FIRST_LEG_JOINT { Wound::Arm } else { Wound::Leg })
}

fn low_health(health: f32, health_max: f32) -> bool {
    health > 0.0 && health <= LOW_HEALTH_SHARE * health_max
}

fn stands_in(feet: Vector, puddle: Vector, radius: f32) -> bool {
    let (dx, dy) = (feet[0] - puddle[0], feet[1] - puddle[1]);
    dx * dx + dy * dy < radius * radius && (feet[2] - puddle[2]).abs() <= SAME_FLOOR
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn injury_after_hit(&mut self, victim: ObjectId, args: &[Value]) -> Result<(), Error> {
        if self.store.is_deleted(victim) || !self.store.is_a(victim, Kind::Pawn) || self.store.int_of(victim, Prop::Health) <= 0 {
            return Ok(());
        }
        let Some(controller) = self.store.object_of(victim, Prop::Controller).filter(|&c| self.store.is_a(c, Kind::PersonController)) else { return Ok(()) };
        let can_fall = self.store.physics_of(victim) == Some(EPhysics::Walking)
            && !self.store.flag_of(victim, Prop::bWantsToDeathCrawl)
            && !self.store.flag_of(victim, Prop::bIsDeathCrawling);
        if can_fall && self.store.flag_of(victim, "bMissingLegParts") {
            return self.event(controller, DEATH_CRAWL_AWAY, [Value::Bool(true)]);
        }
        if self.store.flag_of(victim, "bNoDismemberment") || self.store.flag_of(victim, "bPersistent") || !self.modern_setting(MODERN_INJURIES) {
            return Ok(());
        }
        let damage = args.first().map_or(0, crate::interp::int);
        let low = low_health(self.store.float_of(victim, Prop::Health), self.store.float_of(victim, "HealthMax"));
        let (at, reach) = (vec3(args.get(2)), self.store.float_of(victim, Prop::CollisionRadius));
        let armed = self.store.flag_of(victim, "bHasViolentWeapon");
        let wound = || {
            let joints = self.sever_joints(victim);
            wounded_limb(at, &joints, reach)
        };
        match reaction(damage, wound, armed, can_fall && low) {
            Some(Reaction::Disarm) => self.event(controller, "ThrowWeapon", Vec::new())?,
            Some(Reaction::Fall) => self.event(controller, DEATH_CRAWL_AWAY, [Value::Bool(true)])?,
            None => {}
        }
        if low && !self.injuries.bleeds.iter().any(|bleed| bleed.victim == victim) && self.bleeding_hit(victim, args.get(4))? {
            self.injuries.bleeds.push(Bleed::new(victim, object_arg(args, 1), vec3(args.get(3))));
        }
        Ok(())
    }

    fn sever_joints(&mut self, pawn: ObjectId) -> Vec<Vector> {
        let Some(Value::Array(bones)) = self.store.get(pawn, "SeverBone") else { return Vec::new() };
        bones
            .iter()
            .map(|bone| match *bone {
                Value::Name(name) => match self.get_bone_coords(pawn, name) {
                    Value::Struct(axes) => vec3(axes.first()),
                    _ => Vector::ZERO,
                },
                _ => Vector::ZERO,
            })
            .collect()
    }

    fn bleeding_hit(&mut self, victim: ObjectId, damage_type: Option<&Value>) -> Result<bool, Error> {
        let Some(&Value::Object(Some(damage_class))) = damage_type else { return Ok(false) };
        if self.store.flag_of(victim, "bIsAutomaton") || !self.class_of_object(damage_class)?.is_some_and(|class| self.class_is_a(class, BLOOD_MAKING_DAMAGE)) {
            return Ok(false);
        }
        self.blood_mode()
    }

    pub(crate) fn injuries_tick(&mut self, delta: f32) -> Result<(), Error> {
        if self.injuries.bleeds.is_empty() {
            return Ok(());
        }
        let store = &self.store;
        self.injuries.bleeds.retain(|bleed| !store.is_deleted(bleed.victim) && store.int_of(bleed.victim, Prop::Health) > 0);
        let due: Vec<(ObjectId, Option<ObjectId>, Vector)> =
            self.injuries.bleeds.iter_mut().filter_map(|bleed| bleed.due(delta).then_some((bleed.victim, bleed.instigator, bleed.momentum))).collect();
        if !due.is_empty() {
            let Ok(bleeding) = self.find_class("BaseFX", BLOOD_MAKING_DAMAGE) else {
                self.injuries.bleeds.clear();
                return Ok(());
            };
            let damage_type = Value::Object(Some(self.class_object(bleeding)));
            for (victim, instigator, momentum) in due {
                if self.store.is_deleted(victim) {
                    continue;
                }
                let instigator = instigator.filter(|&by| !self.store.is_deleted(by));
                let at = self.store.vector(victim, Prop::Location);
                let args = [Value::Int(BLEED_DAMAGE), Value::Object(instigator), Value::Vector(at), Value::Vector(Vector::ZERO), damage_type.clone()];
                self.event(victim, crate::states::Event::TakeDamage, args)?;
                if !self.store.is_deleted(victim) {
                    self.event(victim, "DripBloodOnGround", [Value::Vector(momentum)])?;
                }
            }
        }
        self.injuries.bleeds.retain(|bleed| bleed.left > 0);
        Ok(())
    }

    pub(crate) fn ground_grip(&mut self, pawn: ObjectId, surface: &Value) -> Result<(), Error> {
        if crate::interp::int(surface) == i32::from(EST_ICE) || !self.is_player(pawn) || !self.modern_setting(MODERN_INJURIES) || !self.in_fresh_blood(pawn) {
            return Ok(());
        }
        self.event(pawn, "SetGroundSpeedOn", [Value::Byte(EST_ICE)])
    }

    fn in_fresh_blood(&self, pawn: ObjectId) -> bool {
        let feet = self.store.vector(pawn, Prop::Location) - Vector::new(0.0, 0.0, self.store.float_of(pawn, Prop::CollisionHeight));
        self.actors().filter(|&actor| self.store.is_a(actor, Kind::FluidPuddle) && self.store.is_a(actor, Kind::BloodPuddle)).any(|puddle| {
            !self.store.is_deleted(puddle)
                && !self.store.flag_of(puddle, "bStoppedOnce")
                && stands_in(feet, self.store.vector(puddle, Prop::Location), self.store.float_of(puddle, "UseColRadius"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_joint_within_reach_names_the_limb() {
        let joints = [
            Vector::new(0.0, -15.0, 50.0),
            Vector::new(5.0, -18.0, 30.0),
            Vector::new(0.0, 15.0, 50.0),
            Vector::new(5.0, 18.0, 30.0),
            Vector::new(0.0, -8.0, 0.0),
            Vector::new(2.0, -8.0, -35.0),
            Vector::new(0.0, 8.0, 0.0),
            Vector::new(2.0, 8.0, -35.0),
        ];
        assert_eq!(wounded_limb(Vector::new(0.0, 28.0, 32.0), &joints, 28.0), Some(Wound::Arm));
        assert_eq!(wounded_limb(Vector::new(0.0, -28.0, -30.0), &joints, 28.0), Some(Wound::Leg));
        assert_eq!(wounded_limb(Vector::new(28.0, 0.0, 70.0), &joints, 28.0), None);
        assert_eq!(wounded_limb(Vector::new(0.0, 28.0, 32.0), &[], 28.0), None);
    }

    #[test]
    fn low_health_is_retails_crawl_share() {
        assert!(low_health(40.0, 100.0) && low_health(1.0, 100.0));
        assert!(!low_health(41.0, 100.0) && !low_health(0.0, 100.0));
    }

    #[test]
    fn a_pistol_bullet_near_a_limb_disarms_or_fells() {
        let (arm, leg) = (|| Some(Wound::Arm), || Some(Wound::Leg));
        let (armed, may_fall) = (true, true);
        assert_eq!(reaction(18, arm, armed, !may_fall), Some(Reaction::Disarm));
        assert_eq!(reaction(25, leg, !armed, may_fall), Some(Reaction::Fall));
        assert_eq!(reaction(11, arm, armed, may_fall), None, "a shotgun pellet");
        assert_eq!(reaction(18, arm, !armed, may_fall), None, "unarmed");
        assert_eq!(reaction(18, leg, armed, !may_fall), None, "healthy or already down");
        assert_eq!(reaction(18, || None, armed, may_fall), None);
        assert_eq!(reaction(8, || -> Option<Wound> { unreachable!("joints read for a weak hit") }, armed, may_fall), None);
    }

    #[test]
    fn a_bleed_ticks_once_a_period_then_stops() {
        let mut bleed = Bleed::new(ObjectId(1), None, Vector::ZERO);
        let ticks = (0..40).filter(|_| bleed.due(0.25)).count();
        assert_eq!(ticks, usize::from(BLEED_TICKS));
        let mut slow = Bleed::new(ObjectId(1), None, Vector::ZERO);
        assert!(!slow.due(0.5) && slow.due(0.5) && !slow.due(0.75) && slow.due(0.25));
    }

    #[test]
    fn standing_in_a_puddle_needs_its_radius_and_floor() {
        let puddle = Vector::new(0.0, 0.0, 0.0);
        assert!(stands_in(Vector::new(20.0, 0.0, 2.0), puddle, 30.0));
        assert!(!stands_in(Vector::new(31.0, 0.0, 2.0), puddle, 30.0));
        assert!(!stands_in(Vector::new(0.0, 0.0, 60.0), puddle, 30.0));
    }
}
