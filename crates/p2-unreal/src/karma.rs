mod joints;
mod shapes;

use std::collections::BTreeMap;
use std::sync::Arc;

use p2_assets::{KMeshProps, read_kmesh_props, read_static_mesh};
use p2_package::Package;
use p2_physics::{Blocks, BodyId, BodyParams, Bounce, Impact, Inertia, Shape, Solid, StaticId, UNITS_PER_METER, World};
use rustc_hash::{FxHashMap, FxHashSet};

use p2_math::{Rotator, Vector, quat_to_rotator, rotator_to_quat};
use p2_math::matrix_to_quat;
use crate::enums::EPhysics;
use crate::native_id::group;
use crate::interp::float;
use crate::natives::{bool_arg, float_arg, object_arg, vec3};
use crate::object_table::ObjectTable;
use crate::profiling::Work;
use crate::native::{Field, Typed};
use crate::{Error, LoaderRef, ObjectId, ObjectStore, Value, Vm, classes};

pub(crate) const IMPULSE_SCALE: f32 = 0.01;
const MAX_KARMA_TICK: f32 = 0.05;
const OLD_CORPSE_TICKS: u32 = 1000;
const FORCE_SCALE: f32 = UNITS_PER_METER;
const TORQUE_SCALE: f32 = UNITS_PER_METER * UNITS_PER_METER;
/// `KarmaParamsCollision`'s defaults, which retail gives every `bBlockKarma` actor without `KParams`.
const DEFAULT_FRICTION: f32 = 0.7;
const DEFAULT_RESTITUTION: f32 = 0.3;
const DEFAULT_IMPACT_THRESHOLD: f32 = 250.0;

#[derive(Default)]
pub(crate) struct Karma {
    pub(crate) world: Option<World>,
    impacts: Vec<Impact>,
    bodies: BTreeMap<ObjectId, Body>,
    pub(crate) actors: FxHashMap<BodyId, ObjectId>,
    pub(crate) ragdolls: crate::ragdoll::Ragdolls,
    pub(crate) limbs: crate::limbs::Limbs,
    pub(crate) boltons: crate::bolton::Boltons,
    failed: FxHashSet<ObjectId>,
    meshes: ObjectTable<Option<Arc<MeshShape>>>,
    movers: FxHashMap<ObjectId, Option<Body>>,
    statics: FxHashMap<ObjectId, Vec<StaticId>>,
    static_actors: FxHashMap<StaticId, ObjectId>,
    joints: FxHashMap<ObjectId, p2_physics::JointId>,
    hinge_motors: FxHashMap<ObjectId, p2_physics::HingeMotor>,
    /// Each hinge's angle in script units, counted on through whole turns from the pose it was joined in.
    hinge_angles: FxHashMap<ObjectId, f32>,
    found: Vec<ObjectId>,
    gone: Vec<ObjectId>,
    following: Vec<(ObjectId, BodyId)>,
    roles: Vec<Seen>,
    spare_roles: Vec<Seen>,
}

impl Karma {
    pub(crate) fn for_next_level(&mut self) -> Self {
        Self { ragdolls: self.ragdolls.for_next_level(), ..Default::default() }
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn karma_census(&mut self) -> String {
        let (wakes, [moved, turned]) = self.karma.world.as_mut().map_or_else(Default::default, |world| (std::mem::take(&mut world.wakes), std::mem::take(&mut world.rest_broken)));
        let Some(world) = &self.karma.world else { return String::new() };
        let count = |bodies: &mut dyn Iterator<Item = (ObjectId, BodyId)>| {
            let (mut actors, mut parts, mut awake) = (FxHashSet::default(), 0, 0);
            for (actor, id) in bodies {
                actors.insert(actor);
                parts += 1;
                awake += usize::from(!world.is_sleeping(id));
            }
            (actors.len(), parts, awake)
        };
        let (ragdolls, parts, parts_awake) = count(&mut self.karma.ragdolls.bodies());
        let slow = self.karma.ragdolls.bodies().filter(|&(_, id)| !world.is_sleeping(id) && world.is_slow(id)).count();
        let (old, old_awake) = self.karma.ragdolls.bodies_older_than(OLD_CORPSE_TICKS).fold((0, 0), |(parts, awake), id| (parts + 1, awake + usize::from(!world.is_sleeping(id))));
        let (limbs, _, limbs_awake) = count(&mut self.karma.limbs.bodies());
        let flying = |class| self.karma.limbs.bodies().filter(|&(actor, _)| self.store.physics_of(actor) == Some(EPhysics::Projectile) && self.store.is_a(actor, class)).count();
        let (limbs_flying, boltons_flying) = (flying(self.script.lookups.class_names.limb), flying(self.script.lookups.class_names.bolton_part));
        let (others, _, others_awake) = count(&mut self.karma.bodies.iter().map(|(&actor, body)| (actor, body.id)));
        format!(
            "{ragdolls} ragdolls of {parts} parts ({parts_awake} awake, {slow} of them slow; over {OLD_CORPSE_TICKS} ticks old: {old} parts, {old_awake} awake), {wakes} wake calls, rest broken {moved} times by a move and {turned} by a turn, {limbs} limbs and bolt-ons ({limbs_awake} awake; flying: {limbs_flying} limbs, {boltons_flying} bolt-ons), {others} other bodies ({others_awake} awake)"
        )
    }
}

/// Retail gives level meshes without `KPhysicsProps` no simple collision; our movers get a hull.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WithoutProps {
    Skip,
    Hull,
}

#[derive(Clone, Copy)]
enum NoBody {
    NoKParams,
    NotKarmaParams,
    NoMeshProps,
}

impl NoBody {
    fn text(self) -> &'static str {
        match self {
            Self::NoKParams => "(Karma): KInitActorDynamics: No KParams.",
            Self::NotKarmaParams => "(Karma): KInitActorDynamics: No KarmaParams.",
            Self::NoMeshProps => "(Karma): KInitActorDynamics: No StaticMesh or KPhysicsProps",
        }
    }
}

#[derive(Clone, Copy)]
struct Body {
    id: BodyId,
    location: Vector,
    rotation: Rotator,
}

#[derive(Clone, Copy)]
enum Role {
    Neither,
    Joint,
    Body,
    Ragdoll,
    Flying,
}

#[derive(Clone, Copy)]
struct Seen {
    actor: ObjectId,
    role: Role,
    at: u64,
}

pub(crate) struct MeshShape {
    props: Option<KMeshProps>,
    use_simple_collision: bool,
    min: Vector,
    max: Vector,
    pub(crate) points: Vec<[f32; 3]>,
    hull: Vec<[f32; 3]>,
}

impl MeshShape {
    /// Retail's hull takes the corners of the collision triangles; a mesh without any keeps all its points (unverified).
    fn hull_points(&self) -> &[[f32; 3]] {
        if self.hull.is_empty() { &self.points } else { &self.hull }
    }
}

struct Params {
    mass: f32,
    linear_damping: f32,
    angular_damping: f32,
    start_enabled: bool,
    stay_upright: bool,
    allow_rotate: bool,
    friction: f32,
    restitution: f32,
}

impl<L: LoaderRef> Vm<L> {
    pub fn karma_actors(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.karma.bodies.keys().copied()
    }

    pub(crate) fn karma_tick(&mut self, delta: f32) -> Vec<(String, Error)> {
        let phase = self.profile_start();
        let mut actors = std::mem::take(&mut self.karma.found);
        let (joints, ragdolls, flying) = self.karma_roles(&mut actors);
        let mut gone = std::mem::take(&mut self.karma.gone);
        gone.extend(self.karma.bodies.keys().filter(|&&a| self.store.is_deleted(a) || self.store.physics_of(a) != Some(EPhysics::Karma)));
        for &actor in &gone {
            self.remove_karma_body(actor);
        }
        gone.clear();
        self.karma.gone = gone;
        for &actor in &actors {
            self.karma_body(actor);
        }
        actors.clear();
        self.karma.found = actors;
        self.karma_joints_tick(joints);
        self.ragdolls_before_step(ragdolls);
        self.ragdoll_leftover_hits();
        let mut errors = self.limbs_before_step(flying, delta.min(MAX_KARMA_TICK));
        self.karma_movers_tick();
        self.karma_gravity();
        self.profile_phase("karma: before step", phase);
        let phase = self.profile_start();
        let Some(world) = &mut self.karma.world else { return errors };
        if self.karma.bodies.is_empty() && self.karma.ragdolls.is_empty() && self.karma.limbs.is_empty() {
            return errors;
        }
        let timed = self.diagnostics.count_work.then(std::time::Instant::now);
        world.step_into(delta.min(MAX_KARMA_TICK), &mut self.karma.impacts);
        if let Some(started) = timed {
            self.count_n(Work::KarmaStepMicros, usize::try_from(started.elapsed().as_micros()).unwrap_or(usize::MAX));
        }
        self.profile_phase("karma: step", phase);
        let phase = self.profile_start();
        let impacts = std::mem::take(&mut self.karma.impacts);
        let part = self.profile_start();
        errors.extend(self.ragdolls_after_step());
        self.profile_phase("karma: ragdolls after step", part);
        let part = self.profile_start();
        errors.extend(self.limbs_after_step());
        self.profile_phase("karma: limbs after step", part);
        let mut bodies = std::mem::take(&mut self.karma.following);
        // Unlike retail, a prop in stasis still follows its body: our ragdolls push props, which retail's never did.
        bodies.extend(self.karma.bodies.iter().map(|(&actor, body)| (actor, body.id)));
        for &(actor, id) in &bodies {
            if let Err(e) = self.follow_body(actor, id) {
                errors.push((self.store.object(actor).path.clone(), e));
            }
        }
        bodies.clear();
        self.karma.following = bodies;
        self.karma_hinges_tick();
        errors.extend(self.karma_joint_forces());
        for impact in impacts {
            let Some(actor) = self.karma_solid_actor(impact.body) else { continue };
            let threshold = self.karma_model_param(actor, classes::KarmaParamsCollision::KImpactThreshold, DEFAULT_IMPACT_THRESHOLD).unwrap_or(f32::MAX);
            let speed = impact.velocity.size();
            if self.store.is_deleted(actor) || speed <= threshold {
                continue;
            }
            let other = impact.other.and_then(|other| self.karma_solid_actor(other));
            let args = vec![Value::Object(other), Value::Vector(impact.position), Value::Vector(impact.velocity), Value::Vector(impact.normal)];
            if let Err(e) = self.event(actor, crate::states::Event::KImpact, args) {
                errors.push((self.store.object(actor).path.clone(), e));
            }
        }
        self.profile_phase("karma: after step", phase);
        errors
    }

    /// A role holds until the actor is written again, so `Physics` and `bDeleteMe` must never be written unstamped.
    fn karma_roles(&mut self, bodies: &mut Vec<ObjectId>) -> (Vec<ObjectId>, Vec<ObjectId>, Vec<ObjectId>) {
        let (mut joints, mut ragdolls, mut flying) = (Vec::new(), Vec::new(), Vec::new());
        let mut last = std::mem::take(&mut self.karma.roles);
        let mut found = std::mem::take(&mut self.karma.spare_roles);
        let mut previous = last.iter().peekable();
        for &actor in &self.store.actor_ids {
            while previous.next_if(|seen| seen.actor < actor).is_some() {}
            let seen = match previous.next_if(|seen| seen.actor == actor) {
                Some(&seen) if self.store.object(actor).written() < seen.at => seen,
                _ => Seen { actor, role: karma_role(&self.store, actor), at: self.store.stamp() },
            };
            found.push(seen);
            match seen.role {
                Role::Joint => joints.push(actor),
                Role::Body => bodies.push(actor),
                Role::Ragdoll => ragdolls.push(actor),
                Role::Flying => flying.push(actor),
                Role::Neither => {}
            }
        }
        last.clear();
        (self.karma.roles, self.karma.spare_roles) = (found, last);
        (joints, ragdolls, flying)
    }

    pub(crate) fn karma_physics_changed(&mut self, actor: ObjectId, old: Option<EPhysics>) {
        if old == Some(EPhysics::Karma) {
            self.remove_karma_body(actor);
        }
        self.ragdoll_physics_changed(actor, old);
        if self.store.physics_of(actor) == Some(EPhysics::Karma) {
            self.karma.failed.remove(&actor);
            self.karma_body(actor);
        }
    }

    fn follow_body(&mut self, actor: ObjectId, id: BodyId) -> Result<(), Error> {
        if self.store.read_or(actor, classes::Actor::bCollideWorld, false) {
            self.store.set(actor, classes::Actor::bCollideWorld, Value::Bool(false));
        }
        let Some(world) = self.karma.world.as_mut() else { return Ok(()) };
        if world.is_sleeping(id) {
            self.store.set_vector(actor, classes::Actor::Velocity, [0.0; 3].into());
            return Ok(());
        }
        let max_speed = self.store.get(actor, classes::Actor::KarmaMaxSpeed).as_ref().map_or(2500.0, float);
        world.limit_speed(id, max_speed);
        let (Some((location, quat)), Some(velocity)) = (world.pose(id), world.velocity(id)) else { return Ok(()) };
        let rotation = quat_to_rotator(quat);
        self.store.set_vector(actor, classes::Actor::Velocity, velocity);
        let shown = (self.store.vector(actor, classes::Actor::Location), self.store.rotator_of(actor, classes::Actor::Rotation));
        if shown != (location, rotation) && self.check_encroachment(actor, location, rotation)? {
            return Ok(());
        }
        self.store.set_vector(actor, classes::Actor::Location, location);
        self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
        self.relocate(actor);
        let moved = self.karma.bodies.get_mut(&actor).is_some_and(|body| {
            let moved = body.location != location;
            (body.location, body.rotation) = (location, rotation);
            moved
        });
        if !moved {
            return Ok(());
        }
        self.update_touching(actor)?;
        self.set_zone(actor, crate::volumes::ZoneEvents::Sent, crate::volumes::OldZone::Region)
    }

    fn karma_body(&mut self, actor: ObjectId) -> Option<BodyId> {
        if self.store.physics_of(actor) != Some(EPhysics::Karma)
            || self.store.is_deleted(actor)
            || self.karma.failed.contains(&actor)
            || self.store.is_a(actor, crate::Kind::KConstraint)
        {
            return None;
        }
        let (location, rotation) = (self.store.vector(actor, classes::Actor::Location), self.store.rotator_of(actor, classes::Actor::Rotation));
        if let Some(body) = self.karma.bodies.get_mut(&actor) {
            let id = body.id;
            if (body.location, body.rotation) != (location, rotation) {
                (body.location, body.rotation) = (location, rotation);
                if let Some(world) = &mut self.karma.world {
                    let quat = rotator_to_quat(rotation);
                    world.set_pose(id, location, quat);
                }
            }
            return Some(id);
        }
        if let Some(refused) = self.karma_body_refused(actor) {
            self.diagnostics.log.push(format!("{} ({})", refused.text(), self.store.object(actor).path));
            self.karma.failed.insert(actor);
            return None;
        }
        let params = self.karma_params(actor)?;
        let shapes = self.karma_shapes(actor);
        let (inertia, com_offset) = self.karma_inertia(actor);
        let body = BodyParams {
            shapes,
            location,
            rotation: rotator_to_quat(rotation),
            mass: params.mass,
            linear_damping: params.linear_damping,
            angular_damping: params.angular_damping,
            friction: params.friction,
            restitution: params.restitution,
            bounce: Bounce::Multiplied,
            asleep: !params.start_enabled,
            stay_upright: params.stay_upright,
            allow_yaw: params.allow_rotate,
            inertia,
            com_offset,
        };
        self.karma_world();
        let world = self.karma.world.as_mut()?;
        let id = world.add_body(&body);
        self.karma.bodies.insert(actor, Body { id, location, rotation });
        self.karma.actors.insert(id, actor);
        Some(id)
    }

    fn karma_body_refused(&mut self, actor: ObjectId) -> Option<NoBody> {
        let Some(k) = self.store.read_or(actor, classes::Actor::KParams, None) else { return Some(NoBody::NoKParams) };
        if !self.store.is_a(k, crate::Kind::KarmaParams) {
            return Some(NoBody::NotKarmaParams);
        }
        let props = self.store.read_or(actor, classes::Actor::StaticMesh, None).and_then(|mesh| self.karma_mesh(mesh)).is_some_and(|mesh| mesh.props.is_some());
        (!props && !self.store.is_a(k, crate::Kind::KarmaParamsRBFull)).then_some(NoBody::NoMeshProps)
    }

    /// Retail's tensor and centre-of-mass offset are in Karma units per unit of mass and grow with `DrawScale`.
    pub(crate) fn karma_inertia(&mut self, actor: ObjectId) -> (Inertia, Vector) {
        let non_spherical = self.store.read_or(actor, classes::Actor::KParams, None).is_some_and(|k| self.store.read_or(k, classes::KarmaParams::bKNonSphericalInertia, false));
        let Some((tensor, com_offset)) = self.karma_mass_frame(actor) else {
            return (if non_spherical { Inertia::Shape } else { Inertia::Spherical }, Vector::ZERO);
        };
        let scale = self.store.read_or(actor, classes::Actor::DrawScale, 0.0) * UNITS_PER_METER;
        let tensor = tensor.map(|x| x * scale * scale);
        let inertia = if non_spherical { Inertia::Tensor(tensor) } else { Inertia::sphere_of(tensor) };
        (inertia, com_offset * scale)
    }

    pub(crate) fn karma_mass_frame(&mut self, actor: ObjectId) -> Option<([f32; 6], Vector)> {
        let params = self.store.read_or(actor, classes::Actor::KParams, None)?;
        if self.store.is_a(params, crate::Kind::KarmaParamsRBFull) {
            let tensor = std::array::from_fn(|i| self.store.element_of(params, classes::KarmaParamsRBFull::KInertiaTensor, i).as_ref().map_or(0.0, float));
            return Some((tensor, self.store.vector(params, classes::KarmaParamsRBFull::KCOMOffset)));
        }
        let mesh = self.store.read_or(actor, classes::Actor::StaticMesh, None).and_then(|mesh| self.karma_mesh(mesh))?;
        let props = mesh.props.as_ref()?;
        Some((props.inertia_tensor, props.com_nudge.into()))
    }

    /// Karma moves the centre of mass only on a body free of every constraint: joints, stay-upright and contacts.
    pub(crate) fn karma_refresh_inertia(&mut self, actor: ObjectId) {
        let Some(id) = self.karma.bodies.get(&actor).map(|body| body.id) else { return };
        let (Inertia::Tensor(tensor), com_offset) = self.karma_inertia(actor) else { return };
        let upright = self.store.read_or(actor, classes::Actor::KParams, None).is_some_and(|k| self.store.read_or(k, classes::KarmaParams::bKStayUpright, false));
        if let Some(world) = &mut self.karma.world {
            let com_offset = (!upright && !world.is_constrained(id)).then_some(com_offset);
            world.set_inertia(id, tensor, com_offset);
        }
    }

    pub(crate) fn karma_world(&mut self) {
        if self.karma.world.is_some() {
            return;
        }
        let phase = self.profile_start();
        let mut world = World::new(crate::physics::DEFAULT_GRAVITY);
        for crate::world::LevelMesh { vertices, triangles } in self.level_meshes() {
            if let Err(e) = world.add_static_mesh(&vertices, triangles) {
                self.diagnostics.log.push(format!("Karma level geometry: {e}"));
            }
        }
        self.karma.world = Some(world);
        let models: Vec<ObjectId> = self
            .actors()
            .filter(|&a| !self.store.is_deleted(a) && (self.store.is_a(a, crate::Kind::Mover) || self.store.read_or(a, classes::Actor::bBlockKarma, false)))
            .collect();
        for actor in models {
            self.karma_update_model(actor);
        }
        self.profile_phase("load: karma world", phase);
    }

    fn karma_update_model(&mut self, actor: ObjectId) {
        for id in self.karma.statics.remove(&actor).into_iter().flatten() {
            self.karma.static_actors.remove(&id);
            if let Some(world) = &mut self.karma.world {
                world.remove_static(id);
            }
        }
        let volume = self.store.is_a(actor, crate::Kind::BlockingVolume);
        if !volume && (self.store.is_a(actor, crate::Kind::Mover) || !self.store.read_or(actor, classes::Actor::bStatic, false)) {
            if let Some(Some(body)) = self.karma.movers.insert(actor, None) {
                self.remove_mover_body(body.id);
            }
            return;
        }
        let block = self.store.read_or(actor, classes::Actor::bBlockKarma, false);
        if !block || matches!(self.store.physics_of(actor), Some(EPhysics::Karma | EPhysics::KarmaRagDoll)) {
            return;
        }
        let added: Vec<_> = if volume {
            let Some(points) = self.karma_blocking_hull(actor) else { return };
            let Some(world) = &mut self.karma.world else { return };
            vec![world.add_static_hull(&points)]
        } else {
            if self.store.read_or(actor, classes::Actor::StaticMesh, None).is_none() {
                return;
            }
            let Some((shapes, location, rotation)) = self.karma_placed_shapes(actor, WithoutProps::Skip) else { return };
            let Some(world) = &mut self.karma.world else { return };
            shapes.iter().map(|shape| world.add_static_shape(shape, location, rotation, Blocks::AllBodies)).collect()
        };
        let mut ids = Vec::new();
        for result in added {
            match result {
                Ok(id) => ids.push(id),
                Err(e) => self.diagnostics.log.push(format!("Karma static model {}: {e}", self.store.object(actor).path)),
            }
        }
        if !ids.is_empty() {
            self.karma.static_actors.extend(ids.iter().map(|&id| (id, actor)));
            self.karma.statics.insert(actor, ids);
            self.karma_model_material(actor);
        }
    }

    fn karma_model_param(&self, actor: ObjectId, field: Field<f32>, default: f32) -> Option<f32> {
        match self.store.read_or(actor, classes::Actor::KParams, None) {
            Some(k) => Some(self.store.read_or(k, field, default)),
            None => self.store.read_or(actor, classes::Actor::bBlockKarma, false).then_some(default),
        }
    }

    /// Retail multiplies both sides' friction and restitution at every contact; the level's are 1 and 0.
    fn karma_model_material(&mut self, actor: ObjectId) {
        let friction = self.karma_model_param(actor, classes::KarmaParamsCollision::KFriction, DEFAULT_FRICTION);
        let restitution = self.karma_model_param(actor, classes::KarmaParamsCollision::KRestitution, DEFAULT_RESTITUTION);
        let (Some(friction), Some(restitution), Some(world)) = (friction, restitution, self.karma.world.as_mut()) else { return };
        for &id in self.karma.statics.get(&actor).into_iter().flatten() {
            world.set_static_material(id, friction, restitution);
        }
        if let Some(Some(body)) = self.karma.movers.get(&actor) {
            world.set_friction(body.id, friction);
            world.set_restitution(body.id, restitution);
        }
    }

    fn karma_solid_actor(&self, solid: Solid) -> Option<ObjectId> {
        match solid {
            Solid::Body(id) => self.karma.actors.get(&id),
            Solid::Static(id) => self.karma.static_actors.get(&id),
        }
        .copied()
    }

    fn remove_mover_body(&mut self, id: BodyId) {
        self.karma.actors.remove(&id);
        if let Some(world) = &mut self.karma.world {
            world.remove_body(id);
        }
    }

    fn karma_follower_blocks(&self, actor: ObjectId) -> bool {
        if self.store.is_deleted(actor) {
            return false;
        }
        if self.store.is_a(actor, crate::Kind::Mover) {
            return self.store.read_or(actor, classes::Actor::bCollideActors, false) && self.store.read_or(actor, classes::Actor::bBlockActors, false);
        }
        self.store.read_or(actor, classes::Actor::bBlockKarma, false)
            && (self.store.is_a(actor, crate::Kind::Pawn) || self.store.read_or(actor, classes::Actor::StaticMesh, None).is_some())
            && match self.store.physics_of(actor) {
                Some(EPhysics::KarmaRagDoll) => false,
                // Retail keeps the model of a Karma actor it refused a body, frozen in place.
                Some(EPhysics::Karma) => self.karma.failed.contains(&actor),
                _ => true,
            }
    }

    fn karma_gravity(&mut self) {
        let base = crate::physics::DEFAULT_GRAVITY.z;
        let props = self.karma.bodies.iter().map(|(&actor, body)| (actor, body.id));
        let pulls: Vec<(BodyId, Vector)> = props.chain(self.karma.ragdolls.bodies()).map(|(actor, id)| (id, self.gravity_of(actor))).collect();
        let Some(world) = &mut self.karma.world else { return };
        for (id, pull) in pulls {
            world.set_gravity_scale(id, pull.z / base);
            if pull.x != 0.0 || pull.y != 0.0 {
                world.add_acceleration(id, Vector::new(pull.x, pull.y, 0.0));
            }
        }
    }

    /// Unlike retail, every mover that blocks actors blocks Karma bodies, not only those with `bBlockKarma`.
    fn karma_movers_tick(&mut self) {
        let movers: Vec<ObjectId> = self.karma.movers.keys().copied().collect();
        for mover in movers {
            let deleted = self.store.is_deleted(mover);
            let blocks = self.karma_follower_blocks(mover);
            let (location, rotation) = (self.store.vector(mover, classes::Actor::Location), self.store.rotator_of(mover, classes::Actor::Rotation));
            let body = match (self.karma.movers.get(&mover).copied().flatten(), blocks) {
                (Some(body), false) => {
                    self.remove_mover_body(body.id);
                    None
                }
                (Some(body), true) => {
                    if (body.location, body.rotation) != (location, rotation)
                        && let Some(world) = &mut self.karma.world
                    {
                        let quat = matrix_to_quat(rotation.axes().map(Vector::from));
                        world.move_mover(body.id, location, quat);
                    }
                    Some(Body { id: body.id, location, rotation })
                }
                (None, true) => {
                    let Some(body) = self.karma_mover_body(mover) else {
                        self.karma.movers.remove(&mover);
                        continue;
                    };
                    self.karma.actors.insert(body.id, mover);
                    self.karma.movers.insert(mover, Some(body));
                    self.karma_model_material(mover);
                    Some(body)
                }
                (None, false) => None,
            };
            if deleted {
                self.karma.movers.remove(&mover);
            } else {
                self.karma.movers.insert(mover, body);
            }
        }
    }

    pub(crate) fn karma_mover_spawned(&mut self, actor: ObjectId) {
        if self.karma.world.is_some() && (self.store.is_a(actor, crate::Kind::Mover) || self.store.read_or(actor, classes::Actor::bBlockKarma, false)) {
            self.karma_update_model(actor);
        }
    }

    fn karma_mover_body(&mut self, mover: ObjectId) -> Option<Body> {
        let path = self.store.object(mover).path.clone();
        let shapes = if let Some(radius) = self.karma_pawn_radius(mover) {
            Some((vec![Shape::Sphere(Vector::ZERO, radius)], self.store.vector(mover, classes::Actor::Location), [0.0, 0.0, 0.0, 1.0]))
        } else if self.store.read_or(mover, classes::Actor::bBlockKarma, false) {
            let without_props = if self.store.is_a(mover, crate::Kind::Mover) { WithoutProps::Hull } else { WithoutProps::Skip };
            self.karma_placed_shapes(mover, without_props)
        } else {
            self.body_triangles(mover).filter(|(triangles, _)| !triangles.is_empty()).map(|(triangles, placement)| {
                (vec![Shape::Mesh(triangles)], placement.location, matrix_to_quat(placement.rotation.axes().map(Vector::from)))
            })
        };
        let Some((shapes, location, quat)) = shapes else {
            self.diagnostics.log.push(format!("Karma mover {path}: no collision shape"));
            return None;
        };
        let added = self.karma.world.as_mut()?.add_mover(&shapes, location, quat);
        match added {
            Ok(id) => Some(Body { id, location, rotation: self.store.rotator_of(mover, classes::Actor::Rotation) }),
            Err(e) => {
                self.diagnostics.log.push(format!("Karma mover {path}: {e}"));
                None
            }
        }
    }

    fn karma_pawn_radius(&mut self, actor: ObjectId) -> Option<f32> {
        if !self.store.is_a(actor, crate::Kind::Pawn) {
            return None;
        }
        let simple = self.store.read_or(actor, classes::Actor::StaticMesh, None).and_then(|mesh| self.karma_mesh(mesh)).is_some_and(|mesh| mesh.use_simple_collision && mesh.props.is_some());
        (!simple).then(|| self.store.read_or(actor, classes::Actor::CollisionRadius, 0.0).min(self.store.read_or(actor, classes::Actor::CollisionHeight, 0.0)))
    }

    fn karma_solids(&mut self, actor: ObjectId) -> Vec<Solid> {
        let mut solids: Vec<Solid> = self.karma_body(actor).map(Solid::Body).into_iter().collect();
        solids.extend(self.karma.statics.get(&actor).into_iter().flatten().map(|&id| Solid::Static(id)));
        solids.extend(self.karma.movers.get(&actor).copied().flatten().map(|body| Solid::Body(body.id)));
        solids
    }

    fn remove_karma_body(&mut self, actor: ObjectId) {
        if let Some(body) = self.karma.bodies.remove(&actor) {
            self.karma.actors.remove(&body.id);
            if let Some(world) = &mut self.karma.world {
                world.remove_body(body.id);
            }
            self.end_joints_of(actor);
        }
    }

    fn karma_params(&self, actor: ObjectId) -> Option<Params> {
        let k = self.store.read_or(actor, classes::Actor::KParams, None)?;
        let or = |name: Field<f32>, default: f32| self.store.get(k, name).as_ref().map_or(default, float);
        Some(Params {
            mass: or(classes::KarmaParams::KMass, 1.0).max(1e-3),
            linear_damping: or(classes::KarmaParams::KLinearDamping, 0.2),
            angular_damping: or(classes::KarmaParams::KAngularDamping, 0.2),
            start_enabled: self.store.read_or(k, classes::KarmaParams::KStartEnabled, false),
            stay_upright: self.store.read_or(k, classes::KarmaParams::bKStayUpright, false),
            allow_rotate: self.store.read_or(k, classes::KarmaParams::bKAllowRotate, false),
            friction: or(classes::KarmaParamsCollision::KFriction, DEFAULT_FRICTION),
            restitution: or(classes::KarmaParamsCollision::KRestitution, DEFAULT_RESTITUTION),
        })
    }

    fn karma_placed_shapes(&mut self, actor: ObjectId, without_props: WithoutProps) -> Option<(Vec<Shape>, Vector, [f32; 4])> {
        let placement = self.drawn_placement(actor);
        let place = |p: &[f32; 3]| placement.in_body(*p);
        let shapes = if let Some(mesh) = self.store.read_or(actor, classes::Actor::StaticMesh, None) {
            let mesh = self.karma_mesh(mesh)?;
            match (mesh.use_simple_collision, &mesh.props) {
                (true, Some(props)) => shapes::mesh_shapes(props, (mesh.min, mesh.max), &placement),
                (true, None) if without_props == WithoutProps::Skip => return None,
                _ => vec![Shape::Hull(mesh.hull_points().iter().map(place).collect())],
            }
        } else {
            let model = self.store.read_or(actor, classes::Actor::Brush, None).and_then(|brush| self.brush_model(brush))?;
            vec![Shape::Hull(crate::world::brush_corners(&model).map(|p| place(&p)).collect())]
        };
        Some((shapes, placement.location, matrix_to_quat(placement.rotation.axes().map(Vector::from))))
    }

    /// Empty for retail's null geometry, which collides with nothing; the physics world gives it a one-unit ball.
    fn karma_shapes(&mut self, actor: ObjectId) -> Vec<Shape> {
        if self.store.read_or(actor, classes::Actor::StaticMesh, None).is_none() {
            return Vec::new();
        }
        self.karma_placed_shapes(actor, WithoutProps::Skip).map_or_else(Vec::new, |(shapes, _, _)| shapes)
    }

    pub(crate) fn karma_mesh(&mut self, mesh: ObjectId) -> Option<Arc<MeshShape>> {
        if let Some(shape) = self.karma.meshes.get(mesh) {
            return shape.clone();
        }
        let path = self.store.object(mesh).path.clone();
        let read = |pkg: &Package, data: &[u8], export: usize| {
            let e = pkg.exports.get(export)?;
            let m = read_static_mesh(pkg, data, e).ok()?;
            let reference = m.physics_props;
            let props = usize::try_from(reference - 1).ok().and_then(|i| pkg.exports.get(i));
            let props = props.and_then(|p| read_kmesh_props(pkg, data, p).ok());
            let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
            for p in &m.positions {
                for i in 0..3 {
                    min[i] = min[i].min(p[i]);
                    max[i] = max[i].max(p[i]);
                }
            }
            let mut cornered = vec![false; m.positions.len()];
            for &i in m.collision_triangles.iter().flatten() {
                if let Some(corner) = cornered.get_mut(i as usize) {
                    *corner = true;
                }
            }
            let hull: Vec<[f32; 3]> = m.positions.iter().zip(&cornered).filter(|&(_, &corner)| corner).map(|(&p, _)| p).collect();
            (!m.positions.is_empty()).then(|| Arc::new(MeshShape { props, use_simple_collision: m.use_simple_karma_collision, min: min.into(), max: max.into(), points: m.positions, hull }))
        };
        let shape = match self.loader.loaded_export_by_path_of_class(&path, crate::bones::STATIC_MESH) {
            Some((package, export)) => {
                let loaded = self.loader.package(package);
                read(&loaded.package, &loaded.data, export)
            }
            None => self.side_export(&path).and_then(|(side, export)| read(&side.package, &side.data, export)),
        };
        self.karma.meshes.insert(mesh, shape.clone());
        shape
    }

    pub(crate) fn karma_native(&mut self, native: group::Karma, this: ObjectId, args: &mut [Value]) -> Result<Option<Value>, Error> {
        if matches!(native, group::Karma::KWake | group::Karma::KAddImpulse) && self.store.read_or(this, classes::Actor::bStasis, false) {
            self.store.set(this, classes::Actor::bStasis, Value::Bool(false));
        }
        if let Some(result) = self.ragdoll_native(native, this, args) {
            return result;
        }
        let params = self.store.read_or(this, classes::Actor::KParams, None);
        let body = self.karma_body(this);
        if body_command(&mut self.karma.world, native, body, args) {
            return Ok(None);
        }
        match native {
            group::Karma::KSetBlockKarma => {
                let block = bool_arg(args, 0);
                if block != self.store.read_or(this, classes::Actor::bBlockKarma, false) && !self.store.is_a(this, crate::Kind::KConstraint) {
                    self.store.set(this, classes::Actor::bBlockKarma, Value::Bool(block));
                    if let (Some(world), Some(body)) = (self.karma.world.as_mut(), body) {
                        world.set_collision(body, block);
                    }
                    if self.karma.world.is_some() {
                        self.karma_update_model(this);
                    }
                }
            }
            group::Karma::KEnableCollision | group::Karma::KDisableCollision => {
                let Some(other) = object_arg(args, 0).filter(|&other| other != this) else { return Ok(None) };
                let (mine, theirs) = (self.karma_solids(this), self.karma_solids(other));
                if let Some(world) = self.karma.world.as_mut() {
                    let enabled = native == group::Karma::KEnableCollision;
                    for &a in &mine {
                        for &b in &theirs {
                            world.set_pair_collision(a, b, enabled);
                        }
                    }
                }
            }
            group::Karma::KGetCOMPosition => {
                let centre = match (self.karma.world.as_ref(), body) {
                    (Some(w), Some(id)) => w.center_of_mass(id),
                    _ => None,
                };
                if let (Some(centre), Some(out)) = (centre, args.first_mut()) {
                    *out = Value::Vector(centre);
                }
            }
            group::Karma::KSetFriction | group::Karma::KSetRestitution => {
                self.karma_params_native(native, params, body, args)?;
                self.karma_model_material(this);
            }
            _ => return self.karma_params_native(native, params, body, args),
        }
        Ok(None)
    }

    fn karma_params_native(&mut self, native: group::Karma, params: Option<ObjectId>, body: Option<BodyId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        let param = |vm: &Self, name: Field<f32>| params.map_or(0.0, |k| vm.store.read_or(k, name, 0.0));
        let karma = params.filter(|&k| self.store.is_a(k, crate::Kind::KarmaParams));
        let world = &mut self.karma.world;
        let value = match native {
            group::Karma::KSetMass => {
                let mass = float_arg(args, 0);
                change_body(world, karma.and(body), move |w, id| w.set_mass(id, mass.max(1e-3)));
                set_param(&mut self.store, karma, classes::KarmaParams::KMass, Value::Float(mass));
                None
            }
            group::Karma::KGetMass => Some(Value::Float(karma.map_or(0.0, |k| self.store.read_or(k, classes::KarmaParams::KMass, 0.0)))),
            group::Karma::KSetFriction => {
                let friction = float_arg(args, 0);
                change_body(world, body, move |w, id| w.set_friction(id, friction));
                set_param(&mut self.store, params, classes::KarmaParamsCollision::KFriction, Value::Float(friction));
                None
            }
            group::Karma::KSetRestitution => {
                let restitution = float_arg(args, 0);
                change_body(world, body, move |w, id| w.set_restitution(id, restitution));
                set_param(&mut self.store, params, classes::KarmaParamsCollision::KRestitution, Value::Float(restitution));
                None
            }
            group::Karma::KSetDampingProps => {
                let (linear, angular) = (float_arg(args, 0), float_arg(args, 1));
                change_body(&mut self.karma.world, karma.and(body), move |w, id| w.set_damping(id, linear, angular));
                set_param(&mut self.store, karma, classes::KarmaParams::KLinearDamping, Value::Float(linear));
                set_param(&mut self.store, karma, classes::KarmaParams::KAngularDamping, Value::Float(angular));
                None
            }
            group::Karma::KGetDampingProps => {
                if let Some(k) = karma {
                    for (slot, property) in [(0, classes::KarmaParams::KLinearDamping), (1, classes::KarmaParams::KAngularDamping)] {
                        if let Some(out) = args.get_mut(slot) {
                            *out = Value::Float(self.store.read_or(k, property, 0.0));
                        }
                    }
                }
                None
            }
            group::Karma::KGetFriction => Some(Value::Float(param(self, classes::KarmaParamsCollision::KFriction))),
            group::Karma::KGetRestitution => Some(Value::Float(param(self, classes::KarmaParamsCollision::KRestitution))),
            group::Karma::KSetImpactThreshold => {
                set_param(&mut self.store, params, classes::KarmaParamsCollision::KImpactThreshold, Value::Float(float_arg(args, 0)));
                None
            }
            group::Karma::KGetImpactThreshold => Some(Value::Float(param(self, classes::KarmaParamsCollision::KImpactThreshold))),
            group::Karma::KSetStayUpright => {
                let (upright, allow) = (bool_arg(args, 0), bool_arg(args, 1));
                change_body(world, karma.and(body), move |w, id| w.set_stay_upright(id, upright, allow));
                set_param(&mut self.store, karma, classes::KarmaParams::bKStayUpright, Value::Bool(upright));
                set_param(&mut self.store, karma, classes::KarmaParams::bKAllowRotate, Value::Bool(allow));
                None
            }
            _ => return Err(Error::unknown_native(native)),
        };
        Ok(value)
    }
}

fn body_command(world: &mut Option<World>, native: group::Karma, body: Option<BodyId>, args: &[Value]) -> bool {
    let v = |n: usize| vec3(args.get(n));
    match native {
        group::Karma::KAddImpulse => {
            let (impulse, at) = (v(0).map(|c| c * IMPULSE_SCALE), v(1));
            change_body(world, body, move |w, id| w.apply_impulse(id, impulse, Some(at)));
        }
        group::Karma::KAddForce => {
            let force = v(0).map(|c| c * FORCE_SCALE);
            let at = Some(v(1)).filter(|p| *p != [0.0; 3].into());
            change_body(world, body, move |w, id| w.add_force(id, force, at));
        }
        group::Karma::KAddTorque => {
            let torque = v(0).map(|c| c * TORQUE_SCALE);
            change_body(world, body, move |w, id| w.add_torque(id, torque));
        }
        group::Karma::KWake => change_body(world, body, World::wake),
        group::Karma::KDisableKarma => change_body(world, body, World::disable),
        _ => return false,
    }
    true
}

fn karma_role(store: &ObjectStore, actor: ObjectId) -> Role {
    let role = match store.physics_of(actor) {
        Some(EPhysics::Karma) if store.is_a(actor, crate::Kind::KConstraint) => Role::Joint,
        Some(EPhysics::Karma) => Role::Body,
        Some(EPhysics::KarmaRagDoll) => Role::Ragdoll,
        Some(EPhysics::Projectile) => Role::Flying,
        _ => return Role::Neither,
    };
    if store.is_a(actor, crate::Kind::Actor) && !store.is_deleted(actor) { role } else { Role::Neither }
}

fn change_body(world: &mut Option<World>, body: Option<BodyId>, change: impl FnOnce(&mut World, BodyId)) {
    if let (Some(world), Some(id)) = (world.as_mut(), body) {
        change(world, id);
    }
}

fn set_param<T: Typed>(store: &mut ObjectStore, params: Option<ObjectId>, field: Field<T>, value: Value) {
    if let Some(k) = params {
        store.set(k, field, value);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use p2_package::Loader;
    use p2_test_package::{PackageBuilder, PropertyType};

    use super::{Role, karma_role};
    use crate::enums::EPhysics;
    use crate::native_id::group;
    use crate::{ObjectId, Value, Vm, classes};

    fn full_walk(vm: &Vm<Arc<Loader>>) -> [Vec<ObjectId>; 4] {
        let mut lists: [Vec<ObjectId>; 4] = Default::default();
        for actor in vm.actors() {
            let list = match karma_role(&vm.store, actor) {
                Role::Body => 0,
                Role::Joint => 1,
                Role::Ragdoll => 2,
                Role::Flying => 3,
                Role::Neither => continue,
            };
            lists[list].push(actor);
        }
        lists
    }

    #[test]
    fn kept_roles_match_a_full_walk_through_writes_spawns_removals_and_stamps() {
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.property(actor, "Physics", PropertyType::Byte, 0);
        package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
        package.class("KConstraint", Some(actor));
        let dir = package.write_to_temp("karma-kept-roles").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let kinds = ["Actor", "KConstraint"].map(|name| vm.find_class("Fixture", name).unwrap());
        let mut actors: Vec<ObjectId> = (0..8).map(|i| vm.new_object(kinds[i % 2], None)).collect();
        let physics = [EPhysics::Karma, EPhysics::KarmaRagDoll, EPhysics::Projectile, EPhysics::Walking, EPhysics::None];
        for step in 0..24 {
            let target = actors[step * 3 % actors.len()];
            vm.store.set(target, classes::Actor::Physics, Value::Byte(physics[step % physics.len()] as u8));
            match step {
                7 => {
                    vm.store.set(actors[2], classes::Actor::bDeleteMe, Value::Bool(true));
                }
                11 => actors.push(vm.new_object(kinds[0], None)),
                15 => {
                    vm.store.actor_ids.remove(&actors[5]);
                }
                _ => {}
            }
            if step % 3 == 0 {
                vm.store.next_stamp();
            }
            let mut bodies = Vec::new();
            let (joints, ragdolls, flying) = vm.karma_roles(&mut bodies);
            assert_eq!([bodies, joints, ragdolls, flying], full_walk(&vm), "step {step}");
        }
    }

    #[test]
    fn a_body_needs_karma_params_and_mesh_props_or_full_params() {
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.property(actor, "Physics", PropertyType::Byte, 0);
        package.property(actor, "KParams", PropertyType::Object, 0);
        package.property(actor, "StaticMesh", PropertyType::Object, 0);
        let collision = package.class("KarmaParamsCollision", None);
        let params = package.class("KarmaParams", Some(collision));
        package.class("KarmaParamsRBFull", Some(params));
        let dir = package.write_to_temp("karma-body-refusals").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let [actor, collision, params, full] = ["Actor", "KarmaParamsCollision", "KarmaParams", "KarmaParamsRBFull"].map(|name| vm.find_class("Fixture", name).unwrap());
        for (kparams, made) in [(None, false), (Some(collision), false), (Some(params), false), (Some(full), true)] {
            let prop = vm.new_object(actor, None);
            vm.store.set(prop, classes::Actor::Physics, Value::Byte(EPhysics::Karma as u8));
            if let Some(class) = kparams {
                let k = vm.new_object(class, None);
                vm.store.set(prop, classes::Actor::KParams, Value::Object(Some(k)));
            }
            assert_eq!(vm.karma_body(prop).is_some(), made, "{kparams:?}");
            assert_eq!(vm.karma.failed.contains(&prop), !made, "{kparams:?}");
        }
    }

    #[test]
    fn a_pawn_that_blocks_karma_gets_a_moving_ball_of_its_smaller_collision_size() {
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.property(actor, "bBlockKarma", PropertyType::Bool, 0);
        for name in ["CollisionRadius", "CollisionHeight"] {
            package.property(actor, name, PropertyType::Float, 0);
        }
        package.class("Pawn", Some(actor));
        let dir = package.write_to_temp("karma-pawn-model").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Pawn").unwrap();
        let pawn = vm.new_object(class, None);
        vm.store.set(pawn, classes::Actor::CollisionRadius, Value::Float(25.0));
        vm.store.set(pawn, classes::Actor::CollisionHeight, Value::Float(18.0));
        assert_eq!(vm.karma_pawn_radius(pawn), Some(18.0));
        vm.karma_world();
        for block in [true, false] {
            vm.store.set(pawn, classes::Actor::bBlockKarma, Value::Bool(block));
            vm.karma_update_model(pawn);
            vm.karma_movers_tick();
            assert_eq!(vm.karma.movers.get(&pawn).copied().flatten().is_some(), block);
        }
    }

    #[test]
    fn a_ragdoll_native_on_an_actor_without_a_skeletal_mesh_says_so() {
        let mut package = PackageBuilder::new("Fixture");
        package.class("Actor", None);
        let dir = package.write_to_temp("karma-no-skeletal-mesh").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let actor = vm.new_object(class, None);
        for (native, text) in [(group::Karma::KSetSkelVel, "(Karma:) KSetSkelVelocity: No skeletal mesh."), (group::Karma::KFreezeRagdoll, "(Karma:) KFreezeRagdoll: No skeletal mesh.")] {
            assert!(vm.ragdoll_native(native, actor, &[]).is_some());
            assert_eq!(vm.diagnostics.log.last().map(String::as_str), Some(text));
        }
    }
}
