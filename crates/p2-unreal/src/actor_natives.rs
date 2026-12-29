use std::path::PathBuf;

pub use p2_handoff::{FluidHit, HeadLoss, NEAR_CLIPPING_PLANE, PersonHit};
use p2_math::{Rotator, Vector};
use p2_package::Ini;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::config::ConfigFile;
use crate::enums::{EPhysics, FluidType};
use crate::native_id::group;
use crate::natives::{bool_arg, float_arg, given, int_arg, name_arg, object_arg, optional_float, rot3, set_out, str_arg, text_arg, vec3};
use crate::{BoneDirection, Error, HostCommand, Kind, LoaderRef, NameId, ObjectId, ParticleCommand, ProjectorEvent, Prop, Value, Vm};
use crate::classes;

const ENGINE: &str = "Engine";
const MOVIE_CLASS: &str = "Movie";
const MOVIE_PROPERTY: &str = "Movie";
const DEFAULT_MOVIE_FRAME_RATE: i32 = 30;

const CORE_SYSTEM: &str = "Core.System";
const CACHE_PATH_KEY: &str = "CachePath";
const CACHE_EXT_KEY: &str = "CacheExt";
const DEFAULT_CACHE_EXT: &str = ".uxx";
const PATHS_KEY: &str = "Paths";
const CACHE_INI: &str = "cache.ini";
const CACHE_SECTION: &str = "Cache";

const MAX_QUEUED: usize = 256;
const FLASHBANG_RADIUS: f32 = 255.0;
const FLUID_MAX_SIDE: i32 = 256;

fn lod_deleted(distance: f32, mesh: Option<ObjectId>, (d, m): (f32, Option<ObjectId>)) -> bool {
    (distance != 0.0 && d == distance) || (mesh.is_some() && m == mesh)
}

fn spawn_count(requested: i32, max: i32) -> i32 {
    requested.min(max).max(0)
}

fn queue<T>(queue: &mut Vec<T>, item: T) {
    if queue.len() >= MAX_QUEUED {
        queue.remove(0);
    }
    queue.push(item);
}

#[derive(Debug, Clone, Default, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "mirrors `UMovie`'s independent flags")]
pub struct MovieState {
    pub file: String,
    pub use_sound: bool,
    pub looping: bool,
    pub playing: bool,
    pub paused: bool,
    pub width: i32,
    pub height: i32,
    pub plays: u32,
    pub frame_rate: i32,
    pub needs_power_of_two: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidPling {
    pub surface: ObjectId,
    pub position: Vector,
    pub strength: f32,
    pub radius: f32,
}

const MOST_KEPT_FLUID_HITS: usize = 256;

fn fluid_hit(feeder: ObjectId, kind: FluidType, quantity: f32, args: &[Value; 6]) -> FluidHit {
    FluidHit { feeder, kind, at: vec3(args.get(3)), normal: vec3(args.get(4)), seconds: float_arg(args, 5), quantity }
}

const HEAD_BONE: &str = "male01 head";

#[derive(Debug, Default)]
pub struct ActorFx {
    projected: Vec<(ObjectId, ObjectId)>,
    abandoned: Vec<(ObjectId, f32)>,
    projected_sent: FxHashSet<ObjectId>,
    rendered: FxHashSet<ObjectId>,
    following: FxHashMap<ObjectId, ObjectId>,
    movies: FxHashMap<ObjectId, MovieState>,
    movie_textures: FxHashMap<ObjectId, ObjectId>,
    pub plings: Vec<FluidPling>,
    pub fluid_inits: Vec<ObjectId>,
    pub person_hits: Vec<PersonHit>,
    pub player_flash: Option<ObjectId>,
    pub heads_lost: Vec<HeadLoss>,
    pub fluid_hits: Vec<FluidHit>,
    pub(crate) emitters: crate::emitter::HostEmitters,
}

impl ActorFx {
    pub(crate) fn forget(&mut self, gone: &FxHashSet<ObjectId>) {
        self.projected.retain(|(projector, actor)| !gone.contains(projector) && !gone.contains(actor));
        self.abandoned.retain(|(actor, _)| !gone.contains(actor));
        self.rendered.retain(|projector| !gone.contains(projector));
        self.following.retain(|projector, actor| !gone.contains(projector) && !gone.contains(actor));
        self.movies.retain(|id, _| !gone.contains(id));
        self.movie_textures.retain(|texture, movie| !gone.contains(texture) && !gone.contains(movie));
        self.plings.clear();
        self.fluid_inits.retain(|surface| !gone.contains(surface));
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn release_hud_movies(&mut self, hud: ObjectId) {
        if !self.store.is_a(hud, Kind::HUD) {
            return;
        }
        let texture_movie = self.store.read_or(hud, classes::HUD::TextureMovie, None).and_then(|texture| self.store.read_or(texture, classes::MovieTexture::Movie, None));
        for movie in [self.store.read_or(hud, classes::HUD::Movie, None), texture_movie].into_iter().flatten() {
            self.actor_fx.movies.remove(&movie);
        }
    }

    pub(crate) fn max_active_particles(&self, emitter: ObjectId) -> i32 {
        if self.store.read_or(emitter, classes::ParticleEmitter::Initialized, false) { self.store.read_or(emitter, classes::ParticleEmitter::MaxParticles, 0) } else { 0 }
    }

    pub(crate) fn kill_emitter(&mut self, emitter: ObjectId) {
        for particles in self.store.object_list(emitter, classes::Emitter::Emitters) {
            self.store.set(particles, classes::ParticleEmitter::RespawnDeadParticles, Value::Bool(false));
            self.store.set(particles, classes::ParticleEmitter::ParticlesPerSecond, Value::Float(0.0));
            self.store.set(particles, classes::ParticleEmitter::InitialParticlesPerSecond, Value::Float(0.0));
            self.store.set(particles, classes::ParticleEmitter::AutoReset, Value::Bool(false));
            self.store.set(particles, classes::ParticleEmitter::AutoDestroy, Value::Bool(false));
            self.store.set(particles, classes::ParticleEmitter::KillPending, Value::Int(1));
        }
        self.store.set(emitter, classes::Emitter::AutoDestroy, Value::Bool(true));
        self.store.set(emitter, classes::Emitter::AutoReset, Value::Bool(false));
        self.host.commands.push(HostCommand::Particle(ParticleCommand::Kill(emitter)));
    }

    pub(crate) fn player_flash_count(&self, weapon: ObjectId) -> Option<u8> {
        let pawn = self.store.read_or(self.player()?, classes::Controller::Pawn, None)?;
        if self.store.read_or(pawn, classes::Pawn::Weapon, None) != Some(weapon) || self.store.read_or(weapon, classes::Weapon::bMeleeWeapon, false) {
            return None;
        }
        let ammo = self.store.read_or(weapon, classes::Weapon::AmmoType, None)?;
        self.store.read_or(ammo, classes::Ammunition::bInstantHit, false).then(|| self.store.read_or(weapon, classes::Weapon::FlashCount, 0))
    }

    pub(crate) fn fluid_hit_seen(&mut self, feeder: ObjectId, args: &[Value; 6]) {
        let Some(kind) = FluidType::from_byte(self.store.read_or(feeder, classes::Fluid::MyType, 0u8)).filter(|_| self.actor_fx.fluid_hits.len() < MOST_KEPT_FLUID_HITS) else {
            return;
        };
        let quantity = self.store.read_or(feeder, Prop::QuantityPerHit, 0.0);
        self.actor_fx.fluid_hits.push(fluid_hit(feeder, kind, quantity, args));
    }

    pub(crate) fn head_lost(&mut self, person: ObjectId) {
        if self.actor_fx.heads_lost.iter().any(|lost| lost.person == person) {
            return;
        }
        let Some(mesh) = self.skeletal_mesh(person).and_then(|mesh| self.posed_mesh(mesh)) else { return };
        let Some(head) = mesh.match_ref_bone(HEAD_BONE) else { return };
        let Some(&neck) = mesh.parents.get(head).filter(|&&neck| neck != head) else { return };
        self.actor_fx.heads_lost.push(HeadLoss { person, head, neck });
    }

    pub fn projector_actors(&mut self) -> Option<FxHashSet<ObjectId>> {
        self.prune_abandoned_projections();
        let actors: FxHashSet<ObjectId> = self
            .actor_fx
            .projected
            .iter()
            .filter(|&&(projector, actor)| !self.store.is_deleted(projector) && !self.store.is_deleted(actor))
            .map(|&(_, actor)| actor)
            .chain(self.actor_fx.abandoned.iter().map(|&(actor, _)| actor).filter(|&actor| !self.store.is_deleted(actor)))
            .collect();
        if actors == self.actor_fx.projected_sent {
            return None;
        }
        self.actor_fx.projected_sent.clone_from(&actors);
        Some(actors)
    }

    pub fn projector_follows(&self, projector: ObjectId) -> Option<ObjectId> {
        self.actor_fx.following.get(&projector).copied()
    }

    /// Our addition: retail leaves Karma props out (`bAcceptsProjectors` off) and decals where they were cast.
    pub(crate) fn moving_receiver(&self, actor: ObjectId) -> bool {
        self.store.is_a(actor, Kind::Mover) || self.store.is_a(actor, Kind::KActor) || self.store.physics_of(actor) == Some(EPhysics::Karma)
    }

    pub(crate) fn attach_static_meshes(&mut self, projector: ObjectId) {
        self.actor_fx.rendered.insert(projector);
        if self.store.get(projector, classes::Projector::bProjectStaticMesh) != Some(Value::Bool(true)) {
            return;
        }
        let Some(texture) = self.store.read_or(projector, classes::Projector::ProjTexture, None) else { return };
        let Some(frustum) = self.projector_frustum(projector, texture) else {
            self.diagnostics.log.push(format!("Projector texture {} has no size: it attaches to no actor", self.store.object(texture).path));
            return;
        };
        let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
        for vertex in frustum.vertices {
            min = [min[0].min(vertex.x), min[1].min(vertex.y)];
            max = [max[0].max(vertex.x), max[1].max(vertex.y)];
        }
        let name = |value: Option<Value>| match value {
            Some(Value::Name(name)) => name,
            _ => NameId::NONE,
        };
        let project_tag = name(self.store.get(projector, classes::Projector::ProjectTag));
        let nearby = self.colliders_near(min, max, 0.0);
        let attached: Vec<ObjectId> = nearby
            .iter()
            .map(|e| e.actor)
            .filter(|&actor| {
                actor != projector
                    && self.store.is_a(actor, Kind::Actor)
                    && !self.store.is_deleted(actor)
                    && attach_takes(
                        project_tag,
                        self.store.get(actor, classes::Actor::bAcceptsProjectors) == Some(Value::Bool(true)) || self.moving_receiver(actor),
                        name(self.store.get(actor, classes::Actor::Tag)),
                        self.store.read_or(actor, classes::Actor::StaticMesh, None).is_some(),
                    )
                    && self.shapes_overlap(projector, actor)
            })
            .collect();
        self.give_entries(nearby);
        let location = self.store.vector(projector, classes::Actor::Location);
        let follows = attached.iter().copied().find(|&actor| {
            self.moving_receiver(actor) && {
                let (center, extent) = self.encroach_box(actor);
                on_receiver(location, center, extent)
            }
        });
        for &actor in &attached {
            if !self.actor_fx.projected.contains(&(projector, actor)) {
                self.actor_fx.projected.push((projector, actor));
            }
        }
        match follows {
            Some(receiver) => {
                self.actor_fx.following.insert(projector, receiver);
            }
            None => {
                self.actor_fx.following.remove(&projector);
            }
        }
    }

    pub(crate) fn attach_projector(&mut self, projector: ObjectId) {
        self.attach_static_meshes(projector);
        self.host.commands.push(HostCommand::Projector(ProjectorEvent::Attach(projector)));
    }

    pub(crate) fn detach_projector(&mut self, projector: ObjectId) {
        self.detach_projected_actors(projector);
        self.host.commands.push(HostCommand::Projector(ProjectorEvent::Detach(projector)));
    }

    pub(crate) fn reinit_fluid_surface(&mut self, surface: ObjectId) {
        for side in [classes::FluidSurfaceInfo::FluidXSize, classes::FluidSurfaceInfo::FluidYSize] {
            let size = self.store.read_or(surface, side, 0);
            self.store.set(surface, side, Value::Int(size.clamp(0, FLUID_MAX_SIDE)));
        }
        self.actor_fx.fluid_inits.push(surface);
    }

    pub(crate) fn detach_projected_actors(&mut self, projector: ObjectId) {
        self.actor_fx.projected.retain(|&(p, _)| p != projector);
        self.actor_fx.following.remove(&projector);
        self.actor_fx.rendered.remove(&projector);
    }

    pub(crate) fn abandon_projected_actors(&mut self, projector: ObjectId, lifetime: f32) {
        let end = if lifetime == 0.0 { f32::INFINITY } else { self.level_seconds() + lifetime };
        let kept = self.actor_fx.projected.extract_if(.., |&mut (p, _)| p == projector).map(|(_, actor)| (actor, end));
        self.actor_fx.abandoned.extend(kept);
        self.actor_fx.following.remove(&projector);
        self.actor_fx.rendered.remove(&projector);
    }

    fn prune_abandoned_projections(&mut self) {
        let now = self.level_seconds();
        self.actor_fx.abandoned.retain(|&(_, end)| now < end);
    }

    fn level_seconds(&self) -> f32 {
        self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0))
    }

    fn copied_path(&self, path: &str) -> Option<PathBuf> {
        p2_package::mirrored_path(self.loader.system_dir(), self.config_files().copies_dir.as_ref()?, path)
    }

    fn cache_ini(&self, cache: &str) -> Option<Ini> {
        let copy = self.copied_path(cache).map(|dir| dir.join(CACHE_INI)).filter(|file| file.is_file());
        Ini::read(copy.unwrap_or_else(|| self.resolve_path(cache).join(CACHE_INI))).ok()
    }

    /// Ours copies where retail moves: the install's cached file stays, its entry blanked in our copy of the list.
    fn move_cache_entry(&self, guid: &str, new_name: &str) -> Option<()> {
        let cache = self.config_value(ConfigFile::System, CORE_SYSTEM, CACHE_PATH_KEY)?;
        let mut ini = self.cache_ini(&cache)?;
        let original = ini.get(CACHE_SECTION, guid)?.to_owned();
        let name = if new_name.is_empty() { original.as_str() } else { new_name };
        let name = name.rsplit(['/', '\\', ':']).next().unwrap_or(name);
        let extension = &name[name.rfind('.')?..];
        let ends_with_extension = |path: &&str| path.len().checked_sub(extension.len()).and_then(|at| path.get(at..)).is_some_and(|end| end.eq_ignore_ascii_case(extension));
        let search = self.config_values(ConfigFile::System, CORE_SYSTEM, PATHS_KEY).find(ends_with_extension)?;
        let folder = search.rfind(['/', '\\', ':']).map_or("", |at| &search[..=at]);
        let cache_ext = self.config_value(ConfigFile::System, CORE_SYSTEM, CACHE_EXT_KEY).unwrap_or_else(|| DEFAULT_CACHE_EXT.to_owned());
        let file = format!("{guid}{cache_ext}");
        let (copied_cache, target) = (self.copied_path(&cache)?, self.copied_path(&format!("{folder}{name}"))?);
        let source = Some(copied_cache.join(&file)).filter(|copied| copied.is_file()).unwrap_or_else(|| self.resolve_path(&cache).join(&file));
        std::fs::create_dir_all(target.parent()?).ok()?;
        std::fs::copy(source, target).ok()?;
        ini.set(CACHE_SECTION, guid, "");
        std::fs::create_dir_all(&copied_cache).ok()?;
        std::fs::write(copied_cache.join(CACHE_INI), p2_package::file_bytes(&ini.to_text())).ok()
    }

    pub(crate) fn construct_hud_movies(&mut self, hud: ObjectId) -> Result<(), Error> {
        let movie_class = self.find_class(ENGINE, MOVIE_CLASS)?;
        let texture_class = self.find_class(ENGINE, "MovieTexture")?;
        let movie = self.new_object(movie_class, None);
        self.store.set(hud, MOVIE_PROPERTY, Value::Object(Some(movie)));
        let texture = self.new_object(texture_class, None);
        let texture_movie = self.new_object(movie_class, None);
        self.store.set(texture, MOVIE_PROPERTY, Value::Object(Some(texture_movie)));
        self.store.set(hud, classes::HUD::TextureMovie, Value::Object(Some(texture)));
        Ok(())
    }

    pub fn movie(&self, movie: ObjectId) -> Option<&MovieState> {
        self.actor_fx.movies.get(&movie)
    }

    pub fn set_movie_status(&mut self, movie: ObjectId, width: i32, height: i32, playing: bool) {
        let state = self.actor_fx.movies.entry(movie).or_default();
        (state.width, state.height, state.playing) = (width, height, playing);
    }

    pub fn movie_textures(&self) -> impl Iterator<Item = (ObjectId, ObjectId)> + '_ {
        self.actor_fx.movie_textures.iter().map(|(&texture, &movie)| (texture, movie))
    }

    pub(crate) fn actor_native(&mut self, native: group::Actor, this: ObjectId, args: &mut [Value], mut outputs: crate::interp::NativeOutputs<'_>) -> Result<Option<Value>, Error> {
        let unknown = || Error::unknown_native(native);
        let value = match native {
            group::Actor::AttachActor | group::Actor::DetachActor if self.store.is_a(this, Kind::Projector) => {
                if let Some(actor) = object_arg(args, 0).filter(|_| native == group::Actor::DetachActor || self.actor_fx.rendered.contains(&this)) {
                    if native == group::Actor::AttachActor {
                        self.prune_abandoned_projections();
                    }
                    let weapon = if self.store.is_a(actor, Kind::Pawn) { self.store.read_or(actor, classes::Pawn::Weapon, None) } else { None };
                    for target in std::iter::once(actor).chain(weapon) {
                        if native == group::Actor::DetachActor {
                            self.actor_fx.projected.retain(|&pair| pair != (this, target));
                        } else if !self.actor_fx.projected.contains(&(this, target)) {
                            self.actor_fx.projected.push((this, target));
                        }
                    }
                }
                return Ok(None);
            }
            group::Actor::Kill if self.store.is_a(this, Kind::Emitter) => {
                self.kill_emitter(this);
                return Ok(None);
            }
            group::Actor::SpawnParticle if self.store.is_a(this, self.script.lookups.class_names.particle_emitter) => {
                let max = self.max_active_particles(this);
                let amount = spawn_count(int_arg(args, 0), max);
                let offset = self.store.vector(this, classes::ParticleEmitter::StartLocationOffset);
                for _ in 0..amount {
                    self.host.commands.push(HostCommand::Particle(ParticleCommand::Spawn { emitter: this, offset, line: None }));
                }
                if amount > 0 {
                    let active = self.store.read_or(this, classes::ParticleEmitter::ActiveParticles, 0);
                    self.store.set(this, classes::ParticleEmitter::ActiveParticles, Value::Int((active + amount).min(max)));
                }
                return Ok(None);
            }
            group::Actor::Pling if self.store.is_a(this, self.script.lookups.class_names.fluid_surface_info) => {
                let pling = FluidPling { surface: this, position: vec3(args.first()), strength: float_arg(args, 1), radius: float_arg(args, 2) };
                queue(&mut self.actor_fx.plings, pling);
                return Ok(None);
            }
            group::Actor::GetCameraLocation if self.store.is_a(this, self.script.lookups.class_names.canvas) => {
                outputs.publish(self, 0, Value::Vector(Vector::ZERO));
                outputs.publish(self, 1, Value::Rotator(Rotator::ZERO));
                let player = self.store.read_or(this, classes::Canvas::Viewport, None)
                    .and_then(|viewport| self.store.read_or(viewport, classes::Player::Actor, None));
                let (_, location, rotation) = if let Some(player) = player {
                    let start = (None, self.store.vector(player, classes::Actor::Location), self.store.rotator_of(player, classes::Actor::Rotation));
                    outputs.publish(self, 0, Value::Vector(start.1));
                    outputs.publish(self, 1, Value::Rotator(start.2));
                    let view = self.calc_view(player, start)?.unwrap_or(start);
                    outputs.publish(self, 0, Value::Vector(view.1));
                    outputs.publish(self, 1, Value::Rotator(view.2));
                    view
                } else {
                    (None, Vector::ZERO, Rotator::ZERO)
                };
                set_out(args, 0, Value::Vector(location));
                set_out(args, 1, Value::Rotator(rotation));
                return Ok(None);
            }
            group::Actor::ScreenToWorld => {
                let Vector { x, y, .. } = vec3(args.first());
                let (_, rotation) = self.camera();
                let fov = self.player_fov().unwrap_or(crate::DEFAULT_FOV);
                let (width, height) = self.media.canvas.object.map_or((0, 0), |c| (self.store.read_or(c, classes::Canvas::SizeX, 0), self.store.read_or(c, classes::Canvas::SizeY, 0)));
                Value::Vector(screen_to_near_plane([x, y], [width as f32, height as f32], fov, rotation))
            }
            group::Actor::PlayFlashbangSound => {
                if let Some(sound) = object_arg(args, 0) {
                    let volume = self.audio().sound_volume.clamp(0.0, 1.0);
                    let sound = self.store.object(sound).path.clone();
                    let played = crate::PlayedSound { actor: Some(this), sound, slot: 0, volume, radius: FLASHBANG_RADIUS, pitch: 1.0, attenuate: false, no_override: false, allow_pause: true, occlusion: crate::ESoundOcclusion::None, flashbang: Some(float_arg(args, 1).max(0.0)), location: None, max_priority: false, in_scene: self.sound_in_scene(Some(this)), place: crate::SoundPlace::FollowsActor };
                    self.subtitle_insert_sound(played.actor, &played.sound);
                    self.host.commands.push(HostCommand::Sound(played));
                }
                return Ok(None);
            }
            group::Actor::GetCacheEntry => {
                let entry = usize::try_from(int_arg(args, 0)).ok().and_then(|n| {
                    let ini = self.cache_ini(&self.config_value(ConfigFile::System, CORE_SYSTEM, CACHE_PATH_KEY)?)?;
                    ini.section(CACHE_SECTION).iter().filter(|(_, file)| !file.is_empty()).nth(n).cloned()
                });
                let found = entry.is_some();
                let (guid, file) = entry.unwrap_or_default();
                set_out(args, 1, Value::Str(guid.into()));
                set_out(args, 2, Value::Str(file.into()));
                Value::Bool(found)
            }
            group::Actor::MoveCacheEntry => Value::Bool(self.move_cache_entry(str_arg(args, 0), str_arg(args, 1)).is_some()),
            group::Actor::AddSpawnProperty => {
                for (field, n) in [(classes::Actor::SpawnPropertyText, 0), (classes::Actor::SpawnPropertyValue, 1)] {
                    let mut list = match self.store.get(this, field) {
                        Some(Value::Array(list)) => list,
                        _ => Vec::new(),
                    };
                    list.push(Value::Str(str_arg(args, n).into()));
                    self.store.set(this, field, Value::Array(list));
                }
                return Ok(None);
            }
            // Retail ships no code for DrawColoredText and ReplaceTexture, so a call is a fatal script error there.
            group::Actor::GraphData | group::Actor::DrawColoredText | group::Actor::ReplaceTexture => return Ok(None),
            _ => return Err(unknown()),
        };
        Ok(Some(value))
    }

    pub(crate) fn bone_native(&mut self, native: group::Bone, this: ObjectId, args: &[Value]) -> Option<Value> {
        match native {
            group::Bone::SetBoneRotation => {
                let turn = if given(args, 1) { rot3(args.get(1)) } else { Rotator::ZERO };
                let (space, alpha) = (int_arg(args, 2), optional_float(args, 3, 1.0));
                self.set_bone_rotation(this, name_arg(args, 0), turn, space, alpha);
            }
            group::Bone::SetBoneLocation => {
                let location = if given(args, 1) { vec3(args.get(1)) } else { Vector::ZERO };
                let alpha = optional_float(args, 2, 0.0);
                if let Some(entry) = self.bone_control(this, name_arg(args, 0)) {
                    (entry.location, entry.location_alpha) = (location, alpha);
                }
            }
            group::Bone::SetBoneDirection => {
                let turn = rot3(args.get(1));
                let translation = if given(args, 2) { vec3(args.get(2)) } else { Vector::ZERO };
                let alpha = optional_float(args, 3, 1.0);
                self.set_bone_direction(this, BoneDirection { bone: name_arg(args, 0), turn, translation, alpha });
            }
        }
        None
    }

    pub fn static_mesh_lods(&self, actor: ObjectId) -> Vec<(f32, Option<ObjectId>)> {
        let Some(Value::Array(entries)) = self.store.get(actor, classes::Actor::StaticMeshLOD) else { return Vec::new() };
        entries
            .iter()
            .filter_map(|entry| match entry {
                Value::Struct(members) => match members.as_slice() {
                    [Value::Float(distance), Value::Object(mesh), ..] => Some((*distance, *mesh)),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    pub(crate) fn lod_native(&mut self, native: group::Lod, this: ObjectId, args: &[Value]) -> Option<Value> {
        let (distance, mesh) = (float_arg(args, 0), object_arg(args, 1));
        let before = self.static_mesh_lods(this);
        let mut lods = before.clone();
        match native {
            group::Lod::SetLodStaticMesh => match lods.iter_mut().find(|(d, _)| *d == distance) {
                Some(entry) => entry.1 = mesh,
                None => lods.push((distance, mesh)),
            },
            group::Lod::ClearLodStaticMesh => lods.clear(),
            group::Lod::DeleteLodStaticMesh => lods.retain(|&entry| !lod_deleted(distance, mesh, entry)),
        }
        let deleted = before.len().saturating_sub(lods.len());
        if lods != before {
            let entries = lods.into_iter().map(|(distance, mesh)| Value::Struct(vec![Value::Float(distance), Value::Object(mesh)])).collect();
            self.store.set(this, classes::Actor::StaticMeshLOD, Value::Array(entries));
        }
        (native == group::Lod::DeleteLodStaticMesh).then_some(Value::Int(deleted as i32))
    }

    pub(crate) fn karma_state_native(&mut self, native: group::KarmaState, this: ObjectId, args: &mut [Value]) -> Option<Value> {
        match native {
            group::KarmaState::KSetCOMOffset | group::KarmaState::KSetInertiaTensor => {
                let params = self.store.read_or(this, classes::Actor::KParams, None).filter(|&k| self.store.is_a(k, Kind::KarmaParamsRBFull))?;
                if native == group::KarmaState::KSetCOMOffset {
                    self.store.set_vector(params, classes::KarmaParamsRBFull::KCOMOffset, vec3(args.first()));
                } else {
                    for (i, x) in [vec3(args.first()), vec3(args.get(1))].into_iter().flat_map(<[f32; 3]>::from).enumerate() {
                        self.store.set_element(params, classes::KarmaParamsRBFull::KInertiaTensor, i, Value::Float(x));
                    }
                }
                self.karma_refresh_inertia(this);
            }
            group::KarmaState::KGetCOMOffset => {
                if let Some((_, com_offset)) = self.karma_mass_frame(this) {
                    set_out(args, 0, Value::Vector(com_offset));
                }
            }
            group::KarmaState::KGetInertiaTensor => {
                // Retail fills the first vector with elements 3-5 and the second with 0-2, the reverse of KSetInertiaTensor.
                if let Some((t, _)) = self.karma_mass_frame(this) {
                    set_out(args, 0, Value::Vector(Vector::new(t[3], t[4], t[5])));
                    set_out(args, 1, Value::Vector(Vector::new(t[0], t[1], t[2])));
                }
            }
            group::KarmaState::KGetConstraintForce => {
                if let Some([force, _]) = self.karma_joint_load(this) {
                    set_out(args, 0, Value::Vector(force));
                }
            }
            group::KarmaState::KGetConstraintTorque => {
                if let Some([_, torque]) = self.karma_joint_load(this) {
                    set_out(args, 0, Value::Vector(torque));
                }
            }
            group::KarmaState::KUpdateConstraintParams => self.karma_update_joint(this),
        }
        None
    }

    pub(crate) fn movie_native(&mut self, native: group::Movie, this: ObjectId, args: &[Value]) -> Result<Option<Value>, Error> {
        if native != group::Movie::InitializeMovie && !self.store.is_a(this, Kind::Movie) {
            return Err(Error::unknown_native(native));
        }
        let value = match native {
            group::Movie::Play => {
                let previous = self.actor_fx.movies.get(&this).map_or((0, 0, 0), |m| (m.width, m.height, m.plays));
                let state = MovieState {
                    file: text_arg(args, 0),
                    use_sound: bool_arg(args, 1),
                    looping: bool_arg(args, 2),
                    playing: true,
                    paused: false,
                    width: previous.0,
                    height: previous.1,
                    plays: previous.2.wrapping_add(1),
                    frame_rate: if given(args, 3) { int_arg(args, 3) } else { DEFAULT_MOVIE_FRAME_RATE },
                    needs_power_of_two: false,
                };
                self.actor_fx.movies.insert(this, state);
                return Ok(None);
            }
            group::Movie::StopNow | group::Movie::StopAtEnd | group::Movie::Pause => {
                if let Some(movie) = self.actor_fx.movies.get_mut(&this) {
                    match native {
                        group::Movie::StopNow => movie.playing = false,
                        group::Movie::StopAtEnd => movie.looping = false,
                        _ => movie.paused = bool_arg(args, 0),
                    }
                }
                return Ok(None);
            }
            group::Movie::IsPlaying => Value::Bool(self.actor_fx.movies.get(&this).is_some_and(|m| m.playing)),
            group::Movie::IsPaused => Value::Bool(self.actor_fx.movies.get(&this).is_some_and(|m| m.paused)),
            group::Movie::GetWidth => Value::Int(self.actor_fx.movies.get(&this).map_or(0, |m| m.width)),
            group::Movie::GetHeight => Value::Int(self.actor_fx.movies.get(&this).map_or(0, |m| m.height)),
            group::Movie::InitializeMovie => {
                let movie = match self.store.read_or(this, classes::MovieTexture::Movie, None) {
                    Some(movie) => movie,
                    None => {
                        let class = self.find_class(ENGINE, MOVIE_CLASS)?;
                        let movie = self.new_object(class, None);
                        self.store.set(this, classes::MovieTexture::Movie, Value::Object(Some(movie)));
                        movie
                    }
                };
                let file = match self.store.get(this, classes::MovieTexture::MovieFilename) {
                    Some(Value::Str(file)) => file.to_string(),
                    _ => String::new(),
                };
                let previous = self.actor_fx.movies.get(&movie).map_or(0, |m| m.plays);
                let playing = !file.is_empty();
                let plays = if playing { previous.wrapping_add(1) } else { previous };
                let frame_rate = self.store.read_or(this, classes::MovieTexture::FrameRate, 0);
                self.actor_fx.movies.insert(movie, MovieState { file, looping: true, playing, plays, frame_rate, needs_power_of_two: true, ..MovieState::default() });
                self.actor_fx.movie_textures.insert(this, movie);
                return Ok(None);
            }
        };
        Ok(Some(value))
    }

    fn camera(&mut self) -> (Vector, Rotator) {
        match self.player_view() {
            Ok(Some(view)) => (view.location, view.rotation),
            _ => (Vector::ZERO, [0; 3].into()),
        }
    }
}

fn attach_takes(project_tag: NameId, accepts: bool, tag: NameId, has_static_mesh: bool) -> bool {
    accepts && has_static_mesh && (project_tag == NameId::NONE || project_tag == tag)
}

const ON_SURFACE: f32 = 8.0;

fn on_receiver(location: Vector, center: Vector, extent: Vector) -> bool {
    (0..3).all(|i| (location[i] - center[i]).abs() <= extent[i] + ON_SURFACE)
}

fn screen_to_near_plane(pixel: [f32; 2], size: [f32; 2], fov: f32, rotation: Rotator) -> Vector {
    let [forward, right, up] = rotation.axes();
    let half = (fov.to_radians() / 2.0).tan();
    let (nx, ny) = if size[0] > 0.0 && size[1] > 0.0 {
        ((pixel[0] / size[0] * 2.0 - 1.0) * half, (1.0 - pixel[1] / size[1] * 2.0) * half * size[1] / size[0])
    } else {
        (0.0, 0.0)
    };
    [0, 1, 2].map(|i| (forward[i] + right[i] * nx + up[i] * ny) * NEAR_CLIPPING_PLANE).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_custom_weapons_flash_needs_a_changed_count_and_the_players_instant_hit_ammo() {
        use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};
        let mut package = PackageBuilder::new("Fixture");
        let controller = package.class("PlayerController", None);
        package.property(controller, "Pawn", PropertyType::Object, 0);
        let pawn = package.class("Pawn", None);
        package.property(pawn, "Weapon", PropertyType::Object, 0);
        let ammo = package.class("Ammunition", None);
        package.property(ammo, "bInstantHit", PropertyType::Bool, 0);
        let weapon = package.class("Weapon", None);
        package.property(weapon, "AmmoType", PropertyType::Object, 0);
        package.property(weapon, "bMeleeWeapon", PropertyType::Bool, 0);
        let count = package.property(weapon, "FlashCount", PropertyType::Byte, 0);
        let flash = package.function(weapon, "IncrementFlashCount", 0);
        let body = Script::new().token(Token::Let).token(Token::InstanceVariable).object(count).token(Token::ByteConst).byte(1);
        package.script(flash, body.token(Token::Return).token(Token::Nothing));
        package.class("CustomCarbine", Some(weapon));
        let dir = package.write_to_temp("weapon-flash").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let [controller, pawn, ammo, weapon, other] = ["PlayerController", "Pawn", "Ammunition", "CustomCarbine", "CustomCarbine"].map(|name| {
            let class = vm.find_class("Fixture", name).unwrap();
            vm.new_object(class, None)
        });
        vm.set_player(controller).unwrap();
        vm.store.set(controller, classes::Controller::Pawn, Value::Object(Some(pawn)));
        vm.store.set(pawn, classes::Pawn::Weapon, Value::Object(Some(weapon)));
        for gun in [weapon, other] {
            vm.store.set(gun, classes::Weapon::AmmoType, Value::Object(Some(ammo)));
        }
        vm.event(weapon, "IncrementFlashCount", []).unwrap();
        assert_eq!(vm.actor_fx.player_flash, None);
        vm.store.set(ammo, classes::Ammunition::bInstantHit, Value::Bool(true));
        vm.event(other, "IncrementFlashCount", []).unwrap();
        assert_eq!(vm.actor_fx.player_flash, None);
        vm.store.set(weapon, classes::Weapon::FlashCount, Value::Byte(0));
        vm.event(weapon, "IncrementFlashCount", []).unwrap();
        assert_eq!(vm.actor_fx.player_flash.take(), Some(weapon));
        vm.event(weapon, "IncrementFlashCount", []).unwrap();
        assert_eq!(vm.actor_fx.player_flash, None);
        vm.store.set(weapon, classes::Weapon::FlashCount, Value::Byte(0));
        vm.store.set(weapon, classes::Weapon::bMeleeWeapon, Value::Bool(true));
        vm.event(weapon, "IncrementFlashCount", []).unwrap();
        assert_eq!(vm.actor_fx.player_flash, None);
    }

    #[test]
    fn a_cache_entry_moves_into_our_copies_and_never_changes_the_install() {
        let root = crate::test_dir::TestDir::new("cache-move");
        let (system, cache, copies) = (root.join("System"), root.join("Cache"), root.join("Copies"));
        for dir in [&system, &cache, &copies] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let list = "[Cache]\nABC=Town.fuk\n";
        std::fs::write(cache.join(CACHE_INI), list).unwrap();
        std::fs::write(cache.join("ABC.uxx"), b"map").unwrap();
        let loader = p2_package::Loader::new(&system, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.set_config_files(crate::ConfigFiles { copies_dir: Some(copies.clone()), ..crate::ConfigFiles::default() });
        vm.add_config("System", Ini::parse("[Core.System]\nCachePath=../Cache\nPaths=../Maps/*.fuk\n"));
        assert_eq!(vm.move_cache_entry("ABC", ""), Some(()));
        assert_eq!(std::fs::read(copies.join("Maps/Town.fuk")).unwrap(), b"map");
        assert_eq!((std::fs::read_to_string(cache.join(CACHE_INI)).unwrap(), std::fs::read(cache.join("ABC.uxx")).unwrap()), (list.to_owned(), b"map".to_vec()));
        assert!(!root.join("Maps").exists());
        assert_eq!(vm.cache_ini("../Cache").and_then(|ini| ini.get(CACHE_SECTION, "ABC").map(str::to_owned)).as_deref(), Some(""));
        assert_eq!(vm.move_cache_entry("ABC", ""), None);
    }

    #[test]
    fn a_particle_spawn_is_clamped_to_the_emitter_size() {
        assert_eq!(spawn_count(5, 3), 3);
        assert_eq!(spawn_count(2, 3), 2);
        assert_eq!(spawn_count(-4, 3), 0);
        assert_eq!(spawn_count(4, -1), 0);
        assert_eq!(spawn_count(5000, 4096), 4096);
    }

    #[test]
    fn a_lod_entry_is_deleted_by_distance_or_by_mesh() {
        let (a, b) = (Some(ObjectId::from_index(1)), Some(ObjectId::from_index(2)));
        assert!(!lod_deleted(0.0, None, (0.0, a)));
        assert!(lod_deleted(500.0, None, (500.0, a)));
        assert!(!lod_deleted(500.0, None, (800.0, a)));
        assert!(lod_deleted(800.0, b, (500.0, b)));
        assert!(lod_deleted(500.0, b, (500.0, a)));
        assert!(!lod_deleted(0.0, b, (0.0, a)));
    }

    fn one_class_vm(folder: &str, class: &str, build: impl FnOnce(&mut p2_test_package::PackageBuilder, i32)) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId) {
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let declared = package.class(class, None);
        build(&mut package, declared);
        let dir = package.write_to_temp(folder).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", class).unwrap();
        let object = vm.new_object(class, None);
        vm.store.next_stamp();
        (vm, object)
    }

    #[test]
    fn lod_natives_edit_the_actors_own_list_and_mark_it_drawn() {
        use p2_test_package::PropertyType;
        let (mut vm, actor) = one_class_vm("lod-natives-list", "Actor", |package, actor| {
            let lod = package.struct_type("LodSM");
            package.property(lod, "Distance", PropertyType::Float, 0);
            package.property(lod, "StaticMesh", PropertyType::Object, 0);
            package.array_property(actor, "StaticMeshLOD", PropertyType::Struct(lod), 0);
        });
        let (far, near) = (Some(vm.stub("Meshes.Far", "StaticMesh")), Some(vm.stub("Meshes.Near", "StaticMesh")));
        let lod = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, native: group::Lod, distance: f32, mesh: Option<ObjectId>| {
            vm.lod_native(native, actor, &[Value::Float(distance), Value::Object(mesh)])
        };
        lod(&mut vm, group::Lod::SetLodStaticMesh, 500.0, far);
        lod(&mut vm, group::Lod::SetLodStaticMesh, 800.0, far);
        lod(&mut vm, group::Lod::SetLodStaticMesh, 500.0, near);
        assert_eq!(vm.static_mesh_lods(actor), [(500.0, near), (800.0, far)]);
        assert_eq!(vm.store.object(actor).drawn(), vm.store.stamp());
        vm.store.next_stamp();
        assert_eq!(lod(&mut vm, group::Lod::DeleteLodStaticMesh, 300.0, None), Some(Value::Int(0)));
        assert!(vm.store.object(actor).drawn() < vm.store.stamp());
        assert_eq!(lod(&mut vm, group::Lod::DeleteLodStaticMesh, 0.0, far), Some(Value::Int(1)));
        lod(&mut vm, group::Lod::ClearLodStaticMesh, 0.0, None);
        assert!(vm.static_mesh_lods(actor).is_empty());
    }

    #[test]
    fn a_particle_emitter_spawns_nothing_before_its_first_tick() {
        use p2_test_package::PropertyType;
        let (mut vm, emitter) = one_class_vm("particle-spawn-before-tick", "ParticleEmitter", |package, particles| {
            let vector = package.struct_type("Vector");
            for member in ["X", "Y", "Z"] {
                package.property(vector, member, PropertyType::Float, 0);
            }
            package.property(particles, "StartLocationOffset", PropertyType::Struct(vector), 0);
            package.property(particles, "Initialized", PropertyType::Bool, 0);
            for name in ["MaxParticles", "ActiveParticles"] {
                package.property(particles, name, PropertyType::Int, 0);
            }
        });
        vm.store.set(emitter, classes::ParticleEmitter::MaxParticles, Value::Int(10));
        let spawned = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>| {
            vm.actor_native(group::Actor::SpawnParticle, emitter, &mut [Value::Int(3)], crate::interp::NativeOutputs::default()).unwrap();
            vm.store.read_or(emitter, classes::ParticleEmitter::ActiveParticles, -1)
        };
        assert_eq!(spawned(&mut vm), 0);
        vm.store.set(emitter, classes::ParticleEmitter::Initialized, Value::Bool(true));
        assert_eq!(spawned(&mut vm), 3);
    }

    #[test]
    fn a_fluid_hit_is_where_the_script_says_the_ground_was() {
        let at = |x: f32| Value::Vector(Vector::new(x, 2.0, 3.0));
        let args = [at(10.0), at(20.0), at(30.0), at(40.0), Value::Vector(Vector::new(0.0, 0.0, 1.0)), Value::Float(0.25)];
        let hit = fluid_hit(ObjectId(9), FluidType::Urine, 0.5, &args);
        let expected = FluidHit { feeder: ObjectId(9), kind: FluidType::Urine, at: Vector::new(40.0, 2.0, 3.0), normal: Vector::new(0.0, 0.0, 1.0), seconds: 0.25, quantity: 0.5 };
        assert_eq!(hit, expected);
    }

    #[test]
    fn attach_takes_accepting_static_meshes_with_the_tag() {
        let (tag, other) = (NameId(7), NameId(8));
        assert!(attach_takes(NameId::NONE, true, other, true));
        assert!(attach_takes(tag, true, tag, true));
        assert!(!attach_takes(tag, true, other, true));
        assert!(!attach_takes(NameId::NONE, false, other, true));
        assert!(!attach_takes(NameId::NONE, true, other, false));
    }

    #[test]
    fn a_splat_on_a_door_face_is_on_the_door() {
        let (center, extent) = (Vector::new(100.0, 0.0, 50.0), Vector::new(4.0, 32.0, 50.0));
        assert!(on_receiver(Vector::new(104.0, 10.0, 60.0), center, extent));
        assert!(on_receiver(Vector::new(110.0, 10.0, 60.0), center, extent));
        assert!(!on_receiver(Vector::new(120.0, 10.0, 60.0), center, extent));
        assert!(!on_receiver(Vector::new(100.0, 50.0, 60.0), center, extent));
    }

    #[test]
    fn an_abandoned_projection_ends_at_once_for_a_negative_lifetime_and_never_for_zero() {
        let loader = p2_package::Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let (projector, actor) = (ObjectId::from_index(1), ObjectId::from_index(2));
        for (lifetime, kept) in [(-1.0, false), (0.0, true), (5.0, true)] {
            vm.actor_fx.projected.push((projector, actor));
            vm.abandon_projected_actors(projector, lifetime);
            vm.prune_abandoned_projections();
            assert_eq!(vm.actor_fx.abandoned.iter().any(|&(held, _)| held == actor), kept, "{lifetime}");
            vm.actor_fx.abandoned.clear();
        }
    }

    #[test]
    fn centre_is_the_near_plane_straight_ahead() {
        let d = screen_to_near_plane([320.0, 240.0], [640.0, 480.0], 90.0, [0; 3].into());
        assert!((d[0] - NEAR_CLIPPING_PLANE).abs() < 1e-5 && d[1].abs() < 1e-5 && d[2].abs() < 1e-5);
    }

    #[test]
    fn right_edge_at_ninety_degrees_is_forty_five_degrees_right_on_the_near_plane() {
        let d = screen_to_near_plane([640.0, 240.0], [640.0, 480.0], 90.0, [0; 3].into());
        assert!((d[0] - NEAR_CLIPPING_PLANE).abs() < 1e-5 && (d[0] - d[1]).abs() < 1e-5 && d[2].abs() < 1e-5);
    }

    fn karma_params_vm(folder: &str) -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId, ObjectId, ObjectId) {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let actor = package.class("Actor", None);
        package.property(actor, "KParams", PropertyType::Object, 0);
        package.property(actor, "DrawScale", PropertyType::Float, 0);
        let collision = package.class("KarmaParamsCollision", None);
        let params = package.class("KarmaParams", Some(collision));
        for name in ["KMass", "KLinearDamping", "KAngularDamping"] {
            package.property(params, name, PropertyType::Float, 0);
        }
        let full = package.class("KarmaParamsRBFull", Some(params));
        package.property(full, "KCOMOffset", PropertyType::Struct(vector), 0);
        let dir = package.write_to_temp(folder).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let [actor, params, full] = ["Actor", "KarmaParams", "KarmaParamsRBFull"].map(|name| {
            let class = vm.find_class("Fixture", name).unwrap();
            vm.new_object(class, None)
        });
        vm.store.set(actor, classes::Actor::DrawScale, Value::Float(2.0));
        (vm, actor, params, full)
    }

    #[test]
    fn k_set_com_offset_moves_an_rbfull_centre_of_mass_and_skips_plain_params() {
        let (mut vm, actor, plain, full) = karma_params_vm("karma-rbfull-com");
        let offset = Vector::new(1.0, -2.0, 0.5);
        vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(full)));
        vm.karma_state_native(group::KarmaState::KSetCOMOffset, actor, &mut [Value::Vector(offset)]);
        let mut out = [Value::Vector(Vector::ZERO)];
        vm.karma_state_native(group::KarmaState::KGetCOMOffset, actor, &mut out);
        assert!(matches!(out[0], Value::Vector(v) if v == offset));
        assert_eq!(vm.karma_inertia(actor).1, offset * 2.0 * p2_physics::UNITS_PER_METER);

        vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(plain)));
        vm.karma_state_native(group::KarmaState::KSetCOMOffset, actor, &mut [Value::Vector(Vector::new(9.0, 9.0, 9.0))]);
        let mut untouched = [Value::Vector(Vector::ZERO)];
        vm.karma_state_native(group::KarmaState::KGetCOMOffset, actor, &mut untouched);
        assert!(matches!(untouched[0], Value::Vector(v) if v == Vector::ZERO));
        assert_eq!(vm.store.vector(full, classes::KarmaParamsRBFull::KCOMOffset), offset);
    }

    #[test]
    fn k_mass_and_damping_use_karma_params_only() {
        let (mut vm, actor, params, _) = karma_params_vm("karma-params-mass");
        let mass = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>| match vm.karma_native(group::Karma::KGetMass, actor, &mut [], crate::interp::NativeOutputs::default()) {
            Ok(Some(Value::Float(m))) => m,
            _ => f32::NAN,
        };
        vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(params)));
        vm.karma_native(group::Karma::KSetMass, actor, &mut [Value::Float(-1.0)], crate::interp::NativeOutputs::default()).unwrap();
        assert_eq!(mass(&mut vm), -1.0);
        vm.karma_native(group::Karma::KSetDampingProps, actor, &mut [Value::Float(0.1), Value::Float(0.2)], crate::interp::NativeOutputs::default()).unwrap();
        let mut out = [Value::Float(0.0), Value::Float(0.0)];
        vm.karma_native(group::Karma::KGetDampingProps, actor, &mut out, crate::interp::NativeOutputs::default()).unwrap();
        assert!(matches!(out, [Value::Float(a), Value::Float(b)] if a == 0.1 && b == 0.2));

        let class = vm.find_class("Fixture", "KarmaParamsCollision").unwrap();
        let collision = vm.new_object(class, None);
        vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(collision)));
        vm.karma_native(group::Karma::KSetMass, actor, &mut [Value::Float(9.0)], crate::interp::NativeOutputs::default()).unwrap();
        assert_eq!(mass(&mut vm), 0.0);
        let mut kept = [Value::Float(7.0), Value::Float(7.0)];
        vm.karma_native(group::Karma::KGetDampingProps, actor, &mut kept, crate::interp::NativeOutputs::default()).unwrap();
        assert!(matches!(kept, [Value::Float(a), Value::Float(b)] if a == 7.0 && b == 7.0));
        assert_eq!(vm.store.read_or(params, classes::KarmaParams::KMass, 0.0), -1.0);
    }

    #[test]
    fn top_of_screen_looks_up() {
        let d = screen_to_near_plane([320.0, 0.0], [640.0, 480.0], 90.0, [0; 3].into());
        assert!(d[2] > 0.0);
    }
}
