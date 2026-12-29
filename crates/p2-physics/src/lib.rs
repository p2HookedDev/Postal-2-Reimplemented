//! Positions in Unreal units and axes (Z up); rotations are quaternions (X, Y, Z, W).

#![forbid(unsafe_code)]

use std::sync::{Mutex, PoisonError};

use rapier3d::data::Coarena;
use rapier3d::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

mod bodies;
mod joints;
mod level_contact;
mod parts;
mod ragdoll;
mod stepping;
mod wheels;

pub use wheels::{TireMaterial, WheelControl, WheelState};

pub use joints::{HingeDrive, HingeMotor, JointCollision, JointFrame, JointId, JointKind, PlacedJoint, Steering, Suspension};
pub use parts::{Parts, SegmentHit};
pub use ragdoll::{JointLimit, JointParams, PartParams, RagdollParams, AngularLimit, shapes_inertia};

pub const UNITS_PER_METER: f32 = 50.0;
/// Fixed, as a varying step keeps resting piles trembling awake; at 30 Hz ragdolls sink on landing.
const STEP: f32 = 1.0 / 60.0;
const MAX_STEPS: u32 = 30;

fn steps_owed(owed: f32) -> (u32, f32) {
    let steps = (owed / STEP + 1e-3) as u32;
    if steps > MAX_STEPS { (MAX_STEPS, 0.0) } else { (steps, (owed - steps as f32 * STEP).max(0.0)) }
}
const LEVEL_FRICTION: f32 = 1.0;
const LEVEL_RESTITUTION: f32 = 0.0;
const MOVER_REACH: f32 = 16.0;

fn to_rapier(v: p2_math::Vector) -> Vector {
    Vector::from_array(v.into())
}

fn from_rapier(v: Vector) -> p2_math::Vector {
    v.to_array().into()
}

fn pose(location: p2_math::Vector, rotation: [f32; 4]) -> Pose {
    Pose::from_parts(to_rapier(location), Rotation::from_array(rotation).normalize())
}

fn vectors(points: &[[f32; 3]]) -> Vec<Vector> {
    points.iter().copied().map(Vector::from_array).collect()
}

fn body_pair(a: RigidBodyHandle, b: RigidBodyHandle) -> (RigidBodyHandle, RigidBodyHandle) {
    if a.into_raw_parts() <= b.into_raw_parts() { (a, b) } else { (b, a) }
}

fn with_material(builder: ColliderBuilder, friction: f32, restitution: f32) -> ColliderBuilder {
    builder
        .friction(friction)
        .restitution(restitution)
        .friction_combine_rule(CoefficientCombineRule::Multiply)
        .restitution_combine_rule(CoefficientCombineRule::Multiply)
}

fn body_collider(builder: ColliderBuilder, friction: f32, restitution: f32) -> ColliderBuilder {
    with_material(builder, friction, restitution)
        .active_events(ActiveEvents::COLLISION_EVENTS)
        .active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS | ActiveHooks::MODIFY_SOLVER_CONTACTS)
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("static mesh: {0}")]
    Mesh(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Box(p2_math::Vector),
    Sphere(p2_math::Vector, f32),
    Capsule(p2_math::Vector, p2_math::Vector, f32),
    Hull(Vec<[f32; 3]>),
    Mesh(Vec<[[f32; 3]; 3]>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct BodyParams {
    pub shapes: Vec<Shape>,
    pub location: p2_math::Vector,
    pub rotation: [f32; 4],
    pub mass: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub friction: f32,
    pub restitution: f32,
    pub bounce: Bounce,
    pub asleep: bool,
    pub stay_upright: bool,
    pub allow_yaw: bool,
    pub inertia: Inertia,
    pub com_offset: p2_math::Vector,
}

/// A tensor is per unit of mass, in Unreal units squared, ordered xx, xy, xz, yy, yz, zz in the body's frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Inertia {
    Shape,
    Spherical,
    Tensor([f32; 6]),
}

impl Inertia {
    pub fn sphere_of(tensor: [f32; 6]) -> Self {
        let moment = tensor[0].max(tensor[3]).max(tensor[5]);
        Self::Tensor([moment, 0.0, 0.0, moment, 0.0, moment])
    }
}

const KARMA_CONTACT: SpringCoefficients<Real> = SpringCoefficients { natural_frequency: 5.5, damping_ratio: 2.6 };
const MAX_CORRECTION: Real = 20.0;

/// Retail multiplies restitutions and the level's is zero, so props never bounce off it; our effects still do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bounce {
    Multiplied,
    Own,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BodyId(RigidBodyHandle);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StaticId(ColliderHandle);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Solid {
    Body(BodyId),
    Static(StaticId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impact {
    pub body: Solid,
    pub other: Option<Solid>,
    pub position: p2_math::Vector,
    pub velocity: p2_math::Vector,
    pub normal: p2_math::Vector,
}

struct Started {
    colliders: [ColliderHandle; 2],
    velocities: [Vector; 2],
}

#[derive(Default)]
struct Hooks {
    tires: FxHashMap<RigidBodyHandle, wheels::Tire>,
    started: Mutex<Vec<Started>>,
    impacts: Mutex<Vec<Impact>>,
    disabled: FxHashSet<(RigidBodyHandle, RigidBodyHandle)>,
    disabled_statics: FxHashSet<(RigidBodyHandle, ColliderHandle)>,
    level_only: FxHashSet<RigidBodyHandle>,
    no_level: FxHashSet<RigidBodyHandle>,
    movers: FxHashSet<RigidBodyHandle>,
    loose_only: FxHashSet<ColliderHandle>,
    ever_joined: FxHashSet<RigidBodyHandle>,
}

/// Unlike retail, loose bodies stop on a static mesh without `bBlockKarma`; a body ever held by a joint passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocks {
    AllBodies,
    LooseBodies,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contacts {
    All,
    LevelOnly,
}

impl Hooks {
    fn allows_contact(&self, body: RigidBodyHandle, other: Solid, colliders: &ColliderSet) -> bool {
        let refused = match other {
            Solid::Body(BodyId(other)) => {
                self.disabled.contains(&body_pair(body, other))
                    || ((self.level_only.contains(&body) || self.level_only.contains(&other)) && !self.movers.contains(&body) && !self.movers.contains(&other))
            }
            Solid::Static(StaticId(other)) => {
                self.disabled_statics.contains(&(body, other))
                    || (self.ever_joined.contains(&body) && self.loose_only.contains(&other))
                    || (self.no_level.contains(&body) && colliders.get(other).is_some_and(|c| c.user_data == level_contact::ONE_SIDED))
            }
        };
        !refused
    }

    fn record_impacts(&self, context: &ContactModificationContext) {
        let ModifiableContacts::Rigid(contacts) = &context.contacts else { return };
        let dynamic = |body: Option<RigidBodyHandle>| body.is_some_and(|handle| context.bodies.get(handle).is_some_and(RigidBody::is_dynamic));
        let sides = [(context.rigid_body1, context.collider1), (context.rigid_body2, context.collider2)];
        let (first, second, normal) = match (dynamic(context.rigid_body1), dynamic(context.rigid_body2)) {
            (true, _) => (sides[0], sides[1], -*contacts.normal),
            (false, true) => (sides[1], sides[0], *contacts.normal),
            (false, false) => return,
        };
        let velocity = |body: Option<RigidBodyHandle>, point: Vector| body.and_then(|handle| context.bodies.get(handle)).map_or(Vector::ZERO, |body| body.velocity_at_point(point));
        let fastest = contacts
            .solver_contacts
            .iter()
            .map(|contact| (contact.anchor1, velocity(second.0, contact.anchor1) - velocity(first.0, contact.anchor1)))
            .max_by(|a, b| a.1.length_squared().total_cmp(&b.1.length_squared()));
        let Some((point, relative)) = fastest else { return };
        let solid = |(body, collider): (Option<RigidBodyHandle>, ColliderHandle)| match body {
            Some(handle) => Some(Solid::Body(BodyId(handle))),
            None if context.colliders.get(collider).is_some_and(|c| c.user_data == level_contact::ONE_SIDED) => None,
            None => Some(Solid::Static(StaticId(collider))),
        };
        let mut impacts = self.impacts.lock().unwrap_or_else(PoisonError::into_inner);
        for (this, other) in [(first, second), (second, first)] {
            if let Some(body) = solid(this) {
                impacts.push(Impact { body, other: solid(other), position: from_rapier(point), velocity: from_rapier(relative), normal: from_rapier(normal) });
            }
        }
    }
}

impl EventHandler for Hooks {
    fn handle_collision_event(&self, bodies: &RigidBodySet, colliders: &ColliderSet, event: CollisionEvent, pair: Option<&ContactPair>) {
        let (CollisionEvent::Started(..), Some(pair)) = (event, pair) else { return };
        let velocity = |c: ColliderHandle| {
            let body = colliders.get(c).and_then(Collider::parent).and_then(|h| bodies.get(h));
            body.map_or(Vector::ZERO, RigidBody::linvel)
        };
        let colliders = [pair.collider1, pair.collider2];
        let velocities = colliders.map(velocity);
        self.started.lock().unwrap_or_else(PoisonError::into_inner).push(Started { colliders, velocities });
    }

    fn handle_contact_force_event(&self, _: Real, _: &RigidBodySet, _: &ColliderSet, _: &ContactPair, _: Real) {}

    fn handle_soft_body_tear_event(&self, _: &SoftBodySet, _: &SoftBodyTearEvent) {}
}

impl PhysicsHooks for Hooks {
    fn filter_contact_pair(&self, context: &PairFilterContext) -> Option<SolverFlags> {
        let allowed = match (context.rigid_body1, context.rigid_body2) {
            (Some(a), Some(b)) => self.allows_contact(a, Solid::Body(BodyId(b)), context.colliders),
            (Some(body), None) => self.allows_contact(body, Solid::Static(StaticId(context.collider2)), context.colliders),
            (None, Some(body)) => self.allows_contact(body, Solid::Static(StaticId(context.collider1)), context.colliders),
            (None, None) => true,
        };
        allowed.then_some(SolverFlags::COMPUTE_RIGID_IMPULSES)
    }

    fn modify_solver_contacts(&self, context: &mut ContactModificationContext) {
        level_contact::push_to_front(context);
        if !self.tires.is_empty() {
            self.tire_contact(context);
        }
        self.record_impacts(context);
    }
}

pub struct World {
    gravity: Vector,
    parameters: IntegrationParameters,
    pipeline: PhysicsPipeline,
    islands: IslandManager,
    broad_phase: DefaultBroadPhase,
    narrow_phase: NarrowPhase,
    bodies: RigidBodySet,
    colliders: ColliderSet,
    impulse_joints: ImpulseJointSet,
    multibody_joints: MultibodyJointSet,
    soft_bodies: SoftBodySet,
    ccd: CCDSolver,
    hooks: Hooks,
    /// Dormant bodies stay fixed until woken: Rapier alone would wake a sleeping body as soon as its first contacts appear.
    dormant: FxHashSet<RigidBodyHandle>,
    /// The linear and angular velocity a disabled body takes back when woken; Rapier zeroes a fixed body's.
    held: FxHashMap<RigidBodyHandle, (Vector, Vector)>,
    pending_impulses: FxHashMap<RigidBodyHandle, Vector>,
    forced: Vec<RigidBodyHandle>,
    level: Vec<ColliderHandle>,
    started: Vec<Started>,
    moving: FxHashMap<RigidBodyHandle, Pose>,
    pending_poses: FxHashSet<RigidBodyHandle>,
    cones: Vec<ragdoll::Cone>,
    side_motors: FxHashMap<ImpulseJointHandle, ImpulseJointHandle>,
    wheels: FxHashMap<ImpulseJointHandle, wheels::Wheel>,
    ragdolls: Vec<ragdoll::Resting>,
    rest_poses: Vec<Pose>,
    ground: Option<RigidBodyHandle>,
    pub rest_broken: [u32; 2],
    pub wakes: u32,
    owed: f32,
    before: Coarena<Pose>,
    motion: FxHashMap<RigidBodyHandle, stepping::Motion>,
}

impl World {
    pub fn new(gravity: p2_math::Vector) -> Self {
        Self::with_threads(gravity, std::thread::available_parallelism().map_or(2, |cores| cores.get() / 4).clamp(2, 4))
    }

    pub fn with_threads(gravity: p2_math::Vector, threads: usize) -> Self {
        let parameters = IntegrationParameters {
            length_unit: UNITS_PER_METER,
            static_contact_softness: KARMA_CONTACT,
            normalized_max_corrective_velocity: MAX_CORRECTION,
            ..IntegrationParameters::default()
        };
        let mut pipeline = PhysicsPipeline::new();
        pipeline.configure_thread_pool(threads).ok();
        Self {
            gravity: to_rapier(gravity),
            parameters,
            pipeline,
            islands: IslandManager::new(),
            broad_phase: DefaultBroadPhase::new(),
            narrow_phase: NarrowPhase::new(),
            bodies: RigidBodySet::new(),
            colliders: ColliderSet::new(),
            impulse_joints: ImpulseJointSet::new(),
            multibody_joints: MultibodyJointSet::new(),
            soft_bodies: SoftBodySet::new(),
            ccd: CCDSolver::new(),
            hooks: Hooks::default(),
            dormant: FxHashSet::default(),
            held: FxHashMap::default(),
            pending_impulses: FxHashMap::default(),
            forced: Vec::new(),
            level: Vec::new(),
            started: Vec::new(),
            moving: FxHashMap::default(),
            pending_poses: FxHashSet::default(),
            cones: Vec::new(),
            side_motors: FxHashMap::default(),
            wheels: FxHashMap::default(),
            ragdolls: Vec::new(),
            rest_poses: Vec::new(),
            ground: None,
            rest_broken: [0; 2],
            wakes: 0,
            owed: 0.0,
            before: Coarena::new(),
            motion: FxHashMap::default(),
        }
    }

    fn pose_endpoints(&self, id: BodyId) -> Option<(&Pose, &Pose)> {
        let now = self.bodies.get(id.0)?.position();
        Some((self.before.get(id.0.0).unwrap_or(now), now))
    }

    pub fn is_interpolating(&self, id: BodyId) -> bool {
        self.pose_endpoints(id).is_some_and(|(before, now)| before != now)
    }

    pub fn pose(&self, id: BodyId) -> Option<(p2_math::Vector, [f32; 4])> {
        let (before, now) = self.pose_endpoints(id)?;
        let shown = if before == now { *now } else { before.lerp(now, self.owed / STEP) };
        Some((from_rapier(shown.translation), shown.rotation.to_array()))
    }

    pub fn velocity(&self, id: BodyId) -> Option<p2_math::Vector> {
        Some(from_rapier(self.bodies.get(id.0)?.linvel()))
    }

    pub fn center_of_mass(&self, id: BodyId) -> Option<p2_math::Vector> {
        Some(from_rapier(self.bodies.get(id.0)?.center_of_mass()))
    }

    pub fn is_sleeping(&self, id: BodyId) -> bool {
        self.dormant.contains(&id.0) || self.bodies.get(id.0).is_some_and(RigidBody::is_sleeping)
    }
}

fn collider(shape: &Shape) -> Option<ColliderBuilder> {
    match shape {
        Shape::Box(p2_math::Vector { x, y, z }) => Some(ColliderBuilder::cuboid(*x, *y, *z)),
        Shape::Sphere(center, radius) => Some(ColliderBuilder::ball(*radius).translation(to_rapier(*center))),
        Shape::Capsule(a, b, radius) => Some(ColliderBuilder::capsule_from_endpoints(to_rapier(*a), to_rapier(*b), *radius)),
        Shape::Hull(points) => ColliderBuilder::convex_hull(&vectors(points)),
        Shape::Mesh(triangles) => {
            let indices = (0..triangles.len() as u32).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
            let flags = TriMeshFlags::MERGE_DUPLICATE_VERTICES | TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED | TriMeshFlags::DELETE_DEGENERATE_TRIANGLES;
            ColliderBuilder::trimesh_with_flags(vectors(triangles.as_flattened()), indices, flags).ok()
        }
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-physics/lib.rs"]
mod tests;
