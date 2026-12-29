use p2_math::Vector;
use crate::native_id::group;
use crate::enums::ENetRole;
use crate::natives::{bool_arg, float_arg, object_arg, set_out, vec3};

use crate::world::trace;
use crate::{ClassId, Error, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const PICK_TARGET_RANGE_SQUARED: f32 = 16_000_000.0;
const MAX_CONTROLLERS: u32 = 10_000;

/// Retail's comma split: no trimming, and a comma that starts the rest ends the split, so "A,,B" is "A" and ",B".
fn class_check_pieces(list: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = list;
    while let Some(at) = rest.find(',').filter(|&at| at > 0) {
        pieces.push(&rest[..at]);
        rest = &rest[at + 1..];
    }
    pieces.push(rest);
    pieces
}

struct RadiusDamage {
    amount: f32,
    radius: f32,
    damage_type: Value,
    momentum: f32,
    centre: Vector,
}

#[derive(Default)]
#[expect(clippy::struct_excessive_bools, reason = "the arguments of HurtRadiusEX")]
struct HurtOptions<'a> {
    no_scale: bool,
    round_up_if: Option<f32>,
    stop_at_wall: bool,
    ignore_instigator: bool,
    ignore: Option<ObjectId>,
    target_class: Option<Option<ClassId>>,
    explosion: bool,
    class_check: &'a str,
    instigator_radius: f32,
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn hurt_radius_native(&mut self, native: group::HurtRadius, this: ObjectId, args: &mut [Value], mut outputs: crate::interp::NativeOutputs<'_>) -> Result<Option<Value>, Error> {
        let options = if native == group::HurtRadius::HurtRadiusEX {
            HurtOptions {
                no_scale: bool_arg(args, 5),
                round_up_if: Some(float_arg(args, 6)),
                stop_at_wall: bool_arg(args, 7),
                ignore_instigator: bool_arg(args, 8),
                ignore: object_arg(args, 9),
                target_class: object_arg(args, 10).map(|class| self.class_of_object(class)).transpose()?,
                explosion: bool_arg(args, 11),
                class_check: match args.get(12) {
                    Some(Value::Str(list)) => list,
                    _ => "",
                },
                instigator_radius: float_arg(args, 14),
            }
        } else {
            HurtOptions::default()
        };
        if native == group::HurtRadius::HurtRadiusEX {
            outputs.publish(self, 13, Value::Int(0));
        }
        let damage_type = args.get(2).cloned().unwrap_or(Value::Object(None));
        let (hit, matched) = self.hurt_radius(this, RadiusDamage { amount: float_arg(args, 0), radius: float_arg(args, 1), damage_type, momentum: float_arg(args, 3), centre: vec3(args.get(4)) }, &options, &mut outputs)?;
        if native == group::HurtRadius::HurtRadiusEX {
            if let Some(slot) = args.get_mut(13) {
                *slot = Value::Int(i32::from(matched));
            }
            return Ok(Some(Value::Int(hit)));
        }
        Ok(None)
    }

    /// As retail, an instigator radius is every victim's radius, despite the script comment.
    fn hurt_radius(&mut self, this: ObjectId, hurt: RadiusDamage, options: &HurtOptions<'_>, outputs: &mut crate::interp::NativeOutputs<'_>) -> Result<(i32, bool), Error> {
        let RadiusDamage { amount, radius, damage_type, momentum, centre } = hurt;
        let instigator = self.store.read_or(this, classes::Actor::Instigator, None);
        let of_target_class = |vm: &Self, victim: ObjectId| match options.target_class {
            Some(class) => vm.store.object(victim).class.is_some_and(|own| vm.store.ancestors(own).any(|ancestor| Some(ancestor) == class)),
            None => vm.store.is_a(victim, Kind::Actor),
        };
        let class_matches = !options.class_check.is_empty() && {
            let own_class = self.store.name(self.store.object(this).class_name);
            class_check_pieces(options.class_check).iter().any(|c| c.eq_ignore_ascii_case(own_class))
        };
        let candidates = self.radius_actors(centre, radius, |_, actor| Some(actor));
        let (mut live_pawns, mut matched) = (0, false);
        for victim in candidates {
            if self.store.is_deleted(victim)
                || !of_target_class(self, victim)
                || victim == this
                || ENetRole::from_byte(self.store.read_or(victim, classes::Actor::Role, 0u8)) != Some(ENetRole::Authority)
                || self.store.read_or(victim, classes::Actor::bHidden, false)
                || (options.ignore_instigator && Some(victim) == instigator)
                || Some(victim) == options.ignore
            {
                continue;
            }
            let at = self.store.vector(victim, classes::Actor::Location);
            if options.stop_at_wall && self.is_player(victim) {
                let blast = self.store.vector(this, classes::Actor::Location);
                if self.any_hit(at, blast, [0.0; 3].into(), Some(this), trace::WORLD) {
                    continue;
                }
            }
            let reach = if options.instigator_radius > 0.0 {
                if Some(victim) == instigator {
                    let distance = (self.store.vector(this, classes::Actor::Location) - at).size();
                    if distance > options.instigator_radius - self.store.read_or(victim, classes::Actor::CollisionRadius, 0.0) {
                        continue;
                    }
                }
                options.instigator_radius
            } else {
                radius
            };
            let offset = at - centre;
            let distance = offset.size().max(1.0);
            let direction = offset * (1.0 / distance);
            let share = if options.no_scale { 1.0 } else { 1.0 - ((distance - self.store.read_or(victim, classes::Actor::CollisionRadius, 0.0)) / reach).max(0.0) };
            let mut damage = share * amount;
            let mut push = direction * (share * momentum);
            if options.explosion && direction[2] > 0.0 {
                push[2] += (1.0 - distance / reach) * momentum;
            }
            if let Some(round_up_if) = options.round_up_if {
                if round_up_if == 0.0 {
                    if damage == 0.0 {
                        continue;
                    }
                } else if damage < round_up_if {
                    continue;
                } else {
                    damage = 1.0;
                }
            }
            if self.store.is_a(victim, Kind::Pawn) && self.store.read_or(victim, classes::Pawn::Health, 0.0) > 0.0 {
                live_pawns += 1;
            }
            let half = 0.5 * (self.store.read_or(victim, classes::Actor::CollisionHeight, 0.0) + self.store.read_or(victim, classes::Actor::CollisionRadius, 0.0));
            let hit = at - (direction * half);
            let args = [Value::Int((damage as i32).max(1)), Value::Object(instigator), Value::Vector(hit), Value::Vector(push), damage_type.clone()];
            self.event(victim, crate::states::Event::TakeDamage, args)?;
            if class_matches {
                outputs.publish(self, 13, Value::Int(1));
                matched = true;
            }
        }
        Ok((live_pawns, matched))
    }

    pub(crate) fn blood_mode(&mut self) -> Result<bool, Error> {
        let Ok(player) = self.find_class("Postal2Game", "P2Player") else { return Ok(false) };
        let Some(blood_mode) = self.find_function(player, "BloodMode")? else { return Ok(false) };
        Ok(self.call(&blood_mode, None, player, Vec::new())?.is_some_and(|shown| crate::interp::truthy(&shown)))
    }

    pub(crate) fn pick_target(&mut self, this: ObjectId, args: &mut [Value], mut outputs: crate::interp::NativeOutputs<'_>) -> Option<ObjectId> {
        let pair = outputs.pair();
        let (fire_dir, start) = (vec3(args.get(2)), vec3(args.get(3)));
        let min_aim = float_arg(args, 0) * 3.0 - 2.0;
        let flat = Vector::new(fire_dir[0], fire_dir[1], 0.0).safe_normal();
        let own_pawn = self.store.read_or(this, classes::Controller::Pawn, None)?;
        let eyes = |vm: &Self, pawn: ObjectId| {
            let at = vm.store.vector(pawn, classes::Actor::Location);
            Vector::new(at[0], at[1], at[2] + vm.store.read_or(pawn, classes::Pawn::EyeHeight, 0.0))
        };
        let zoomed = |vm: &Self| vm.store.is_a(this, Kind::PlayerController)
            && vm.store.read_or(this, classes::Controller::FovAngle, 0.0) != vm.store.read_or(this, classes::PlayerController::DefaultFOV, 0.0);
        let team_game = self.level.and_then(|l| self.store.read_or(l, classes::LevelInfo::Game, None)).is_some_and(|g| self.store.read_or(g, classes::GameInfo::bTeamGame, false));
        let team = |vm: &Self, c: ObjectId| vm.store.read_or(c, classes::Controller::PlayerReplicationInfo, None).map(|pri| vm.store.read_or(pri, classes::PlayerReplicationInfo::Team, None));
        let mut picked = None;
        let refresh_eyes = outputs.targets(own_pawn);
        let mut mine = eyes(self, own_pawn);
        let mut next = self.level.and_then(|l| self.store.read_or(l, classes::LevelInfo::ControllerList, None));
        for _ in 0..MAX_CONTROLLERS {
            let Some(controller) = next else { break };
            next = self.store.read_or(controller, classes::Controller::nextController, None);
            let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None) else { continue };
            if controller == this || self.store.read_or(pawn, classes::Pawn::Health, 0.0) <= 0.0 || !self.store.read_or(pawn, classes::Actor::bProjTarget, false) {
                continue;
            }
            if team_game && let (Some(ours), Some(theirs)) = (team(self, this), team(self, controller)) && ours == theirs {
                continue;
            }
            let location = self.store.vector(pawn, classes::Actor::Location);
            let delta = location - start;
            let aim = fire_dir.dot(delta);
            let distance_squared = delta.dot(delta);
            if aim <= 0.0 || !(distance_squared < PICK_TARGET_RANGE_SQUARED || zoomed(self)) {
                continue;
            }
            let distance = distance_squared.sqrt();
            let aim = aim / distance;
            let threshold = float_arg(args, 0);
            let strong = aim > threshold;
            let weak = picked.is_none() && threshold < flat.dot(delta) / distance && min_aim < aim;
            if !strong && !weak {
                continue;
            }
            if self.any_hit(mine, location, Vector::ZERO, Some(this), trace::WORLD)
                && self.any_hit(mine, eyes(self, pawn), Vector::ZERO, Some(this), trace::WORLD)
            {
                continue;
            }
            if strong {
                set_out(args, 0, Value::Float(aim));
                outputs.publish(self, 0, Value::Float(aim));
            }
            pair.set_distance(args, distance);
            outputs.publish(self, 1, Value::Float(distance));
            if refresh_eyes {
                mine = eyes(self, own_pawn);
            }
            picked = Some(pawn);
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::class_check_pieces;

    #[test]
    fn class_check_splits_as_retail() {
        assert_eq!(class_check_pieces("Kumquat,Fanatic"), ["Kumquat", "Fanatic"]);
        assert_eq!(class_check_pieces("A, B"), ["A", " B"]);
        assert_eq!(class_check_pieces("A,,B"), ["A", ",B"]);
        assert_eq!(class_check_pieces(",A"), [",A"]);
        assert_eq!(class_check_pieces("A,"), ["A", ""]);
    }
}

