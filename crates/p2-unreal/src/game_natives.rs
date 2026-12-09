use p2_math::Vector;
use p2_package::MAP_EXTENSION;
use crate::native_id::group;
use crate::config::ConfigFile;
use crate::natives::{float_arg, int_arg, set_out, str_arg, vec3};

use crate::{Error, HostCommand, Kind, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const LENGTH_SPAWN_LIMIT: usize = 5;
const CORE_SYSTEM: &str = "Core.System";
const PATHS_KEY: &str = "Paths";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleCommand<Properties = ()> {
    Reset(ObjectId, Properties),
    /// `StartLocationOffset` at the call: the simulation's copy can be a tick behind; later spawns keep it.
    Spawn { emitter: ObjectId, offset: Vector, line: Option<[Vector; 2]> },
    KeepAlive(ObjectId),
    CapTime { emitter: ObjectId, time: f32 },
    Kill(ObjectId),
}

impl ParticleCommand {
    pub fn with_properties<Properties>(self, read: impl FnOnce(ObjectId) -> Properties) -> ParticleCommand<Properties> {
        match self {
            Self::Reset(emitter, ()) => ParticleCommand::Reset(emitter, read(emitter)),
            Self::Spawn { emitter, offset, line } => ParticleCommand::Spawn { emitter, offset, line },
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
                Value::Str(game_map(&self.game_map_files(), str_arg(args, 0), str_arg(args, 1), int_arg(args, 2)).into())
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
                let offset = self.store.vector(emitter, classes::ParticleEmitter::StartLocationOffset);
                self.host.commands.push(HostCommand::Particle(ParticleCommand::Spawn { emitter, offset, line: None }));
                self.advance_particle_slot(emitter, max);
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
        for field in [classes::ParticleEmitter::ActiveParticles, classes::ParticleEmitter::ParticleIndex] {
            self.store.set(emitter, field, Value::Int(0));
        }
        self.store.set(emitter, classes::ParticleEmitter::Owner, Value::Object(None));
        let max = self.store.read_or(emitter, classes::ParticleEmitter::MaxParticles, 0);
        self.store.set(emitter, classes::ParticleEmitter::MaxActiveParticles, Value::Int(max));
        self.store.set(emitter, classes::ParticleEmitter::Initialized, Value::Bool(true));
        let normal = self.store.vector(emitter, (classes::SpriteEmitter::ProjectionNormal, classes::StripEmitter::ProjectionNormal)).safe_normal();
        self.store.set_vector(emitter, (classes::SpriteEmitter::RealProjectionNormal, classes::StripEmitter::RealProjectionNormal), normal);
        self.host.commands.push(HostCommand::Particle(ParticleCommand::Reset(emitter, ())));
    }

    fn advance_particle_slot(&mut self, emitter: ObjectId, slots: i32) {
        let index = self.store.read_or(emitter, classes::ParticleEmitter::ParticleIndex, 0);
        let active = self.store.read_or(emitter, classes::ParticleEmitter::ActiveParticles, 0);
        let (index, active) = next_particle_slot(index, active, slots);
        self.store.set(emitter, classes::ParticleEmitter::ActiveParticles, Value::Int(active));
        self.store.set(emitter, classes::ParticleEmitter::ParticleIndex, Value::Int(index));
    }

    fn spawn_particle_length(&mut self, emitter: ObjectId, start: Vector, end: Vector, size_step: f32) {
        let length = end - start;
        let step = length.normalize() * size_step;
        let max = self.max_active_particles(emitter);
        let below_max = |vm: &Self| vm.store.read_or(emitter, classes::ParticleEmitter::ParticleIndex, 0) < max;
        let mut offset = Vector::ZERO;
        let mut spawned = 0;
        while spawned < LENGTH_SPAWN_LIMIT && below_max(self) && (offset - length).size() > size_step {
            self.store.set_vector(emitter, classes::ParticleEmitter::StartLocationOffset, offset);
            let line_start = self.store.vector(emitter, classes::SuperSpriteEmitter::LineStart);
            let line = Some([line_start, self.store.vector(emitter, classes::SuperSpriteEmitter::LineEnd)]);
            self.host.commands.push(HostCommand::Particle(ParticleCommand::Spawn { emitter, offset, line }));
            offset += step;
            self.store.set_vector(emitter, classes::SuperSpriteEmitter::LineStart, line_start + step);
            self.advance_particle_slot(emitter, max);
            spawned += 1;
        }
        if below_max(self) {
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
        let in_reach: Vec<ObjectId> = self
            .colliders_near([centre[0], centre[1]], [centre[0], centre[1]], radius)
            .into_iter()
            .map(|e| e.actor)
            .filter(|&actor| actor != emitter && !self.store.is_deleted(actor) && self.store.read_or(actor, classes::Actor::bCollideActors, false))
            .filter(|&actor| {
                let offset = self.store.vector(actor, classes::Actor::Location) - centre;
                offset.dot(offset) < radius * radius
            })
            .collect();
        let instigator = Value::Object(self.store.read_or(emitter, classes::Actor::Instigator, None));
        let damage = Value::Int((amount as i32).max(1));
        for actor in in_reach {
            if self.store.is_deleted(actor) {
                continue;
            }
            let location = self.store.vector(actor, classes::Actor::Location);
            let (actor_radius, actor_height) = self.store.collision_size(actor);
            let hit = self.store.is_a(actor, Kind::FluidPuddle)
                || thick_line_cylinder_collide(line[0], line[1], default_size[0], default_size[1], location, actor_radius, actor_height);
            if hit {
                let args = vec![damage.clone(), instigator.clone(), Value::Vector(location), Value::Vector(Vector::ZERO), damage_type.clone()];
                self.event(actor, crate::states::Event::TakeDamage, args)?;
            }
        }
        Ok(())
    }

    fn map_extension(&self) -> String {
        match self.config_value(ConfigFile::System, "URL", "MapExt").unwrap_or_default() {
            ext if ext.is_empty() => MAP_EXTENSION.to_owned(),
            ext => ext,
        }
    }

    /// As retail: only `Paths` entries holding `*.<MapExt>` (case kept), in ini order, each folder's maps by name.
    fn game_map_files(&self) -> Vec<String> {
        let ext = self.map_extension();
        let pattern = format!("*.{ext}");
        let mut files = Vec::new();
        for path in self.config_values(ConfigFile::System, CORE_SYSTEM, PATHS_KEY) {
            let Some(at) = path.find(&pattern) else { continue };
            let Ok(entries) = std::fs::read_dir(self.resolve_path(&path[..at])) else { continue };
            let mut names: Vec<String> = entries
                .filter_map(|entry| entry.ok().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file())))
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| std::path::Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case(&ext)))
                .collect();
            names.sort_by_cached_key(|name| name.to_uppercase());
            files.extend(names);
        }
        files
    }

    pub(crate) fn map_files(&self) -> Vec<String> {
        let ext = self.map_extension();
        let mut files: Vec<(&std::path::Path, String)> = self
            .loader
            .package_names()
            .filter_map(|name| self.loader.find(name))
            .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(&ext)))
            .filter_map(|path| Some((path.parent()?, path.file_name()?.to_str()?.to_owned())))
            .collect();
        files.sort_by_cached_key(|(folder, name)| (folder.to_path_buf(), name.to_uppercase()));
        files.into_iter().map(|(_, name)| name).collect()
    }
}

pub(crate) fn game_map(files: &[String], code: &str, previous: &str, dir: i32) -> String {
    let upper = code.to_uppercase();
    let mut maps: Vec<&str> = Vec::new();
    for name in files {
        let is_mp = name.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("MP"));
        let of_type = name.split_once('-').is_some_and(|(prefix, _)| prefix.contains(code) || prefix.contains(&upper));
        if is_mp && of_type && !maps.iter().any(|m| m.eq_ignore_ascii_case(name)) {
            maps.push(name);
        }
    }
    let Some(index) = maps.iter().position(|&m| m == previous) else { return maps.first().map_or_else(String::new, |m| (*m).to_owned()) };
    let next = index as i64 + i64::from(dir);
    let next = if next < 0 {
        maps.len() - 1
    } else if next >= maps.len() as i64 {
        0
    } else {
        next as usize
    };
    maps[next].to_owned()
}

fn next_particle_slot(index: i32, active: i32, slots: i32) -> (i32, i32) {
    let next = index + 1;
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

    fn emitter_vm(folder: &str) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId) {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let particles = package.class("ParticleEmitter", None);
        package.property(particles, "StartLocationOffset", PropertyType::Struct(vector), 0);
        package.property(particles, "Owner", PropertyType::Object, 0);
        package.property(particles, "Initialized", PropertyType::Bool, 0);
        for name in ["MaxParticles", "ActiveParticles", "ParticleIndex", "MaxActiveParticles"] {
            package.property(particles, name, PropertyType::Int, 0);
        }
        let dir = package.write_to_temp(folder).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", "ParticleEmitter").unwrap();
        let emitter = vm.new_object(class, None);
        (vm, emitter)
    }

    fn sent(vm: &Vm<std::sync::Arc<p2_package::Loader>>, command: fn(&ParticleCommand) -> bool) -> usize {
        vm.host.commands.iter().filter(|sent| matches!(sent, HostCommand::Particle(particle) if command(particle))).count()
    }

    fn spawns(vm: &Vm<std::sync::Arc<p2_package::Loader>>) -> usize {
        sent(vm, |command| matches!(command, ParticleCommand::Spawn { .. }))
    }

    fn slots(vm: &Vm<std::sync::Arc<p2_package::Loader>>, emitter: ObjectId) -> [i32; 3] {
        [classes::ParticleEmitter::ActiveParticles, classes::ParticleEmitter::ParticleIndex, classes::ParticleEmitter::MaxActiveParticles].map(|field| vm.store.read_or(emitter, field, -1))
    }

    #[test]
    fn a_forced_spawn_waits_for_the_owner_and_wraps_at_max_particles() {
        let (mut vm, emitter) = emitter_vm("strip-force-spawn");
        vm.store.set(emitter, classes::ParticleEmitter::MaxParticles, Value::Int(2));
        vm.emitter_native(group::Game::ForceSpawn, emitter, &[]);
        assert_eq!(spawns(&vm), 0, "no Emitter has ticked it yet");
        vm.store.set(emitter, classes::ParticleEmitter::Owner, Value::Object(Some(emitter)));
        for _ in 0..3 {
            vm.emitter_native(group::Game::ForceSpawn, emitter, &[]);
        }
        assert_eq!(spawns(&vm), 3);
        assert_eq!(slots(&vm, emitter)[..2], [2, 1]);
        vm.emitter_native(group::Game::SetMaxParticles, emitter, &[Value::Int(5)]);
        assert_eq!(slots(&vm, emitter), [0, 0, 5]);
        assert!(vm.store.read_or(emitter, classes::ParticleEmitter::Initialized, false));
        vm.emitter_native(group::Game::ForceSpawn, emitter, &[]);
        assert_eq!(spawns(&vm), 3, "the reset cleared the owner until the next tick");
    }

    #[test]
    fn a_length_spawn_stops_at_the_initialised_cap_and_wraps_its_slot() {
        let (mut vm, emitter) = emitter_vm("super-sprite-length");
        vm.store.set(emitter, classes::ParticleEmitter::MaxParticles, Value::Int(3));
        let (start, end) = (Vector::ZERO, Vector::new(100.0, 0.0, 0.0));
        vm.spawn_particle_length(emitter, start, end, 10.0);
        assert_eq!((spawns(&vm), sent(&vm, |command| matches!(command, ParticleCommand::KeepAlive(_)))), (0, 0), "nothing before the first initialisation");
        vm.store.set(emitter, classes::ParticleEmitter::Initialized, Value::Bool(true));
        vm.spawn_particle_length(emitter, start, end, 10.0);
        assert_eq!(spawns(&vm), LENGTH_SPAWN_LIMIT);
        assert_eq!(slots(&vm, emitter)[..2], [3, 2]);
        assert_eq!(sent(&vm, |command| matches!(command, ParticleCommand::KeepAlive(_))), 1);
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
    fn game_map_files_walk_the_map_paths_in_ini_order() {
        let root = std::env::temp_dir().join("p2-game-map-paths");
        for (folder, name) in [("A", "zeta.fuk"), ("A", "Alpha.fuk"), ("A", "notes.txt"), ("B", "beta.FUK")] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join(name), b"").unwrap();
        }
        let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let path = |folder: &str, pattern: &str| format!("Paths={}/{pattern}", root.join(folder).display());
        let system = format!("[Core.System]\n{}\n{}\n{}\n", path("B", "*.fuk"), path("A", "*.u"), path("A", "*.fuk"));
        vm.add_config("System", p2_package::Ini::parse(&system));
        assert_eq!(vm.game_map_files(), ["beta.FUK", "Alpha.fuk", "zeta.fuk"]);
    }
}
