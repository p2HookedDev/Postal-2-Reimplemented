use p2_math::Vector;
use crate::native_id::group;
use crate::natives::{float_arg, int_arg, set_out, str_arg, vec3};

use crate::{Error, HostCommand, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const LENGTH_SPAWN_LIMIT: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleSpawn {
    Direct,
    Forced,
    Line([Vector; 2]),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleCommand<Properties = ()> {
    Reset(ObjectId, Properties),
    Spawn { emitter: ObjectId, offset: Vector, kind: ParticleSpawn },
    KeepAlive(ObjectId),
    CapTime { emitter: ObjectId, time: f32 },
    Kill(ObjectId),
}

impl ParticleCommand {
    pub fn with_properties<Properties>(self, read: impl FnOnce(ObjectId) -> Properties) -> ParticleCommand<Properties> {
        match self {
            Self::Reset(emitter, ()) => ParticleCommand::Reset(emitter, read(emitter)),
            Self::Spawn { emitter, offset, kind } => ParticleCommand::Spawn { emitter, offset, kind },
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
                self.queue_particles(emitter, ParticleSpawn::Forced, 1, max);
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
        for field in [P::AllParticlesDead, P::WarmedUp] {
            self.store.set(emitter, field, Value::Bool(false));
        }
        let extent = self.store.vector(emitter, P::ExtentMultiplier);
        self.store.set_vector(emitter, P::RealExtentMultiplier, extent);
        self.store.set(emitter, P::Owner, Value::Object(None));
        let max = self.store.read_or(emitter, P::MaxParticles, 0);
        self.store.set(emitter, P::MaxActiveParticles, Value::Int(max));
        self.store.set(emitter, P::Initialized, Value::Bool(true));
        let normal = self.store.vector(emitter, (classes::SpriteEmitter::ProjectionNormal, classes::StripEmitter::ProjectionNormal)).safe_normal();
        self.store.set_vector(emitter, (classes::SpriteEmitter::RealProjectionNormal, classes::StripEmitter::RealProjectionNormal), normal);
        self.host.commands.push(HostCommand::Particle(ParticleCommand::Reset(emitter, ())));
    }

    pub(crate) fn queue_particles(&mut self, emitter: ObjectId, kind: ParticleSpawn, amount: i32, slots: i32) {
        use classes::ParticleEmitter as P;
        let offset = self.store.vector(emitter, P::StartLocationOffset);
        let mut index = self.store.read_or(emitter, P::ParticleIndex, 0);
        let mut active = self.store.read_or(emitter, P::ActiveParticles, 0);
        for _ in 0..amount {
            self.host.commands.push(HostCommand::Particle(ParticleCommand::Spawn { emitter, offset, kind }));
            (index, active) = next_particle_slot(index, active, slots);
        }
        self.store.set(emitter, P::ActiveParticles, Value::Int(active));
        self.store.set(emitter, P::ParticleIndex, Value::Int(index));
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
            self.store.set(emitter, classes::ParticleEmitter::AllParticlesDead, Value::Bool(false));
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
mod tests {
    use super::*;

    #[test]
    fn point_to_line_dist_of_a_point_beside_the_segment() {
        let (distance, u) = point_to_line_dist([0.0; 3].into(), [10.0, 0.0, 0.0].into(), [5.0, 3.0, 4.0].into()).unwrap();
        assert!((distance - 5.0).abs() < 1e-5);
        assert!((u - 0.5).abs() < 1e-6);
        let (_, u) = point_to_line_dist([0.0; 3].into(), [10.0, 0.0, 0.0].into(), [20.0, 1.0, 0.0].into()).unwrap();
        assert!((u - 2.0).abs() < 1e-6);
        assert_eq!(point_to_line_dist([1.0; 3].into(), [1.0; 3].into(), [0.0; 3].into()), None);
    }

    #[test]
    fn vectors_in_fuzz_is_strict() {
        assert!(vectors_in_fuzz([1.0, 2.0, 3.0].into(), [1.05, 1.95, 3.0].into(), 0.1));
        assert!(!vectors_in_fuzz([1.0, 2.0, 3.0].into(), [1.0, 2.0, 3.5].into(), 0.5));
        assert!(!vectors_in_fuzz([0.0; 3].into(), [0.0; 3].into(), 0.0));
    }

    #[test]
    fn thick_line_hits_only_at_its_ends() {
        let (start, end) = ([0.0; 3], [1000.0, 0.0, 0.0]);
        assert!(thick_line_cylinder_collide(start.into(), end.into(), 10.0, 20.0, [30.0, 0.0, 10.0].into(), 25.0, 40.0));
        assert!(thick_line_cylinder_collide(start.into(), end.into(), 10.0, 20.0, [1000.0, 35.0, 0.0].into(), 25.0, 40.0));
        assert!(!thick_line_cylinder_collide(start.into(), end.into(), 10.0, 20.0, [1000.0, 0.0, 60.0].into(), 25.0, 40.0));
        assert!(!thick_line_cylinder_collide(start.into(), end.into(), 10.0, 20.0, [500.0, 0.0, 0.0].into(), 25.0, 40.0));
    }

    #[test]
    fn a_spawn_moves_to_the_next_slot_and_counts_the_slots_used() {
        assert_eq!(next_particle_slot(0, 0, 3), (1, 1));
        assert_eq!(next_particle_slot(2, 1, 3), (0, 3));
        assert_eq!(next_particle_slot(1, 5, 3), (2, 5));
        assert_eq!(next_particle_slot(-1, 0, 0), (0, 0));
    }

    type TestVm = Vm<std::sync::Arc<p2_package::Loader>>;
    const STRIP: &str = "StripEmitter";
    const SPRITE: &str = "SuperSpriteEmitter";
    const RESIZE: &str = "SetMaxParticles";
    const SPAWN: &str = "SpawnParticle";
    const TRAIL: &str = "SpawnParticleLength";
    const FORCE: &str = "ForceSpawn";

    fn emitter_vm(folder: &str) -> (TestVm, ObjectId, ObjectId, ObjectId) {
        use p2_test_package::{PackageBuilder, PropertyType as Ty};
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, Ty::Float, 0);
        }
        let actor = package.class("Actor", None);
        let owner = package.class("Emitter", Some(actor));
        package.array_property(owner, "Emitters", Ty::Object, 0);
        let particles = package.class("ParticleEmitter", None);
        for class in [owner, particles] {
            for name in ["AutoDestroy", "AutoReset"] {
                package.property(class, name, Ty::Bool, 0);
            }
        }
        for name in ["StartLocationOffset", "ExtentMultiplier", "RealExtentMultiplier"] {
            package.property(particles, name, Ty::Struct(vector), 0);
        }
        package.property(particles, "Owner", Ty::Object, 0);
        for name in ["Initialized", "Inactive", "RespawnDeadParticles", "WarmedUp", "AllParticlesDead"] {
            package.property(particles, name, Ty::Bool, 0);
        }
        for name in ["MaxParticles", "ActiveParticles", "ParticleIndex", "MaxActiveParticles", "OtherIndex", "KillPending"] {
            package.property(particles, name, Ty::Int, 0);
        }
        for name in ["ParticlesPerSecond", "InitialParticlesPerSecond"] {
            package.property(particles, name, Ty::Float, 0);
        }
        let strip = package.class(STRIP, Some(particles));
        package.property(strip, "RealActiveParticles", Ty::Int, 0);
        let sprite = package.class("SpriteEmitter", Some(particles));
        for class in [strip, sprite] {
            for name in ["ProjectionNormal", "RealProjectionNormal"] {
                package.property(class, name, Ty::Struct(vector), 0);
            }
        }
        let trail = package.class(SPRITE, Some(sprite));
        for name in ["LineStart", "LineEnd"] {
            package.property(trail, name, Ty::Struct(vector), 0);
        }
        let dir = package.write_to_temp(folder).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let [actor, strip, sprite] = ["Emitter", STRIP, SPRITE].map(|name| {
            let class = vm.find_class("Fixture", name).unwrap();
            vm.new_object(class, None)
        });
        (vm, actor, strip, sprite)
    }

    fn commands(vm: &TestVm) -> Vec<ParticleCommand> {
        vm.host.commands.iter().filter_map(|command| match command {
            HostCommand::Particle(particle) => Some(*particle),
            _ => None,
        }).collect()
    }

    fn slots(vm: &TestVm, emitter: ObjectId) -> [i32; 3] {
        [classes::ParticleEmitter::ActiveParticles, classes::ParticleEmitter::ParticleIndex, classes::ParticleEmitter::MaxActiveParticles].map(|field| vm.store.read_or(emitter, field, -1))
    }

    #[test]
    fn particle_kill_skips_nulls_and_stops_inactive_children_without_erasing_slots() {
        use classes::{Emitter as E, ParticleEmitter as P};
        let (mut vm, actor, strip, sprite) = emitter_vm("particles-kill");
        vm.store.set(actor, E::AutoReset, Value::Bool(true));
        vm.store.set(actor, E::Emitters, Value::Array([Some(strip), None, Some(sprite)].map(Value::Object).into()));
        vm.store.set(sprite, P::Inactive, Value::Bool(true));
        for child in [strip, sprite] {
            for field in [P::AutoDestroy, P::AutoReset, P::RespawnDeadParticles] {
                vm.store.set(child, field, Value::Bool(true));
            }
            for field in [P::ParticlesPerSecond, P::InitialParticlesPerSecond] {
                vm.store.set(child, field, Value::Float(12.0));
            }
            vm.store.set(child, P::ActiveParticles, Value::Int(2));
        }
        for _ in 0..2 {
            assert_eq!(vm.call_native("Kill", Some(actor), &mut []).unwrap(), None);
            assert!(vm.store.read_or(actor, E::AutoDestroy, false));
            assert!(!vm.store.read_or(actor, E::AutoReset, true));
            for child in [strip, sprite] {
                for field in [P::AutoDestroy, P::AutoReset, P::RespawnDeadParticles] {
                    assert!(!vm.store.read_or(child, field, true));
                }
                for field in [P::ParticlesPerSecond, P::InitialParticlesPerSecond] {
                    assert_eq!(vm.store.read_or(child, field, -1.0), 0.0);
                }
                assert_eq!(vm.store.read_or(child, P::KillPending, 0), 1);
                assert_eq!(slots(&vm, child)[0], 2);
            }
        }
        assert_eq!(commands(&vm), [ParticleCommand::Kill(actor); 2]);
    }

    #[test]
    fn particle_spawn_uses_allocated_slots_and_wraps_across_calls() {
        use classes::ParticleEmitter as P;
        let (mut vm, _, _, sprite) = emitter_vm("particles-direct");
        let offset = Vector::new(1.0, 2.0, 3.0);
        vm.store.set_vector(sprite, P::StartLocationOffset, offset);
        vm.store.set(sprite, P::MaxParticles, Value::Int(8));
        let spawn = |vm: &mut TestVm, amount| assert_eq!(vm.call_native(SPAWN, Some(sprite), &mut [Value::Int(amount)]).unwrap(), None);
        spawn(&mut vm, 3);
        assert!(commands(&vm).is_empty());
        vm.call_native(RESIZE, Some(sprite), &mut [Value::Int(3)]).unwrap();
        vm.store.set(sprite, P::MaxParticles, Value::Int(8));
        vm.store.set(sprite, P::Inactive, Value::Bool(true));
        vm.store.set(sprite, P::ActiveParticles, Value::Int(2));
        for amount in [-1, 0, 1] {
            spawn(&mut vm, amount);
        }
        assert_eq!(slots(&vm, sprite), [2, 1, 3]);
        spawn(&mut vm, 9);
        assert_eq!(slots(&vm, sprite), [3, 1, 3]);
        assert_eq!(commands(&vm)[1..], [ParticleCommand::Spawn { emitter: sprite, offset, kind: ParticleSpawn::Direct }; 4]);
    }

    #[test]
    fn particle_resize_resets_transients_and_keeps_raw_and_normalized_projections() {
        use classes::{ParticleEmitter as P, SpriteEmitter as S, StripEmitter as T};
        let (mut vm, actor, strip, sprite) = emitter_vm("particles-resize");
        let extent = Vector::new(1.0, 2.0, 3.0);
        let raw = Vector::new(0.0, -4.0, 0.0);
        for child in [strip, sprite] {
            let project = |vm: &mut TestVm, v| vm.call_native("SetProjectionNormal", Some(child), &mut [Value::Vector(v)]).unwrap();
            let normal = (S::RealProjectionNormal, T::RealProjectionNormal);
            project(&mut vm, raw);
            assert_eq!(vm.store.vector(child, (S::ProjectionNormal, T::ProjectionNormal)), raw);
            assert_eq!(vm.store.vector(child, normal), Vector::new(0.0, -1.0, 0.0));
            vm.store.set_vector(child, normal, Vector::ZERO);
            vm.store.set_vector(child, P::ExtentMultiplier, extent);
            vm.store.set(child, P::Owner, Value::Object(Some(actor)));
            for field in [P::WarmedUp, P::AllParticlesDead] {
                vm.store.set(child, field, Value::Bool(true));
            }
            for field in [P::ParticleIndex, P::ActiveParticles, P::OtherIndex] {
                vm.store.set(child, field, Value::Int(2));
            }
            vm.store.set(child, P::KillPending, Value::Int(1));
            vm.call_native(RESIZE, Some(child), &mut [Value::Int(5)]).unwrap();
            assert_eq!(slots(&vm, child), [0, 0, 5]);
            assert_eq!(vm.store.read_or(child, P::Owner, Some(actor)), None);
            assert!(vm.store.read_or(child, P::Initialized, false));
            assert_eq!(vm.store.read_or(child, P::OtherIndex, -1), 0);
            assert_eq!(vm.store.read_or(child, P::KillPending, 0), 1);
            for field in [P::WarmedUp, P::AllParticlesDead] {
                assert!(!vm.store.read_or(child, field, true));
            }
            assert_eq!(vm.store.vector(child, P::RealExtentMultiplier), extent);
            assert_eq!(vm.store.vector(child, normal), raw.safe_normal());
            project(&mut vm, Vector::ZERO);
            assert_eq!(vm.store.vector(child, normal), Vector::ZERO);
        }
        assert_eq!(commands(&vm), [strip, sprite].map(|child| ParticleCommand::Reset(child, ())));
    }

    #[test]
    fn particle_force_spawn_waits_for_owner_and_uses_configured_limit() {
        use classes::ParticleEmitter as P;
        let (mut vm, actor, strip, _) = emitter_vm("strip-force-spawn");
        vm.store.set(strip, P::MaxParticles, Value::Int(4));
        vm.store.set(strip, classes::StripEmitter::RealActiveParticles, Value::Int(3));
        vm.call_native("ForceInit", Some(strip), &mut []).unwrap();
        assert_eq!(vm.store.read_or(strip, classes::StripEmitter::RealActiveParticles, -1), 0);
        let force = |vm: &mut TestVm| vm.call_native(FORCE, Some(strip), &mut [Value::Int(19), Value::Float(0.7)]).unwrap();
        force(&mut vm);
        assert_eq!(commands(&vm), [ParticleCommand::Reset(strip, ())]);
        vm.store.set(strip, P::Owner, Value::Object(Some(actor)));
        vm.store.set(strip, P::MaxParticles, Value::Int(2));
        for _ in 0..3 {
            force(&mut vm);
        }
        assert_eq!(slots(&vm, strip), [2, 1, 4]);
        assert_eq!(commands(&vm)[1..], [ParticleCommand::Spawn { emitter: strip, offset: Vector::ZERO, kind: ParticleSpawn::Forced }; 3]);
        vm.call_native(RESIZE, Some(strip), &mut [Value::Int(0)]).unwrap();
        force(&mut vm);
        assert_eq!(slots(&vm, strip), [0, 0, 0]);
        assert_eq!(commands(&vm).len(), 5);
    }

    #[test]
    fn particle_trail_snapshots_each_line_and_wakes_even_at_exact_spacing() {
        use classes::{ParticleEmitter as P, SuperSpriteEmitter as S};
        let (mut vm, _, _, sprite) = emitter_vm("super-sprite-length");
        let x = |v| Vector::new(v, 0.0, 0.0);
        let trail = |vm: &mut TestVm, end| vm.call_native(TRAIL, Some(sprite), &mut [Value::Vector(x(3.0)), Value::Vector(x(end)), Value::Float(2.0)]).unwrap();
        trail(&mut vm, 23.0);
        assert!(commands(&vm).is_empty());
        vm.call_native(RESIZE, Some(sprite), &mut [Value::Int(3)]).unwrap();
        vm.store.set(sprite, P::MaxParticles, Value::Int(1));
        vm.store.set(sprite, P::AllParticlesDead, Value::Bool(true));
        vm.store.set_vector(sprite, S::LineStart, x(3.0));
        vm.store.set_vector(sprite, S::LineEnd, x(7.0));
        trail(&mut vm, 5.0);
        assert!(!vm.store.read_or(sprite, P::AllParticlesDead, true));
        assert_eq!(vm.store.vector(sprite, S::LineEnd), x(7.0));
        trail(&mut vm, 23.0);
        assert_eq!(slots(&vm, sprite), [3, 2, 3]);
        assert_eq!(vm.store.vector(sprite, S::LineStart), x(13.0));
        assert_eq!(vm.store.vector(sprite, S::LineEnd), x(23.0));
        assert_eq!(vm.store.vector(sprite, P::StartLocationOffset), x(8.0));
        vm.call_native("SetLiveParticleTimes", Some(sprite), &mut [Value::Float(0.25)]).unwrap();
        let mut expected = vec![ParticleCommand::Reset(sprite, ()), ParticleCommand::KeepAlive(sprite)];
        for step in [0.0, 2.0, 4.0, 6.0, 8.0] {
            expected.push(ParticleCommand::Spawn { emitter: sprite, offset: x(step), kind: ParticleSpawn::Line([x(3.0 + step), x(7.0)]) });
        }
        expected.push(ParticleCommand::KeepAlive(sprite));
        expected.push(ParticleCommand::CapTime { emitter: sprite, time: 0.25 });
        assert_eq!(commands(&vm), expected);
    }

    #[test]
    fn game_map_cycles_maps_of_a_game_type() {
        let files = ["MPDGT-Asylum.fuk", "mps-Intifada.fuk", "MPDGT-Boneyard.fuk", "Church.fuk", "MPDGT.fuk", "MPS-RedLight.fuk"]
            .map(String::from);
        assert_eq!(game_map(&files, "DGT", "", 0), "MPDGT-Asylum.fuk");
        assert_eq!(game_map(&files, "DGT", "MPDGT-Asylum.fuk", 1), "MPDGT-Boneyard.fuk");
        assert_eq!(game_map(&files, "DGT", "MPDGT-Boneyard.fuk", 1), "MPDGT-Asylum.fuk");
        assert_eq!(game_map(&files, "DGT", "MPDGT-Asylum.fuk", -1), "MPDGT-Boneyard.fuk");
        assert_eq!(game_map(&files, "s", "mps-Intifada.fuk", 1), "MPS-RedLight.fuk");
        assert_eq!(game_map(&files, "XX", "", 0), "");
    }

    #[test]
    fn game_map_filters_before_the_dash_and_cycles_distinct_names_in_path_order() {
        let root = crate::test_dir::TestDir::new("game-map-cycle");
        let first = "MPD-Alpha.fuk";
        let last = "MPD-Zulu.fuk";
        for (dir, file) in [("A", first), ("A", "MPX-D.fuk"), ("A", "solo-D.fuk"), ("B", "mpd-alpha.fuk"), ("B", last)] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(file), b"").unwrap();
        }
        let loader = p2_package::Loader::new(&root, &["A/*.fuk".into(), "B/*.fuk".into()]).unwrap();
        let mut vm = Vm::new(&loader);
        let mut cycle = |code: &str, previous: &str, dir, expected: &str| {
            let mut args = [Value::Str(code.into()), Value::Str(previous.into()), Value::Int(dir)];
            let result = vm.call_native("GetGameMap", None, &mut args).unwrap();
            assert_eq!(result, Some(Value::Str(expected.into())), "{code} {previous} {dir}");
        };
        cycle("d", "", 0, first);
        cycle("d", first, 1, last);
        cycle("d", last, 1, first);
        cycle("d", first, -1, last);
        cycle("d", "MPD-ZULU.fuk", 0, first);
        cycle("d", last, i32::MAX, last);
        cycle("d-", first, 1, last);
        cycle("unknown", "", 1, "");
    }

    #[test]
    fn game_map_files_walk_the_map_paths_in_ini_order() {
        let root = crate::test_dir::TestDir::new("game-map-paths");
        for (folder, name) in [("A", "zeta.fuk"), ("A", "Alpha.fuk"), ("A", "notes.txt"), ("B", "beta.FUK")] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join(name), b"").unwrap();
        }
        let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let path = |folder: &str, pattern: &str| format!("Paths={}/{pattern}", root.join(folder).display());
        let system = format!("[Core.System]\n{}\n{}\n{}\n", path("B", "*.fuk"), path("A", "*.u"), path("A", "*.fuk"));
        vm.add_config("System", p2_package::Ini::parse(&system));
        assert_eq!(vm.map_files(""), ["beta.FUK", "Alpha.fuk", "zeta.fuk"]);
    }
}
