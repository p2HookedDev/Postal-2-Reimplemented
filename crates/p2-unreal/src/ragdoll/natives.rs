use p2_physics::BodyId;
use crate::native_id::group;
use crate::karma::IMPULSE_SCALE;
use crate::natives::float_arg;
use crate::{Error, LoaderRef, NameId, ObjectId, Value, Vm};
use super::Corpse;
use crate::classes;

const MOST_KEPT_HITS: usize = 256;

fn impulse_target(names: &[String], bodies: &[Option<BodyId>], cut: &[bool], last: &mut Option<(BodyId, p2_math::Vector)>, named: Option<&str>, nearest: impl FnOnce() -> Option<BodyId>) -> Option<BodyId> {
    let traced = last.take().map(|(id, _)| id);
    let Some(bone) = named else { return traced.or_else(|| bodies.iter().flatten().next().copied()) };
    let i = names.iter().position(|n| n.eq_ignore_ascii_case(bone))?;
    // The script still targets the pelvis after a cut. Retail keeps that body, we remove it.
    if cut.get(i) == Some(&true) {
        traced.or_else(nearest)
    } else {
        bodies.get(i).copied().flatten()
    }
}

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
                    let traced_followup = ragdoll.fresh && ragdoll.last_hit.is_some();
                    world.set_ragdoll_velocity(&ragdoll.all, velocity, traced_followup);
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
            group::Karma::KDisableKarma if live => {
                if let (Some(world), Some(ragdoll)) = (self.karma.world.as_mut(), self.karma.ragdolls.live.get(&this)) {
                    world.disable_ragdoll(&ragdoll.all);
                }
                Some(Ok(None))
            }
            group::Karma::KAddImpulse if live => {
                let impulse = crate::natives::vec3(args.first()).map(|c| c * IMPULSE_SCALE);
                let named = match args.get(2) {
                    Some(&Value::Name(name)) if name != NameId::NONE => Some(self.store.name(name)),
                    _ => None,
                };
                let (Some(world), Some(ragdoll)) = (self.karma.world.as_mut(), self.karma.ragdolls.live.get_mut(&this)) else { return Some(Ok(None)) };
                let at = crate::natives::vec3(args.get(1));
                // A stale trace must not turn a later radial or scripted impulse into a twist.
                let contact = ragdoll.last_hit.map(|(_, point)| point).filter(|&point| (point - at).size_squared() <= 1.0);
                let nearest = || {
                    ragdoll.all.iter().copied().filter_map(|id| {
                        Some((id, (world.center_of_mass(id)? - at).size_squared()))
                    }).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(id, _)| id)
                };
                let target = impulse_target(&ragdoll.mesh.names, &ragdoll.bodies, &ragdoll.scales.cut, &mut ragdoll.last_hit, named, nearest);
                #[cfg(debug_assertions)]
                if self.karma.ragdolls.logged_impulses < 32 {
                    self.karma.ragdolls.logged_impulses += 1;
                    let bone = target.and_then(|id| ragdoll.bodies.iter().position(|&b| b == Some(id))).map(|i| &ragdoll.mesh.names[i]);
                    let before = target.and_then(|id| world.part_motion(id)).map(|(v, _)| v);
                    let mass = target.and_then(|id| world.mass(id));
                    self.diagnostics.log.push(format!(
                        "Karma impulse #{} {} fresh={} requested={named:?} target={bone:?} mass={mass:?} velocity={before:?} impulse={impulse:?} contact={contact:?}",
                        self.karma.ragdolls.logged_impulses, self.store.object(this).path, ragdoll.fresh
                    ));
                }
                if let Some(id) = target {
                    world.queue_ragdoll_impulse(id, impulse, contact);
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
        let (at, momentum) = (crate::natives::vec3(args.get(2)), crate::natives::vec3(args.get(3)));
        let repeat = self.actor_fx.person_hits.iter().any(|hit| hit.person == victim && hit.at == at);
        if !repeat && self.store.is_a(victim, crate::Kind::Pawn) && self.actor_fx.person_hits.len() < MOST_KEPT_HITS {
            let alive = self.store.read_or(victim, classes::Pawn::Health, 0) > 0;
            self.actor_fx.person_hits.push(crate::PersonHit { person: victim, at, momentum, damage, alive, headshot: false });
        }
    }

    pub(crate) fn headshot_seen(&mut self, victim: ObjectId, at: p2_math::Vector) {
        if let Some(hit) = self.actor_fx.person_hits.iter_mut().find(|hit| hit.person == victim && hit.at == at) {
            hit.headshot = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2_physics::{Shape, World};

    #[test]
    fn only_a_severed_target_falls_back_to_the_trace_or_nearest_part() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let mut body = || world.add_mover(&[Shape::Sphere(p2_math::Vector::ZERO, 1.0)], p2_math::Vector::ZERO, [0.0, 0.0, 0.0, 1.0]).unwrap();
        let (root, arm) = (body(), body());
        let names = ["cut".into(), "root".into(), "arm".into()];
        let bodies = [None, Some(root), Some(arm)];
        let mut last = Some((arm, p2_math::Vector::ZERO));
        let target = |last: &mut Option<(BodyId, p2_math::Vector)>, named: Option<&str>| impulse_target(&names, &bodies, &[true, false, false], last, named, || Some(root));
        assert_eq!(target(&mut last, Some("ROOT")), Some(root));
        assert!(last.is_none());
        last = Some((arm, p2_math::Vector::ZERO));
        assert_eq!(target(&mut last, Some("cut")), Some(arm));
        assert_eq!(target(&mut last, Some("cut")), Some(root));
        assert_eq!(target(&mut last, Some("missing")), None);
        assert_eq!(target(&mut last, None), Some(root));
        last = Some((arm, p2_math::Vector::ZERO));
        assert_eq!(target(&mut last, None), Some(arm));
        assert!(last.is_none());
    }
}
