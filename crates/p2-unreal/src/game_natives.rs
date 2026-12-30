use p2_math::Vector;
use crate::native_id::group;
use crate::natives::{float_arg, int_arg, set_out, str_arg, vec3};

use crate::{Error, HostCommand, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const LENGTH_SPAWN_LIMIT: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleSpawn {
    Direct,
    Forced { limit: i32 },
    Line([Vector; 2]),
    Advance { limit: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleCommand<Properties = ()> {
    Reset { emitter: ObjectId, slots: i32, properties: Properties },
    Spawn { emitter: ObjectId, offset: Vector, kind: ParticleSpawn, lifetime: Option<[f32; 2]> },
    KeepAlive(ObjectId),
    CapTime { emitter: ObjectId, time: f32 },
    Kill(ObjectId),
}

impl ParticleCommand {
    pub fn with_properties<Properties>(self, read: impl FnOnce(ObjectId) -> Properties) -> ParticleCommand<Properties> {
        match self {
            Self::Reset { emitter, slots, .. } => ParticleCommand::Reset { emitter, slots, properties: read(emitter) },
            Self::Spawn { emitter, offset, kind, lifetime } => ParticleCommand::Spawn { emitter, offset, kind, lifetime },
            Self::KeepAlive(emitter) => ParticleCommand::KeepAlive(emitter),
            Self::CapTime { emitter, time } => ParticleCommand::CapTime { emitter, time },
            Self::Kill(actor) => ParticleCommand::Kill(actor),
        }
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn game_native(&mut self, native: group::Game, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        let v = |n: usize| vec3(args.get(n));
        Ok(Some(match native {
            group::Game::SafeToGoIntoStasis => Value::Bool(this.is_none_or(|this| self.safe_to_go_into_stasis(this, float_arg(args, 0)))),
            group::Game::GetGameMap => {
                Value::Str(game_map(&self.map_files(""), str_arg(args, 0), str_arg(args, 1), int_arg(args, 2)).into())
            }
            group::Game::PointToLineDist => {
                let Some((distance, u)) = point_to_line_dist(v(0), v(1), v(2)) else { return Ok(Some(Value::Bool(false))) };
                set_out(args, 3, Value::Float(distance));
                set_out(args, 4, Value::Float(u));
                Value::Bool(true)
            }
            group::Game::VectorsInFuzz => Value::Bool(vectors_in_fuzz(v(0), v(1), float_arg(args, 2))),
            group::Game::ThickLineCylinderCollide => Value::Bool(thick_line_cylinder_collide(v(0), v(1), float_arg(args, 2), float_arg(args, 3), v(4), float_arg(args, 5), float_arg(args, 6))),
            group::Game::FireHurtRadius => {
                if let Some(this) = this {
                    let damage_type = args.get(2).cloned().unwrap_or(Value::Object(None));
                    self.fire_hurt_radius(this, float_arg(args, 0), float_arg(args, 1), damage_type, [v(3), v(4)], [float_arg(args, 5), float_arg(args, 6)])?;
                }
                return Ok(None);
            }
            _ => {
                if let Some(this) = this {
                    self.emitter_native(native, this, args);
                }
                return Ok(None);
            }
        }))
    }

    fn emitter_native(&mut self, native: group::Game, emitter: ObjectId, args: &[Value]) {
        match native {
            group::Game::ForceInit => self.initialize_emitter(emitter),
            group::Game::ForceSpawn => {
                let max = self.store.read_or(emitter, classes::ParticleEmitter::MaxParticles, 0);
                if max <= 0 || self.store.read_or(emitter, classes::ParticleEmitter::Owner, None).is_none() {
                    return;
                }
                self.queue_particles(emitter, ParticleSpawn::Forced { limit: max }, 1, max);
            }
            group::Game::SetProjectionNormal => {
                let value = vec3(args.first());
                self.store.set_vector(emitter, (classes::SpriteEmitter::ProjectionNormal, classes::StripEmitter::ProjectionNormal), value);
                self.store.set_vector(emitter, (classes::SpriteEmitter::RealProjectionNormal, classes::StripEmitter::RealProjectionNormal), value.safe_normal());
            }
            group::Game::SetMaxParticles => {
                self.store.set(emitter, classes::ParticleEmitter::MaxParticles, Value::Int(int_arg(args, 0)));
                self.initialize_emitter(emitter);
            }
            group::Game::SetLiveParticleTimes => self.host.commands.push(HostCommand::Particle(ParticleCommand::CapTime { emitter, time: float_arg(args, 0) })),
            group::Game::SpawnParticleLength => self.spawn_particle_length(emitter, vec3(args.first()), vec3(args.get(1)), float_arg(args, 2)),
            _ => {}
        }
    }

    fn initialize_emitter(&mut self, emitter: ObjectId) {
        use classes::ParticleEmitter as P;
        for field in [P::ActiveParticles, P::ParticleIndex, P::OtherIndex, classes::StripEmitter::RealActiveParticles] {
            self.store.set(emitter, field, Value::Int(0));
        }
        self.wake_particles(emitter);
        self.store.set(emitter, P::WarmedUp, Value::Bool(false));
        self.store.set(emitter, P::Owner, Value::Object(None));
        let slots = crate::emitter::initialize_particle_fields(&mut self.store, emitter);
        self.host.commands.push(HostCommand::Particle(ParticleCommand::Reset { emitter, slots, properties: () }));
    }

    pub(crate) fn queue_particles(&mut self, emitter: ObjectId, kind: ParticleSpawn, amount: i32, slots: i32) {
        use classes::ParticleEmitter as P;
        let lifetime = match self.store.members(emitter, P::LifetimeRange) {
            Some([Value::Float(min), Value::Float(max)]) => Some([min, max]),
            _ => None,
        };
        // A script can restore the owner or change a spawn gate before the host sees the call.
        let kind = if self.can_start_particle(emitter, lifetime) {
            self.wake_particles(emitter);
            kind
        } else {
            ParticleSpawn::Advance { limit: slots }
        };
        let offset = self.store.vector(emitter, P::StartLocationOffset);
        let mut index = self.store.read_or(emitter, P::ParticleIndex, 0);
        let mut active = self.store.read_or(emitter, P::ActiveParticles, 0);
        for _ in 0..amount {
            self.host.commands.push(HostCommand::Particle(ParticleCommand::Spawn { emitter, offset, kind, lifetime }));
            (index, active) = next_particle_slot(index, active, slots);
        }
        self.store.set(emitter, P::ActiveParticles, Value::Int(active));
        self.store.set(emitter, P::ParticleIndex, Value::Int(index));
    }

    fn can_start_particle(&self, emitter: ObjectId, lifetime: Option<[f32; 2]>) -> bool {
        use classes::ParticleEmitter as P;
        if self.store.read_or(emitter, P::MaxParticles, 0) == 0 || self.store.read_or(emitter, P::Owner, None).is_none() {
            return false;
        }
        if self.store.is_a(emitter, Kind::StripEmitter) {
            return self.store.read_or(emitter, classes::StripEmitter::AllowParticleSpawn, true);
        }
        self.store.read_or(emitter, P::KillPending, 0) == 0 && lifetime.is_none_or(|[_, max]| max > 0.0)
    }

    fn spawn_particle_length(&mut self, emitter: ObjectId, start: Vector, end: Vector, size_step: f32) {
        let length = end - start;
        let step = length.normalize() * size_step;
        let max = self.store.read_or(emitter, classes::ParticleEmitter::MaxActiveParticles, 0);
        let below_max = |vm: &Self| vm.store.read_or(emitter, classes::ParticleEmitter::ParticleIndex, 0) < max;
        let mut offset = Vector::ZERO;
        let mut spawned = 0;
        while spawned < LENGTH_SPAWN_LIMIT && below_max(self) && (offset - length).size() > size_step {
            self.store.set_vector(emitter, classes::ParticleEmitter::StartLocationOffset, offset);
            let line_start = self.store.vector(emitter, classes::SuperSpriteEmitter::LineStart);
            let kind = ParticleSpawn::Line([line_start, self.store.vector(emitter, classes::SuperSpriteEmitter::LineEnd)]);
            self.queue_particles(emitter, kind, 1, max);
            offset += step;
            self.store.set_vector(emitter, classes::SuperSpriteEmitter::LineStart, line_start + step);
            spawned += 1;
        }
        if below_max(self) {
            self.wake_particles(emitter);
            self.host.commands.push(HostCommand::Particle(ParticleCommand::KeepAlive(emitter)));
        }
        if spawned > 0 {
            self.store.set_vector(emitter, classes::SuperSpriteEmitter::LineEnd, end);
        }
    }

    fn safe_to_go_into_stasis(&self, controller: ObjectId, min_player_distance: f32) -> bool {
        let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None) else { return true };
        let at = self.store.vector(pawn, classes::Actor::Location);
        !self.any_controller(|other| {
            self.store.read_or(other, classes::Controller::bIsPlayer, false)
                && self.store.read_or(other, classes::Controller::Pawn, None).is_some_and(|their| (at - self.store.vector(their, classes::Actor::Location)).size() <= min_player_distance)
        })
    }

    fn fire_hurt_radius(&mut self, emitter: ObjectId, amount: f32, radius: f32, damage_type: Value, line: [Vector; 2], default_size: [f32; 2]) -> Result<(), Error> {
        let centre = self.store.vector(emitter, classes::Actor::Location);
        let in_reach = self.radius_actors(centre, radius, |_, actor| (actor != emitter).then_some(actor));
        if !self.script.lookups.fluid_puddle_known {
            self.script.lookups.fluid_puddle_known = self.loader.has_loaded_class("FluidPuddle");
        }
        let check_endpoints = self.script.lookups.fluid_puddle_known;
        let damage = p2_math::trunc_i32(amount).max(1);
        for actor in in_reach {
            if self.store.is_deleted(actor) {
                continue;
            }
            let location = self.store.vector(actor, classes::Actor::Location);
            if check_endpoints && !self.store.is_a(actor, Kind::FluidPuddle) {
                let (actor_radius, actor_height) = self.store.collision_size(actor);
                if !thick_line_cylinder_collide(line[0], line[1], default_size[0], default_size[1], location, actor_radius, actor_height) {
                    continue;
                }
            }
            let instigator = self.store.read_or(emitter, classes::Actor::Instigator, None);
            let args = vec![Value::Int(damage), Value::Object(instigator), Value::Vector(location), Value::Vector(Vector::ZERO), damage_type.clone()];
            self.event(actor, crate::states::Event::TakeDamage, args)?;
        }
        Ok(())
    }
}

pub(crate) fn game_map(files: &[String], code: &str, previous: &str, dir: i32) -> String {
    let upper = code.to_uppercase();
    let mut maps: Vec<&str> = Vec::new();
    for name in files {
        let is_mp = name.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("MP"));
        let Some(dash) = name.find('-') else { continue };
        let before_dash = |needle: &str| name.find(needle).is_some_and(|at| at < dash);
        let of_type = before_dash(code) || before_dash(&upper);
        if is_mp && of_type && !maps.iter().any(|m| m.eq_ignore_ascii_case(name)) {
            maps.push(name);
        }
    }
    let Some(index) = maps.iter().position(|&m| m == previous) else { return maps.first().map_or_else(String::new, |m| (*m).to_owned()) };
    let next = (index as i32).wrapping_add(dir);
    let next = if next < 0 {
        maps.len() - 1
    } else if next as usize >= maps.len() {
        0
    } else {
        next as usize
    };
    maps[next].to_owned()
}

fn next_particle_slot(index: i32, active: i32, slots: i32) -> (i32, i32) {
    let next = index.wrapping_add(1);
    (next.checked_rem(slots).unwrap_or(0), active.max(next))
}

pub(crate) fn point_to_line_dist(start: Vector, end: Vector, point: Vector) -> Option<(f32, f32)> {
    let line = end - start;
    let unit = line.safe_normal();
    if unit == Vector::ZERO {
        return None;
    }
    let from_start = point - start;
    let Vector { x, y, z } = from_start * (-1.0);
    let cross = [y * unit[2] - z * unit[1], z * unit[0] - x * unit[2], x * unit[1] - y * unit[0]];
    let length = line.size();
    Some((Vector::from(cross).size(), from_start.dot(line) / (length * length)))
}

pub(crate) fn vectors_in_fuzz(a: Vector, b: Vector, fuzz: f32) -> bool {
    (0..3).all(|i| b[i] - fuzz < a[i] && a[i] < b[i] + fuzz)
}

pub(crate) fn thick_line_cylinder_collide(start: Vector, end: Vector, line_radius: f32, line_height: f32, at: Vector, radius: f32, height: f32) -> bool {
    let touches = |point: Vector| {
        let flat = [point[0] - at[0], point[1] - at[1], 0.0];
        Vector::from(flat).size() <= line_radius + radius && (point[2] - at[2]).abs() < line_height + height
    };
    touches(start) || touches(end)
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/game_natives.rs"]
mod tests;
