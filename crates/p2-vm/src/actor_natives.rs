use p2_math::{Rotator, Vector};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::enums::{EPhysics, FluidType};
use crate::native_id::Native;
use crate::natives::{bool_arg, float_arg, given, int_arg, name_arg, object_arg, optional_float, rot3, set_out, text_arg, vec3};
use crate::{BoneDirection, Error, HostCommand, Kind, LoaderRef, NameId, ObjectId, ParticleCommand, Prop, Value, Vm};
use crate::classes;

const ENGINE: &str = "Engine";
const MOVIE_CLASS: &str = "Movie";
const MOVIE_PROPERTY: &str = "Movie";

const MAX_QUEUED: usize = 256;

// MaxParticles stands for MaxActiveParticles, which the emitter's initialisation copies from it.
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
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidPling {
    pub surface: ObjectId,
    pub position: Vector,
    pub strength: f32,
    pub radius: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidHit {
    pub feeder: ObjectId,
    pub kind: FluidType,
    pub at: Vector,
    pub normal: Vector,
    pub seconds: f32,
    pub quantity: f32,
}

const MOST_KEPT_FLUID_HITS: usize = 256;

fn fluid_hit(feeder: ObjectId, kind: FluidType, quantity: f32, args: &[Value; 6]) -> FluidHit {
    FluidHit { feeder, kind, at: vec3(args.get(3)), normal: vec3(args.get(4)), seconds: float_arg(args, 5), quantity }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PersonHit {
    pub person: ObjectId,
    pub at: Vector,
    pub momentum: Vector,
    pub damage: f32,
    pub alive: bool,
    pub headshot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeadLoss {
    pub person: ObjectId,
    pub head: usize,
    pub neck: usize,
}

const HEAD_BONE: &str = "male01 head";

#[derive(Debug, Default)]
pub struct ActorFx {
    projected: Vec<(ObjectId, ObjectId)>,
    projected_sent: FxHashSet<ObjectId>,
    following: FxHashMap<ObjectId, ObjectId>,
    movies: FxHashMap<ObjectId, MovieState>,
    movie_textures: FxHashMap<ObjectId, ObjectId>,
    pub plings: Vec<FluidPling>,
    pub person_hits: Vec<PersonHit>,
    pub heads_lost: Vec<HeadLoss>,
    pub fluid_hits: Vec<FluidHit>,
    lods: FxHashMap<ObjectId, Vec<(f32, Option<ObjectId>)>>,
}

impl ActorFx {
    pub(crate) fn forget(&mut self, gone: &FxHashSet<ObjectId>) {
        self.projected.retain(|(projector, actor)| !gone.contains(projector) && !gone.contains(actor));
        self.following.retain(|projector, actor| !gone.contains(projector) && !gone.contains(actor));
        self.movies.retain(|id, _| !gone.contains(id));
        self.movie_textures.retain(|texture, movie| !gone.contains(texture) && !gone.contains(movie));
        self.lods.retain(|id, _| !gone.contains(id));
        self.plings.clear();
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn fluid_hit_seen(&mut self, feeder: ObjectId, args: &[Value; 6]) {
        let Some(kind) = FluidType::from_byte(self.store.byte_of(feeder, classes::Fluid::MyType)).filter(|_| self.actor_fx.fluid_hits.len() < MOST_KEPT_FLUID_HITS) else {
            return;
        };
        let quantity = self.store.float_of(feeder, Prop::QuantityPerHit);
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
        let actors: FxHashSet<ObjectId> =
            self.actor_fx.projected.iter().filter(|&&(projector, actor)| !self.store.is_deleted(projector) && !self.store.is_deleted(actor)).map(|&(_, actor)| actor).collect();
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
        if self.store.get(projector, classes::Projector::bProjectStaticMesh) != Some(Value::Bool(true)) {
            return;
        }
        let Some(texture) = self.store.object_of(projector, classes::Projector::ProjTexture) else { return };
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
                        self.store.object_of(actor, classes::Actor::StaticMesh).is_some(),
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

    pub(crate) fn detach_projected_actors(&mut self, projector: ObjectId) {
        self.actor_fx.projected.retain(|&(p, _)| p != projector);
        self.actor_fx.following.remove(&projector);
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

    pub(crate) fn actor_native(&mut self, native: Native, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        let Some(this) = this else { return Ok(None) };
        let unknown = || Error::unknown_native(native);
        let value = match native {
            Native::AttachActor if self.store.is_a(this, Kind::Projector) => {
                if let Some(actor) = object_arg(args, 0)
                    && !self.actor_fx.projected.contains(&(this, actor))
                {
                    self.actor_fx.projected.push((this, actor));
                }
                return Ok(None);
            }
            Native::DetachActor if self.store.is_a(this, Kind::Projector) => {
                if let Some(actor) = object_arg(args, 0) {
                    self.actor_fx.projected.retain(|&pair| pair != (this, actor));
                }
                return Ok(None);
            }
            Native::Kill if self.store.is_a(this, Kind::Emitter) => {
                self.host.commands.push(HostCommand::Particle(ParticleCommand::Kill(this)));
                return Ok(None);
            }
            Native::SpawnParticle if self.store.is_a(this, self.script.lookups.class_names.particle_emitter) => {
                let max = self.store.int_of(this, classes::ParticleEmitter::MaxParticles);
                let amount = spawn_count(int_arg(args, 0), max);
                let offset = self.store.vector(this, classes::ParticleEmitter::StartLocationOffset);
                for _ in 0..amount {
                    self.host.commands.push(HostCommand::Particle(ParticleCommand::Spawn { emitter: this, offset, line: None }));
                }
                if amount > 0 {
                    let active = self.store.int_of(this, classes::ParticleEmitter::ActiveParticles);
                    self.store.set(this, classes::ParticleEmitter::ActiveParticles, Value::Int((active + amount).min(max)));
                }
                return Ok(None);
            }
            Native::Pling if self.store.is_a(this, self.script.lookups.class_names.fluid_surface_info) => {
                let pling = FluidPling { surface: this, position: vec3(args.first()), strength: float_arg(args, 1), radius: float_arg(args, 2) };
                queue(&mut self.actor_fx.plings, pling);
                return Ok(None);
            }
            Native::GetCameraLocation if self.store.is_a(this, self.script.lookups.class_names.canvas) => {
                let (location, rotation) = self.camera();
                set_out(args, 0, Value::Vector(location));
                set_out(args, 1, Value::Rotator(rotation));
                return Ok(None);
            }
            Native::ScreenToWorld => {
                let Vector { x, y, .. } = vec3(args.first());
                let (_, rotation) = self.camera();
                let fov = self.player_fov().unwrap_or(crate::DEFAULT_FOV);
                let (width, height) = self.media.canvas.object.map_or((0, 0), |c| (self.store.int_of(c, classes::Canvas::SizeX), self.store.int_of(c, classes::Canvas::SizeY)));
                Value::Vector(screen_to_near_plane([x, y], [width as f32, height as f32], fov, rotation))
            }
            Native::PlayFlashbangSound => {
                if let Some(sound) = object_arg(args, 0) {
                    let volume = self.sound_volume().clamp(0.0, 1.0);
                    let sound = self.store.object(sound).path.clone();
                    let played = crate::PlayedSound { actor: Some(this), sound, slot: 0, volume, radius: crate::natives::AUDIO_DEFAULT_RADIUS, pitch: 1.0, attenuate: false, no_override: false, allow_pause: true, occlusion: crate::ESoundOcclusion::None, flashbang: Some(float_arg(args, 1).max(0.0)), location: None, max_priority: false, in_scene: self.sound_in_scene(Some(this)) };
                    self.subtitle_insert_sound(played.actor, &played.sound);
                    self.host.commands.push(HostCommand::Sound(played));
                }
                return Ok(None);
            }
            Native::GetCacheEntry | Native::MoveCacheEntry => Value::Bool(false),
            Native::AddSpawnProperty | Native::GraphData | Native::DrawColoredText | Native::ReplaceTexture => return Ok(None),
            _ => return Err(unknown()),
        };
        Ok(Some(value))
    }

    pub(crate) fn bone_native(&mut self, native: Native, this: ObjectId, args: &[Value]) -> Result<Option<Value>, Error> {
        match native {
            Native::SetBoneRotation => {
                let turn = if given(args, 1) { rot3(args.get(1)) } else { Rotator::ZERO };
                let (space, alpha) = (int_arg(args, 2), optional_float(args, 3, 1.0));
                self.set_bone_rotation(this, name_arg(args, 0), turn, space, alpha);
            }
            Native::SetBoneLocation => {
                let location = if given(args, 1) { vec3(args.get(1)) } else { Vector::ZERO };
                let alpha = optional_float(args, 2, 0.0);
                if let Some(entry) = self.bone_control(this, name_arg(args, 0)) {
                    (entry.location, entry.location_alpha) = (location, alpha);
                }
            }
            Native::SetBoneDirection => {
                let turn = rot3(args.get(1));
                let translation = if given(args, 2) { vec3(args.get(2)) } else { Vector::ZERO };
                let alpha = optional_float(args, 3, 1.0);
                self.set_bone_direction(this, BoneDirection { bone: name_arg(args, 0), turn, translation, alpha });
            }
            _ => return Err(Error::unknown_native(native)),
        }
        Ok(None)
    }

    pub(crate) fn lod_native(&mut self, native: Native, this: ObjectId, args: &[Value]) -> Result<Option<Value>, Error> {
        let value = match native {
            Native::SetLodStaticMesh => {
                let (distance, mesh) = (float_arg(args, 0), object_arg(args, 1));
                let list = self.actor_fx.lods.entry(this).or_default();
                match list.iter_mut().find(|(d, _)| *d == distance) {
                    Some(entry) => entry.1 = mesh,
                    None => list.push((distance, mesh)),
                }
                return Ok(None);
            }
            Native::ClearLodStaticMesh => {
                self.actor_fx.lods.remove(&this);
                return Ok(None);
            }
            Native::DeleteLodStaticMesh => {
                let (distance, mesh) = (given(args, 0).then(|| float_arg(args, 0)), object_arg(args, 1));
                let list = self.actor_fx.lods.entry(this).or_default();
                let before = list.len();
                list.retain(|&(d, m)| !(distance.is_none_or(|x| x == d) && (mesh.is_none() || m == mesh)));
                Value::Int((before - list.len()) as i32)
            }
            _ => return Err(Error::unknown_native(native)),
        };
        Ok(Some(value))
    }

    pub(crate) fn karma_state_native(&mut self, native: Native, this: ObjectId, args: &mut [Value]) -> Result<Option<Value>, Error> {
        match native {
            Native::KSetCOMOffset | Native::KSetInertiaTensor => {
                let Some(params) = self.store.object_of(this, classes::Actor::KParams).filter(|&k| self.store.is_a(k, Kind::KarmaParamsRBFull)) else {
                    return Ok(None);
                };
                if native == Native::KSetCOMOffset {
                    self.store.set_vector(params, classes::KarmaParamsRBFull::KCOMOffset, vec3(args.first()));
                } else {
                    for (i, x) in [vec3(args.first()), vec3(args.get(1))].into_iter().flat_map(<[f32; 3]>::from).enumerate() {
                        self.store.set_element(params, classes::KarmaParamsRBFull::KInertiaTensor, i, Value::Float(x));
                    }
                }
                self.karma_refresh_inertia(this);
            }
            Native::KGetCOMOffset => {
                if let Some((_, com_offset)) = self.karma_mass_frame(this) {
                    set_out(args, 0, Value::Vector(com_offset));
                }
            }
            Native::KGetInertiaTensor => {
                // Retail fills the first vector with elements 3-5 and the second with 0-2, the reverse of KSetInertiaTensor.
                if let Some((t, _)) = self.karma_mass_frame(this) {
                    set_out(args, 0, Value::Vector(Vector::new(t[3], t[4], t[5])));
                    set_out(args, 1, Value::Vector(Vector::new(t[0], t[1], t[2])));
                }
            }
            Native::KGetConstraintForce => {
                if let Some([force, _]) = self.karma_joint_load(this) {
                    set_out(args, 0, Value::Vector(force));
                }
            }
            Native::KGetConstraintTorque => {
                if let Some([_, torque]) = self.karma_joint_load(this) {
                    set_out(args, 0, Value::Vector(torque));
                }
            }
            Native::KUpdateConstraintParams => self.karma_update_joint(this),
            _ => return Err(Error::unknown_native(native)),
        }
        Ok(None)
    }

    pub(crate) fn movie_native(&mut self, native: Native, this: ObjectId, args: &[Value]) -> Result<Option<Value>, Error> {
        if native != Native::InitializeMovie && !self.store.is_a(this, Kind::Movie) {
            return Err(Error::unknown_native(native));
        }
        let value = match native {
            Native::Play => {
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
                };
                self.actor_fx.movies.insert(this, state);
                return Ok(None);
            }
            Native::StopNow => {
                self.actor_fx.movies.entry(this).or_default().playing = false;
                return Ok(None);
            }
            Native::StopAtEnd => {
                self.actor_fx.movies.entry(this).or_default().looping = false;
                return Ok(None);
            }
            Native::Pause => {
                self.actor_fx.movies.entry(this).or_default().paused = bool_arg(args, 0);
                return Ok(None);
            }
            Native::IsPlaying => Value::Bool(self.actor_fx.movies.get(&this).is_some_and(|m| m.playing)),
            Native::IsPaused => Value::Bool(self.actor_fx.movies.get(&this).is_some_and(|m| m.paused)),
            Native::GetWidth => Value::Int(self.actor_fx.movies.get(&this).map_or(0, |m| m.width)),
            Native::GetHeight => Value::Int(self.actor_fx.movies.get(&this).map_or(0, |m| m.height)),
            Native::InitializeMovie => {
                let movie = match self.store.get(this, MOVIE_PROPERTY) {
                    Some(Value::Object(Some(movie))) => movie,
                    _ => {
                        let class = self.find_class(ENGINE, MOVIE_CLASS)?;
                        let movie = self.new_object(class, None);
                        self.store.set(this, MOVIE_PROPERTY, Value::Object(Some(movie)));
                        movie
                    }
                };
                let plays = self.actor_fx.movies.get(&movie).map_or(0, |m| m.plays);
                self.actor_fx.movies.insert(movie, MovieState { plays, ..MovieState::default() });
                self.actor_fx.movie_textures.insert(this, movie);
                return Ok(None);
            }
            _ => return Err(Error::unknown_native(native)),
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

pub const NEAR_CLIPPING_PLANE: f32 = 5.0;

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
    fn a_particle_spawn_is_clamped_to_the_emitter_size() {
        assert_eq!(spawn_count(5, 3), 3);
        assert_eq!(spawn_count(2, 3), 2);
        assert_eq!(spawn_count(-4, 3), 0);
        assert_eq!(spawn_count(4, -1), 0);
        assert_eq!(spawn_count(5000, 4096), 4096);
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
    fn centre_is_the_near_plane_straight_ahead() {
        let d = screen_to_near_plane([320.0, 240.0], [640.0, 480.0], 90.0, [0; 3].into());
        assert!((d[0] - NEAR_CLIPPING_PLANE).abs() < 1e-5 && d[1].abs() < 1e-5 && d[2].abs() < 1e-5);
    }

    #[test]
    fn right_edge_at_ninety_degrees_is_forty_five_degrees_right_on_the_near_plane() {
        let d = screen_to_near_plane([640.0, 240.0], [640.0, 480.0], 90.0, [0; 3].into());
        assert!((d[0] - NEAR_CLIPPING_PLANE).abs() < 1e-5 && (d[0] - d[1]).abs() < 1e-5 && d[2].abs() < 1e-5);
    }

    fn karma_params_vm() -> (Vm<std::sync::Arc<p2_package::Loader>>, ObjectId, ObjectId, ObjectId) {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let actor = package.class("Actor", None);
        package.property(actor, "KParams", PropertyType::Object, 0);
        package.property(actor, "DrawScale", PropertyType::Float, 0);
        let params = package.class("KarmaParams", None);
        let full = package.class("KarmaParamsRBFull", Some(params));
        package.property(full, "KCOMOffset", PropertyType::Struct(vector), 0);
        let dir = package.write_to_temp("karma-rbfull-com").unwrap();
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
        let (mut vm, actor, plain, full) = karma_params_vm();
        let offset = Vector::new(1.0, -2.0, 0.5);
        vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(full)));
        vm.karma_state_native(Native::KSetCOMOffset, actor, &mut [Value::Vector(offset)]).unwrap();
        let mut out = [Value::Vector(Vector::ZERO)];
        vm.karma_state_native(Native::KGetCOMOffset, actor, &mut out).unwrap();
        assert!(matches!(out[0], Value::Vector(v) if v == offset));
        assert_eq!(vm.karma_inertia(actor).1, offset * 2.0 * p2_physics::UNITS_PER_METER);

        vm.store.set(actor, classes::Actor::KParams, Value::Object(Some(plain)));
        vm.karma_state_native(Native::KSetCOMOffset, actor, &mut [Value::Vector(Vector::new(9.0, 9.0, 9.0))]).unwrap();
        let mut untouched = [Value::Vector(Vector::ZERO)];
        vm.karma_state_native(Native::KGetCOMOffset, actor, &mut untouched).unwrap();
        assert!(matches!(untouched[0], Value::Vector(v) if v == Vector::ZERO));
        assert_eq!(vm.store.vector(full, classes::KarmaParamsRBFull::KCOMOffset), offset);
    }

    #[test]
    fn top_of_screen_looks_up() {
        let d = screen_to_near_plane([320.0, 0.0], [640.0, 480.0], 90.0, [0; 3].into());
        assert!(d[2] > 0.0);
    }
}
