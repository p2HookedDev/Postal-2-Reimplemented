//! Severed limbs are Karma bodies by our choice; retail uses `PHYS_Projectile`. Scripts settle them.

use std::collections::BTreeMap;

use p2_physics::{BodyId, BodyParams, Bounce, Shape};

use p2_math::{Rotator, Vector, quat_to_rotator, radians, rotator_to_quat};
use crate::enums::{EDrawType, EPhysics};
use crate::profiling::Work;
use crate::actors::cylinders_meet;
use crate::{Error, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const MASS: f32 = 0.15;
const FRICTION: f32 = 0.7;
const RESTITUTION: f32 = 0.3;
const LINEAR_DAMPING: f32 = 0.1;
const ANGULAR_DAMPING: f32 = 0.3;
const SCRIPT_WROTE: f32 = 5.0;
const STRAY: f32 = 100.0;
const IMPACT: f32 = 120.0;
const HEARD: f32 = 200.0;
const HARD_HIT: f32 = 150.0;
const SPLAT: f32 = 700.0;
const SPLAT_TICKS: u64 = 12;
const ASLEEP_TOLD: u8 = 8;
const MODERN_GORE: &str = "ModernGore";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeveredLimb {
    pub actor: ObjectId,
    pub at: Vector,
    pub velocity: Vector,
    pub launch: Option<(Vector, Rotator)>,
    pub impacted: bool,
}

#[derive(Default)]
pub(crate) struct Limbs {
    live: BTreeMap<ObjectId, Limb>,
    tick: u64,
    step: f32,
}

struct Limb {
    id: BodyId,
    mesh: ObjectId,
    wrote: Vector,
    before: Vector,
    at: Vector,
    splat_tick: u64,
    launch: (u64, Vector, Rotator),
    impact_tick: Option<u64>,
    told_asleep: u8,
    bumping: Vec<ObjectId>,
    marked: bool,
}

impl Limbs {
    pub(crate) fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    pub(crate) fn bodies(&self) -> impl Iterator<Item = (ObjectId, BodyId)> + '_ {
        self.live.iter().map(|(&actor, limb)| (actor, limb.id))
    }

    pub(crate) fn drives(&self, actor: ObjectId) -> bool {
        self.live.contains_key(&actor)
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn severed_limbs(&self) -> impl Iterator<Item = SeveredLimb> + '_ {
        let limb = self.script.lookups.class_names.limb;
        let tick = self.karma.limbs.tick;
        self.karma.limbs.live.iter().filter_map(move |(&actor, body)| {
            if self.store.is_deleted(actor) || !self.store.is_a(actor, limb) {
                return None;
            }
            let (born, location, rotation) = body.launch;
            Some(SeveredLimb {
                actor,
                at: self.store.vector(actor, classes::Actor::Location),
                velocity: self.store.vector(actor, classes::Actor::Velocity),
                launch: (born == tick).then_some((location, rotation)),
                impacted: body.impact_tick == Some(tick),
            })
        })
    }

    pub(crate) fn limbs_before_step(&mut self, mut flying: Vec<ObjectId>, delta: f32) -> Vec<(String, Error)> {
        let mut errors = Vec::new();
        self.karma.limbs.tick += 1;
        self.karma.limbs.step = delta;
        self.age_young_boltons(delta);
        let gone: Vec<ObjectId> =
            self.karma.limbs.live.keys().copied().filter(|&a| self.store.is_deleted(a) || self.store.read_or(a, classes::Actor::bHidden, false)).collect();
        for actor in gone {
            self.remove_limb(actor);
        }
        let resting: Vec<(ObjectId, BodyId)> =
            self.karma.limbs.live.iter().filter(|&(&a, _)| self.store.physics_of(a) == Some(EPhysics::None)).map(|(&a, limb)| (a, limb.id)).collect();
        let knocked: Vec<ObjectId> = match self.karma.world.as_mut() {
            Some(world) => resting.into_iter().filter(|&(_, id)| !world.is_sleeping(id)).map(|(a, _)| a).collect(),
            None => Vec::new(),
        };
        for actor in knocked {
            match self.set_physics(actor, EPhysics::Projectile, None) {
                Ok(()) => flying.push(actor),
                Err(e) => errors.push((self.store.object(actor).path.clone(), e)),
            }
        }
        let (limb, bolton_part) = (self.script.lookups.class_names.limb, self.script.lookups.class_names.bolton_part);
        for actor in flying {
            if self.store.read_or(actor, classes::Actor::bHidden, false) || !(self.store.is_a(actor, limb) || self.store.is_a(actor, bolton_part)) {
                continue;
            }
            self.count(Work::LimbFlying);
            let mesh = (self.draw_type_of(actor) == Some(EDrawType::StaticMesh)).then(|| self.store.read_or(actor, classes::Actor::StaticMesh, None)).flatten();
            match (mesh, self.karma.limbs.live.get(&actor).map(|limb| limb.mesh)) {
                (Some(mesh), Some(had)) if mesh == had => self.limb_motion(actor),
                (Some(mesh), had) => {
                    if had.is_some() {
                        self.remove_limb(actor);
                    }
                    self.add_limb(actor, mesh);
                }
                (None, _) => self.remove_limb(actor),
            }
            if !self.karma.limbs.drives(actor) {
                self.count(Work::LimbNoBody);
            }
        }
        errors
    }

    pub(crate) fn limbs_after_step(&mut self) -> Vec<(String, Error)> {
        let driven: Vec<(ObjectId, BodyId)> = self
            .karma
            .limbs
            .live
            .iter()
            .filter(|&(&a, _)| !self.store.is_deleted(a) && self.store.physics_of(a) == Some(EPhysics::Projectile))
            .map(|(&a, limb)| (a, limb.id))
            .collect();
        if driven.is_empty() {
            return Vec::new();
        }
        let Some(world) = self.karma.world.as_mut() else { return Vec::new() };
        let gravity = world.gravity();
        let moved: Vec<_> = driven
            .into_iter()
            .filter_map(|(a, id)| {
                let (location, quat) = world.pose(id)?;
                Some((a, location, quat_to_rotator(quat), world.velocity(id)?, world.is_sleeping(id)))
            })
            .collect();
        let places: Vec<(ObjectId, Vector, Rotator)> = moved.iter().filter(|&&(.., asleep)| !asleep).map(|&(actor, location, rotation, ..)| (actor, location, rotation)).collect();
        self.prepare_bounds(&places);
        let mut errors = Vec::new();
        for (actor, location, rotation, after, asleep) in moved {
            if let Err(e) = self.limb_moved(actor, location, rotation, after, asleep, gravity) {
                errors.push((self.store.object(actor).path.clone(), e));
            }
        }
        errors
    }

    fn limb_moved(&mut self, actor: ObjectId, location: Vector, rotation: Rotator, after: Vector, asleep: bool, gravity: Vector) -> Result<(), Error> {
        if let Some(limb) = self.karma.limbs.live.get(&actor) {
            let (velocity, at) = (self.store.vector(actor, classes::Actor::Velocity), self.store.vector(actor, classes::Actor::Location));
            if (velocity - limb.wrote).size() > SCRIPT_WROTE || (at - limb.at).size() > STRAY {
                return Ok(());
            }
        }
        if let Some(limb) = self.karma.limbs.live.get_mut(&actor) {
            limb.told_asleep = if asleep { limb.told_asleep.saturating_add(1) } else { 0 };
            if limb.told_asleep > ASLEEP_TOLD {
                return Ok(());
            }
        }
        if (location - self.store.vector(actor, classes::Actor::Location)).size() > 0.1 {
            self.count(Work::LimbMoved);
        }
        self.store.set(actor, classes::Actor::bCollideWorld, Value::Bool(false));
        self.store.set_vector(actor, classes::Actor::Location, location);
        self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
        self.relocate(actor);
        let Some(limb) = self.karma.limbs.live.get_mut(&actor) else { return Ok(()) };
        limb.at = location;
        let before = limb.before;
        self.update_touching(actor)?;
        if self.store.is_deleted(actor) {
            return Ok(());
        }
        self.limb_bumps(actor)?;
        if self.store.is_deleted(actor) {
            return Ok(());
        }
        let step = self.karma.limbs.step;
        let jolt = after - before - gravity * step;
        let jolt_speed = jolt.size();
        let mut wrote = after;
        if asleep || jolt_speed > IMPACT {
            let normal = if asleep || jolt_speed <= 0.0 { Vector::new(0.0, 0.0, 1.0) } else { jolt.map(|c| c / jolt_speed) };
            let tick = self.karma.limbs.tick;
            let splat = self.karma.limbs.live.get_mut(&actor).is_some_and(|limb| {
                if !asleep && jolt_speed > HARD_HIT {
                    limb.impact_tick = Some(tick);
                }
                let splat = !asleep && jolt_speed > HARD_HIT && tick - limb.splat_tick > SPLAT_TICKS;
                if splat {
                    limb.splat_tick = tick;
                }
                splat
            });
            let heard = if splat { SPLAT } else { HEARD };
            let speed = before.size();
            let incoming = if asleep {
                Vector::ZERO
            } else if speed < heard && speed > 1.0 {
                before.map(|c| c * heard / speed)
            } else if speed < heard {
                normal.map(|c| -c * heard)
            } else {
                before
            };
            self.count(Work::LimbImpact);
            self.store.set_vector(actor, classes::Actor::Velocity, incoming);
            self.event(actor, crate::states::Event::HitWall, [Value::Vector(normal), Value::Object(None)])?;
            if self.store.is_deleted(actor) {
                return Ok(());
            }
            if self.store.physics_of(actor) == Some(EPhysics::None) {
                self.count(Work::LimbSettled);
                self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
                wrote = [0.0; 3].into();
                self.mark_settled_limb(actor)?;
                if self.store.is_deleted(actor) {
                    return Ok(());
                }
            }
        }
        self.store.set_vector(actor, classes::Actor::Velocity, wrote);
        if let Some(limb) = self.karma.limbs.live.get_mut(&actor) {
            limb.wrote = wrote;
        }
        Ok(())
    }

    fn limb_bumps(&mut self, actor: ObjectId) -> Result<(), Error> {
        if !self.store.is_a(actor, self.script.lookups.class_names.limb) {
            return Ok(());
        }
        let at = self.store.vector(actor, classes::Actor::Location);
        let (radius, height) = self.store.collision_size(actor);
        let owner = self.store.read_or(actor, classes::Actor::Owner, None);
        let nearby = self.colliders_near([at[0], at[1]], [at[0], at[1]], radius);
        let meeting: Vec<ObjectId> = nearby
            .iter()
            .map(|e| e.actor)
            .filter(|&other| {
                let (r, h) = self.store.collision_size(other);
                other != actor
                    && Some(other) != owner
                    && !self.store.is_deleted(other)
                    && self.store.is_a(other, Kind::Pawn)
                    && cylinders_meet(at, self.store.vector(other, classes::Actor::Location), radius + r, height + h)
            })
            .collect();
        self.give_entries(nearby);
        let Some(limb) = self.karma.limbs.live.get_mut(&actor) else { return Ok(()) };
        let before = std::mem::replace(&mut limb.bumping, meeting);
        let new: Vec<ObjectId> = limb.bumping.iter().copied().filter(|other| !before.contains(other)).collect();
        if new.is_empty() {
            return Ok(());
        }
        let extra_gore = self.modern_setting(MODERN_GORE);
        for other in new {
            let blocked = self.is_blocked_by(actor, other);
            if !blocked && !(extra_gore && self.store.read_or(other, classes::Pawn::Health, 0) > 0) {
                continue;
            }
            if blocked {
                self.notify_bump(other, actor)?;
            }
            if self.store.is_deleted(actor) {
                break;
            }
            self.notify_bump(actor, other)?;
            if self.store.is_deleted(actor) {
                break;
            }
        }
        Ok(())
    }

    fn mark_settled_limb(&mut self, actor: ObjectId) -> Result<(), Error> {
        let first = self.karma.limbs.live.get_mut(&actor).is_some_and(|limb| !std::mem::replace(&mut limb.marked, true));
        if !first || !self.store.is_a(actor, self.script.lookups.class_names.limb) || !self.modern_setting(MODERN_GORE) {
            return Ok(());
        }
        let Ok(marker) = self.find_class("Postal2Game", "DeadHeadMarker") else { return Ok(()) };
        let at = self.store.vector(actor, classes::Actor::Location);
        self.spawn_actor(marker, Some(actor), None, [Some(Value::Vector(at)), None]).map(drop)
    }

    fn add_limb(&mut self, actor: ObjectId, mesh: ObjectId) {
        let Some(shape) = self.karma_mesh(mesh) else { return };
        let placement = self.drawn_placement(actor);
        let hull: Vec<[f32; 3]> = shape.points.iter().map(|p| [0, 1, 2].map(|i| (p[i] - placement.pre_pivot[i]) * placement.scale[i])).collect();
        let bolton_size = self.store.is_a(actor, self.script.lookups.class_names.bolton_part).then(|| crate::bolton::hull_size(&hull));
        let location = placement.location;
        let body = BodyParams {
            shapes: vec![Shape::Hull(hull)],
            location,
            rotation: rotator_to_quat(placement.rotation),
            mass: MASS,
            linear_damping: LINEAR_DAMPING,
            angular_damping: ANGULAR_DAMPING,
            friction: FRICTION,
            restitution: RESTITUTION,
            bounce: Bounce::Own,
            asleep: false,
            stay_upright: false,
            allow_yaw: false,
            inertia: p2_physics::Inertia::Shape,
            com_offset: Vector::ZERO,
        };
        self.karma_world();
        let Some(world) = self.karma.world.as_mut() else { return };
        let id = world.add_body(&body);
        self.count(Work::LimbMade);
        self.karma.actors.insert(id, actor);
        let launch = (self.karma.limbs.tick, location, placement.rotation);
        self.karma.limbs.live.insert(
            actor,
            Limb { id, mesh, wrote: [0.0; 3].into(), before: [0.0; 3].into(), at: location, splat_tick: 0, launch, impact_tick: None, told_asleep: 0, bumping: Vec::new(), marked: false },
        );
        self.take_limb_motion(actor);
        if let Some(size) = bolton_size {
            self.bolton_adopted(actor, id, size);
        }
    }

    fn limb_motion(&mut self, actor: ObjectId) {
        let Some(limb) = self.karma.limbs.live.get_mut(&actor) else { return };
        let (id, wrote, at) = (limb.id, limb.wrote, limb.at);
        limb.before = wrote;
        let velocity = self.store.vector(actor, classes::Actor::Velocity);
        if (velocity - wrote).size() > SCRIPT_WROTE {
            self.count(Work::LimbThrown);
            self.take_limb_motion(actor);
        }
        let location = self.store.vector(actor, classes::Actor::Location);
        if (location - at).size() > STRAY {
            let quat = rotator_to_quat(self.store.rotator_of(actor, classes::Actor::Rotation));
            if let Some(world) = &mut self.karma.world {
                world.set_pose(id, location, quat);
            }
            if let Some(limb) = self.karma.limbs.live.get_mut(&actor) {
                limb.at = location;
            }
        }
    }

    fn take_limb_motion(&mut self, actor: ObjectId) {
        let velocity = self.store.vector(actor, classes::Actor::Velocity);
        let Rotator { pitch, yaw, roll } = self.store.rotator_of(actor, classes::Actor::RotationRate);
        self.store.set(actor, classes::Actor::RotationRate, Value::Rotator([0; 3].into()));
        let spin = [roll, pitch, yaw].map(radians);
        let Some(limb) = self.karma.limbs.live.get_mut(&actor) else { return };
        (limb.wrote, limb.before) = (velocity, velocity);
        let id = limb.id;
        if let Some(world) = &mut self.karma.world {
            world.set_velocity(id, velocity);
            world.set_spin(id, spin.into());
        }
    }

    fn remove_limb(&mut self, actor: ObjectId) {
        let Some(limb) = self.karma.limbs.live.remove(&actor) else { return };
        self.karma.actors.remove(&limb.id);
        if let Some(world) = &mut self.karma.world {
            world.remove_body(limb.id);
        }
    }
}
