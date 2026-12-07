use p2_physics::{Hit, Throw};
use crate::native_id::group;
use crate::karma::IMPULSE_SCALE;
use crate::natives::{float_arg, object_arg};
use crate::{Error, LoaderRef, NameId, ObjectId, Value, Vm, Prop};
use super::{AIR_THROW, Corpse, HIT_TICKS, MELEE_THROW, SHOT_THROW, SeenHit};
use crate::classes;

const MOST_KEPT_HITS: usize = 256;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn ragdoll_native(&mut self, native: group::Karma, this: ObjectId, args: &[Value]) -> Option<Result<Option<Value>, Error>> {
        let live = self.karma.ragdolls.live.contains_key(&this);
        match native {
            group::Karma::KSetSkelVel => {
                if !live {
                    self.ragdoll_refused("KSetSkelVelocity", this);
                    return Some(Ok(None));
                }
                let velocity = crate::natives::vec3(args.first());
                if let (Some(world), Some(ragdoll)) = (self.karma.world.as_mut(), self.karma.ragdolls.live.get(&this)) {
                    world.set_ragdoll_velocity(&ragdoll.all, velocity);
                }
                Some(Ok(None))
            }
            group::Karma::KFreezeRagdoll => {
                if !live {
                    self.ragdoll_refused("KFreezeRagdoll", this);
                    return Some(Ok(None));
                }
                let bounds = self.ragdoll_box(this);
                self.end_ragdoll(this, Corpse::Kept);
                self.karma.ragdolls.frozen.insert(this, bounds);
                self.relocate(this);
                Some(Ok(None))
            }
            group::Karma::KWake if live => {
                if let (Some(world), Some(ragdoll)) = (self.karma.world.as_mut(), self.karma.ragdolls.live.get(&this)) {
                    world.wake_ragdoll(&ragdoll.all);
                }
                Some(Ok(None))
            }
            group::Karma::KSetFriction if live => {
                let friction = float_arg(args, 0);
                if let (Some(world), Some(ragdoll)) = (self.karma.world.as_mut(), self.karma.ragdolls.live.get(&this)) {
                    for &id in ragdoll.all.iter() {
                        world.set_friction(id, friction);
                    }
                }
                None
            }
            group::Karma::KDisableKarma if live => {
                if let (Some(world), Some(ragdoll)) = (self.karma.world.as_mut(), self.karma.ragdolls.live.get(&this)) {
                    world.disable_ragdoll(&ragdoll.all);
                }
                Some(Ok(None))
            }
            group::Karma::KAddImpulse if live => {
                let impulse = crate::natives::vec3(args.first()).map(|c| c * IMPULSE_SCALE);
                let at = crate::natives::vec3(args.get(1));
                let named = match args.get(2) {
                    Some(&Value::Name(name)) if name != NameId::NONE => {
                        let bone = self.store.name(name);
                        Some(self.karma.ragdolls.live.get(&this).and_then(|ragdoll| ragdoll.mesh.names.iter().position(|n| n.eq_ignore_ascii_case(bone))))
                    }
                    _ => None,
                };
                let seen = self.take_hit(this);
                let (Some(world), Some(ragdoll)) = (self.karma.world.as_mut(), self.karma.ragdolls.live.get_mut(&this)) else { return Some(Ok(None)) };
                let last_hit = ragdoll.last_hit.take();
                let target = match named {
                    Some(index) => index.and_then(|i| ragdoll.bodies.get(i).copied().flatten()).or_else(|| ragdoll.parts.nearest_body(at)),
                    None => last_hit.filter(|id| ragdoll.all.contains(id)).or_else(|| ragdoll.bodies.iter().flatten().next().copied()),
                };
                if let Some(id) = target {
                    match seen {
                        Some(hit) => world.ragdoll_hit(&ragdoll.all, &Hit { impulse, body: Some(id), ..hit }),
                        None => world.ragdoll_impulse(&ragdoll.all, impulse, Some(id)),
                    }
                }
                Some(Ok(None))
            }
            _ => None,
        }
    }

    fn ragdoll_refused(&mut self, native: &str, actor: ObjectId) {
        let why = if self.skeletal_mesh(actor).is_some() { "Ragdoll not initialised." } else { "No skeletal mesh." };
        self.diagnostics.log.push(format!("(Karma:) {native}: {why}"));
    }

    pub(crate) fn hit_seen(&mut self, victim: ObjectId, args: &[Value]) {
        let damage = float_arg(args, 0);
        let instigator = object_arg(args, 1);
        let (at, momentum) = (crate::natives::vec3(args.get(2)), crate::natives::vec3(args.get(3)));
        let repeat = self.actor_fx.person_hits.iter().any(|hit| hit.person == victim && hit.at == at);
        if !repeat && self.store.is_a(victim, crate::Kind::Pawn) && self.actor_fx.person_hits.len() < MOST_KEPT_HITS {
            let alive = self.store.read_or(victim, classes::Pawn::Health, 0) > 0;
            self.actor_fx.person_hits.push(crate::PersonHit { person: victim, at, momentum, damage, alive, headshot: false });
        }
        let length = momentum.size();
        let throw = object_arg(args, 4).filter(|_| length > 0.0).and_then(|class| self.throw_of(class, instigator));
        let dir = if length > 0.0 { momentum.map(|c| c / length) } else { [0.0; 3].into() };
        let hit = Hit { impulse: [0.0; 3].into(), body: None, damage, throw, at, dir };
        let ragdolls = &mut self.karma.ragdolls;
        let tick = ragdolls.tick;
        ragdolls.hits.retain(|h| tick - h.tick <= HIT_TICKS);
        ragdolls.hits.push(SeenHit { actor: victim, tick, hit });
    }

    pub(crate) fn headshot_seen(&mut self, victim: ObjectId, at: p2_math::Vector) {
        if let Some(hit) = self.actor_fx.person_hits.iter_mut().find(|hit| hit.person == victim && hit.at == at) {
            hit.headshot = true;
        }
    }

    fn take_hit(&mut self, actor: ObjectId) -> Option<Hit> {
        let ragdolls = &mut self.karma.ragdolls;
        let tick = ragdolls.tick;
        let index = ragdolls.hits.iter().rposition(|h| h.actor == actor && tick - h.tick <= HIT_TICKS)?;
        Some(ragdolls.hits.remove(index).hit)
    }

    fn throw_of(&mut self, damage_type: ObjectId, instigator: Option<ObjectId>) -> Option<Throw> {
        let class = self.class_of_object(damage_type).ok().flatten()?;
        if self.store.default_flag(class, Prop::bAllowZThrow) {
            return Some(AIR_THROW);
        }
        let by = instigator?;
        let melee_weapon = self.store.read_or(by, classes::Pawn::Weapon, None).is_some_and(|weapon| self.store.read_or(weapon, classes::Weapon::bMeleeWeapon, false));
        Some(if self.store.default_flag(class, Prop::bMeleeDamage) || melee_weapon { MELEE_THROW } else { SHOT_THROW })
    }

    pub(crate) fn ragdoll_leftover_hits(&mut self) {
        let ragdolls = &mut self.karma.ragdolls;
        let tick = ragdolls.tick;
        ragdolls.tick += 1;
        let hits = std::mem::take(&mut ragdolls.hits);
        for seen in hits {
            match ragdolls.live.get(&seen.actor) {
                Some(ragdoll) if seen.hit.throw.is_some() => {
                    if let Some(world) = self.karma.world.as_mut() {
                        world.ragdoll_hit(&ragdoll.all, &seen.hit);
                    }
                }
                None if tick - seen.tick < HIT_TICKS => ragdolls.hits.push(seen),
                _ => {}
            }
        }
    }
}
