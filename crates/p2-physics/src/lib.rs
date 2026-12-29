//! Positions in Unreal units and axes (Z up); rotations are quaternions (X, Y, Z, W).

#![forbid(unsafe_code)]

use std::sync::{Mutex, PoisonError};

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
        if let (Some(a), Some(b)) = (context.rigid_body1, context.rigid_body2)
            && (self.disabled.contains(&body_pair(a, b))
                || (!self.movers.contains(&a) && !self.movers.contains(&b) && (self.level_only.contains(&a) || self.level_only.contains(&b))))
        {
            return None;
        }
        if !self.disabled_statics.is_empty() {
            let off = |body: Option<RigidBodyHandle>, other: ColliderHandle| body.is_some_and(|b| self.disabled_statics.contains(&(b, other)));
            if off(context.rigid_body1, context.collider2) || off(context.rigid_body2, context.collider1) {
                return None;
            }
        }
        if !self.ever_joined.is_empty() {
            let passes = |body: Option<RigidBodyHandle>, other: ColliderHandle| body.is_some_and(|b| self.ever_joined.contains(&b)) && self.loose_only.contains(&other);
            if passes(context.rigid_body1, context.collider2) || passes(context.rigid_body2, context.collider1) {
                return None;
            }
        }
        if !self.no_level.is_empty() {
            let level_mesh = |collider: ColliderHandle| context.colliders.get(collider).is_some_and(|c| c.user_data == level_contact::ONE_SIDED);
            let off_level = |body: Option<RigidBodyHandle>, other: ColliderHandle| body.is_some_and(|b| self.no_level.contains(&b)) && level_mesh(other);
            if off_level(context.rigid_body1, context.collider2) || off_level(context.rigid_body2, context.collider1) {
                return None;
            }
        }
        Some(SolverFlags::COMPUTE_RIGID_IMPULSES)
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
    cones: Vec<ragdoll::Cone>,
    side_motors: FxHashMap<ImpulseJointHandle, ImpulseJointHandle>,
    wheels: FxHashMap<ImpulseJointHandle, wheels::Wheel>,
    ragdolls: Vec<ragdoll::Resting>,
    rest_poses: Vec<Pose>,
    ground: Option<RigidBodyHandle>,
    pub rest_broken: [u32; 2],
    pub wakes: u32,
    owed: f32,
    before: FxHashMap<RigidBodyHandle, Pose>,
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
            cones: Vec::new(),
            side_motors: FxHashMap::default(),
            wheels: FxHashMap::default(),
            ragdolls: Vec::new(),
            rest_poses: Vec::new(),
            ground: None,
            rest_broken: [0; 2],
            wakes: 0,
            owed: 0.0,
            before: FxHashMap::default(),
            motion: FxHashMap::default(),
        }
    }

    pub fn pose(&self, id: BodyId) -> Option<(p2_math::Vector, [f32; 4])> {
        let body = self.bodies.get(id.0)?;
        let now = body.position();
        let shown = self.before.get(&id.0).map_or(*now, |before| before.lerp(now, self.owed / STEP));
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
mod tests {
    use super::*;

    #[test]
    fn steps_are_whole_and_the_rest_stays_owed() {
        assert_eq!(steps_owed(STEP), (1, 0.0));
        assert_eq!(steps_owed(STEP * 0.6), (0, STEP * 0.6));
        let (steps, owed) = steps_owed(STEP * 2.6);
        assert!(steps == 2 && (owed - STEP * 0.6).abs() < 1e-6, "{steps} {owed}");
        assert_eq!(steps_owed(2.0), (MAX_STEPS, 0.0));
    }

    #[test]
    fn a_removed_static_drops_what_rested_on_it() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let corners: Vec<[f32; 3]> = [-200.0f32, 200.0].into_iter().flat_map(|x| [-200.0f32, 200.0].into_iter().flat_map(move |y| [-20.0f32, 0.0].map(|z| [x, y, z]))).collect();
        let floor = world.add_static_hull(&corners).unwrap();
        let body = world.add_body(&crate_box([0.0, 0.0, 40.0].into()));
        for _ in 0..240 {
            world.step(STEP);
        }
        assert!(world.pose(body).unwrap().0.z > 0.0);
        world.remove_static(floor);
        for _ in 0..60 {
            world.step(STEP);
        }
        assert!(world.pose(body).unwrap().0.z < -20.0);
    }

    #[test]
    fn a_body_rests_on_a_static_triangle_mesh_given_in_world_space() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let slab = Shape::Mesh(vec![[[-200.0, -200.0, 8.0], [200.0, -200.0, 8.0], [200.0, 200.0, 8.0]], [[-200.0, -200.0, 8.0], [200.0, 200.0, 8.0], [-200.0, 200.0, 8.0]]]);
        world.add_static_shape(&slab, p2_math::Vector::ZERO, [0.0, 0.0, 0.0, 1.0], Blocks::AllBodies).unwrap();
        let body = world.add_body(&crate_box([0.0, 0.0, 60.0].into()));
        for _ in 0..240 {
            world.step(STEP);
        }
        let z = world.pose(body).unwrap().0.z;
        assert!((z - 24.0).abs() < 2.0, "{z}");
    }

    #[test]
    fn a_falling_body_moves_between_steps() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let body = world.add_body(&crate_box([0.0, 0.0, 500.0].into()));
        for _ in 0..6 {
            world.step(STEP);
        }
        let mut last = world.pose(body).unwrap().0.z;
        for _ in 0..12 {
            world.step(STEP / 4.0);
            let now = world.pose(body).unwrap().0.z;
            assert!(now < last - 0.1, "{now} after {last}");
            last = now;
        }
    }

    fn crate_box(location: p2_math::Vector) -> BodyParams {
        BodyParams {
            shapes: vec![Shape::Box([16.0; 3].into())],
            location,
            rotation: [0.0, 0.0, 0.0, 1.0],
            mass: 10.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            friction: 0.8,
            restitution: 0.0,
            bounce: Bounce::Multiplied,
            asleep: false,
            stay_upright: false,
            allow_yaw: false,
            inertia: Inertia::Shape,
            com_offset: p2_math::Vector::ZERO,
        }
    }

    fn floor(world: &mut World) {
        let vertices = [[-1000.0, -1000.0, 0.0], [1000.0, -1000.0, 0.0], [1000.0, 1000.0, 0.0], [-1000.0, 1000.0, 0.0]];
        world.add_static_mesh(&vertices, vec![[0, 1, 2], [0, 2, 3]]).unwrap();
    }

    #[test]
    fn a_prop_stops_on_the_level_and_our_own_bodies_bounce_off_it() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let springy = |x: f32, bounce: Bounce| BodyParams { restitution: 1.0, bounce, ..crate_box([x, 0.0, 200.0].into()) };
        let bodies = [Bounce::Multiplied, Bounce::Own].map(|bounce| world.add_body(&springy(if bounce == Bounce::Own { 300.0 } else { 0.0 }, bounce)));
        let mut highest = [0.0_f32; 2];
        let mut landed = [false; 2];
        for _ in 0..90 {
            world.step(STEP);
            for ((&body, high), down) in bodies.iter().zip(&mut highest).zip(&mut landed) {
                let z = world.pose(body).unwrap().0.z;
                *down |= z < 20.0;
                if *down {
                    *high = high.max(z);
                }
            }
        }
        assert!(highest[0] < 25.0 && highest[1] > 100.0, "highest after landing: prop {}, own {}", highest[0], highest[1]);
    }

    #[test]
    fn box_falls_onto_the_floor_and_rests() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let body = world.add_body(&crate_box([0.0, 0.0, 200.0].into()));
        let mut impacts = Vec::new();
        for _ in 0..180 {
            impacts.extend(world.step(1.0 / 60.0));
        }
        let (p2_math::Vector { x, y, z }, _) = world.pose(body).unwrap();
        assert!((z - 16.0).abs() < 2.0 && x.abs() < 1.0 && y.abs() < 1.0, "rests at {x} {y} {z}");
        let hit = impacts.first().expect("impact");
        assert!(hit.body == Solid::Body(body) && hit.other.is_none() && hit.velocity[2] > 300.0 && hit.normal[2] > 0.9, "{hit:?}");
        assert!(impacts.iter().all(|hit| hit.body == Solid::Body(body)));
    }

    fn slab_corners(x: f32) -> Vec<[f32; 3]> {
        [x - 100.0, x + 100.0].into_iter().flat_map(|x| [-100.0f32, 100.0].into_iter().flat_map(move |y| [-20.0f32, 0.0].map(|z| [x, y, z]))).collect()
    }

    #[test]
    fn a_static_model_hears_the_impact_too() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let slab = world.add_static_hull(&slab_corners(0.0)).unwrap();
        let body = world.add_body(&crate_box([0.0, 0.0, 200.0].into()));
        let impacts: Vec<Impact> = (0..120).flat_map(|_| world.step(STEP)).collect();
        let hit = impacts.iter().find(|hit| hit.body == Solid::Body(body)).expect("the body's impact");
        let heard = impacts.iter().find(|hit| hit.body == Solid::Static(slab)).expect("the slab's impact");
        assert_eq!(hit.other, Some(Solid::Static(slab)));
        assert!(heard.other == Some(Solid::Body(body)) && heard.velocity == hit.velocity && heard.normal == hit.normal, "{heard:?} {hit:?}");
    }

    #[test]
    fn a_static_model_multiplies_its_own_restitution_in() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        world.add_static_hull(&slab_corners(0.0)).unwrap();
        let springy = world.add_static_hull(&slab_corners(500.0)).unwrap();
        world.set_material(Solid::Static(springy), 1.0, 1.0);
        let bodies = [0.0, 500.0].map(|x| world.add_body(&BodyParams { restitution: 1.0, ..crate_box([x, 0.0, 200.0].into()) }));
        let mut highest = [0.0_f32; 2];
        let mut landed = [false; 2];
        for _ in 0..90 {
            world.step(STEP);
            for ((&body, high), down) in bodies.iter().zip(&mut highest).zip(&mut landed) {
                let z = world.pose(body).unwrap().0.z;
                *down |= z < 20.0;
                if *down {
                    *high = high.max(z);
                }
            }
        }
        assert!(highest[0] < 25.0 && highest[1] > 100.0, "highest after landing: plain {}, springy {}", highest[0], highest[1]);
    }

    #[test]
    fn a_box_sliding_on_the_floor_reports_its_contact_every_step() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let body = world.add_body(&crate_box([0.0, 0.0, 17.0].into()));
        for _ in 0..30 {
            world.step(1.0 / 60.0);
        }
        world.set_velocity(body, [600.0, 0.0, 0.0].into());
        let fast = (0..3).filter(|_| world.step(1.0 / 60.0).iter().any(|hit| hit.body == Solid::Body(body) && hit.velocity.size() > 300.0)).count();
        assert_eq!(fast, 3);
    }

    #[test]
    fn a_box_on_a_rising_mover_rises_with_it() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let lift = world.add_mover(&[Shape::Box([64.0, 64.0, 8.0].into())], [0.0; 3].into(), [0.0, 0.0, 0.0, 1.0]).unwrap();
        let body = world.add_body(&crate_box([0.0, 0.0, 24.0].into()));
        for _ in 0..60 {
            world.step(1.0 / 60.0);
        }
        for frame in 1..=60 {
            world.move_mover(lift, [0.0, 0.0, frame as f32 * 2.0].into(), [0.0, 0.0, 0.0, 1.0]);
            world.step(1.0 / 60.0);
        }
        let (location, _) = world.pose(body).unwrap();
        assert!((location[2] - 144.0).abs() < 4.0 && location[0].abs() < 1.0, "{location:?}");
        assert!((world.pose(lift).unwrap().0[2] - 120.0).abs() < 0.01);
    }

    #[test]
    fn a_spun_hull_turns_about_its_axis() {
        let mut world = World::new([0.0; 3].into());
        let corners = vec![[-8.0, -8.0, -8.0], [8.0, -8.0, -8.0], [8.0, 8.0, -8.0], [-8.0, 8.0, -8.0], [-8.0, -8.0, 8.0], [8.0, -8.0, 8.0], [8.0, 8.0, 8.0], [-8.0, 8.0, 8.0]];
        let body = world.add_body(&BodyParams { shapes: vec![Shape::Hull(corners)], ..crate_box([0.0; 3].into()) });
        world.set_spin(body, [0.0, 0.0, std::f32::consts::PI].into());
        world.step(0.5);
        world.step(STEP);
        let (_, [x, y, z, w]) = world.pose(body).unwrap();
        assert!(x.abs() < 0.01 && y.abs() < 0.01 && (z - w).abs() < 0.02 && z > 0.6, "{x} {y} {z} {w}");
        assert_eq!(world.gravity(), [0.0; 3].into());
    }

    #[test]
    fn asleep_body_waits_until_woken() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let body = world.add_body(&BodyParams { asleep: true, ..crate_box([0.0, 0.0, 200.0].into()) });
        let resting = world.add_body(&BodyParams { asleep: true, ..crate_box([100.0, 0.0, 15.5].into()) });
        for _ in 0..30 {
            world.step(1.0 / 30.0);
        }
        assert_eq!(world.pose(body).unwrap().0, [0.0, 0.0, 200.0].into());
        assert_eq!(world.pose(resting).unwrap().0, [100.0, 0.0, 15.5].into());
        world.wake(body);
        world.step(0.1);
        assert!(world.pose(body).unwrap().0[2] < 200.0);
        let dropped = world.add_body(&crate_box([100.0, 0.0, 120.0].into()));
        for _ in 0..30 {
            world.step(1.0 / 30.0);
        }
        assert!(world.pose(dropped).unwrap().0[2] < 100.0);
        assert!(!world.dormant.contains(&resting.0));
    }

    #[test]
    fn segment_hits_the_nearest_part() {
        let mut world = World::new([0.0; 3].into());
        let near = world.add_body(&BodyParams { asleep: true, ..crate_box([100.0, 0.0, 0.0].into()) });
        let far = world.add_body(&crate_box([200.0, 0.0, 0.0].into()));
        let parts = world.parts(&[far, near]);
        let SegmentHit { body, time, normal } = parts.segment_hit([0.0; 3].into(), [400.0, 0.0, 0.0].into()).unwrap();
        assert!(body == near && (time - 84.0 / 400.0).abs() < 1e-4 && normal[0] < -0.99, "{time} {normal:?}");
        assert!(parts.segment_hit([0.0, 50.0, 0.0].into(), [400.0, 50.0, 0.0].into()).is_none());
        assert!(world.parts(&[far]).segment_hit([0.0; 3].into(), [150.0, 0.0, 0.0].into()).is_none());
        world.set_pose(near, [100.0, 300.0, 0.0].into(), [0.0, 0.0, 0.0, 1.0]);
        assert!(parts.segment_hit([0.0; 3].into(), [150.0, 0.0, 0.0].into()).is_some());
    }

    #[test]
    fn impulse_pushes_the_box() {
        let mut world = World::new([0.0; 3].into());
        let body = world.add_body(&crate_box([0.0; 3].into()));
        world.apply_impulse(body, [1000.0, 0.0, 0.0].into(), None);
        world.step(0.1);
        let velocity = world.velocity(body).unwrap();
        assert!((velocity[0] - 100.0).abs() < 1.0, "velocity {velocity:?}");
    }

    #[test]
    fn parts_share_the_mass_and_forces_last_one_step() {
        let mut world = World::new([0.0; 3].into());
        let mut params = crate_box([0.0; 3].into());
        params.shapes.push(Shape::Sphere([0.0, 0.0, 40.0].into(), 8.0));
        let body = world.add_body(&params);
        assert!((world.mass(body).unwrap() - 10.0).abs() < 1e-3);
        world.set_mass(body, 20.0);
        assert!((world.mass(body).unwrap() - 20.0).abs() < 1e-3);
        world.add_force(body, [200.0, 0.0, 0.0].into(), None);
        world.step(0.1);
        world.step(0.1);
        let velocity = world.velocity(body).unwrap();
        assert!((velocity[0] - 1.0).abs() < 0.05, "velocity {velocity:?}");
    }

    #[test]
    fn upright_body_does_not_tip() {
        let mut world = World::new([0.0; 3].into());
        let mut params = crate_box([0.0; 3].into());
        params.stay_upright = true;
        let body = world.add_body(&params);
        world.apply_impulse(body, [0.0, 0.0, 100.0].into(), Some([16.0, 0.0, 0.0].into()));
        world.step(0.2);
        let (_, [x, y, z, w]) = world.pose(body).unwrap();
        assert!(x.abs() < 1e-4 && y.abs() < 1e-4 && z.abs() < 1e-4 && (w.abs() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn a_still_prop_sleeps_only_after_a_fifth_of_a_second_awake() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let body = world.add_body(&crate_box([100.0, -50.0, 16.0].into()));
        for _ in 0..11 {
            world.step(STEP);
            assert!(!world.is_sleeping(body));
        }
        for _ in 0..120 {
            world.step(STEP);
        }
        assert!(world.is_sleeping(body));
        world.wake(body);
        for _ in 0..11 {
            world.step(STEP);
            assert!(!world.is_sleeping(body));
        }
    }

    #[test]
    fn a_box_with_its_centre_under_the_floor_is_pushed_out() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let body = world.add_body(&crate_box([100.0, -50.0, -4.0].into()));
        for _ in 0..60 {
            world.step(STEP);
        }
        let z = world.pose(body).unwrap().0.z;
        let retail_sag = 10.0 * 950.0 / (std::f32::consts::TAU * KARMA_CONTACT.natural_frequency).powi(2);
        assert!((z - (16.0 - retail_sag)).abs() < 2.0, "{z}");
    }

    #[test]
    fn a_force_given_every_frame_acts_for_the_frame_time_only() {
        let mut world = World::new([0.0; 3].into());
        let body = world.add_body(&crate_box([0.0; 3].into()));
        for _ in 0..24 {
            world.add_force(body, [100.0, 0.0, 0.0].into(), None);
            world.step(STEP / 4.0);
        }
        let velocity = world.velocity(body).unwrap();
        assert!((velocity[0] - 1.0).abs() < 0.01, "velocity {velocity:?}");
    }

    #[test]
    fn a_force_or_torque_never_wakes_a_resting_body() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let body = world.add_body(&crate_box([100.0, -50.0, 16.0].into()));
        for _ in 0..131 {
            world.step(STEP);
        }
        assert!(world.is_sleeping(body));
        let rest = world.pose(body).unwrap().0;
        world.add_force(body, [5000.0, 0.0, 0.0].into(), None);
        world.add_torque(body, [0.0, 0.0, 5000.0].into());
        world.step(STEP);
        assert!(world.is_sleeping(body) && world.pose(body).unwrap().0 == rest);
    }

    #[test]
    fn a_disabled_body_takes_its_motion_back_when_woken_and_a_slept_one_does_not() {
        let mut world = World::new([0.0; 3].into());
        let body = world.add_body(&crate_box([0.0; 3].into()));
        world.set_velocity(body, [100.0, 0.0, 0.0].into());
        world.disable(body);
        world.step(0.1);
        assert_eq!(world.pose(body).unwrap().0, [0.0; 3].into());
        world.wake(body);
        assert_eq!(world.velocity(body), Some(p2_math::Vector::new(100.0, 0.0, 0.0)));
        world.sleep(body);
        world.wake(body);
        assert_eq!(world.velocity(body), Some(p2_math::Vector::ZERO));
    }

    #[test]
    fn a_ragdoll_velocity_wakes_no_part_and_a_disabled_part_holds_it() {
        let mut world = World::new([0.0; 3].into());
        let [awake, disabled] = [0.0, 100.0].map(|x| world.add_body(&crate_box([x, 0.0, 0.0].into())));
        world.disable(disabled);
        let velocity = p2_math::Vector::new(50.0, 0.0, 0.0);
        world.set_ragdoll_velocity(&[awake, disabled], velocity, false);
        assert!(world.is_sleeping(disabled) && world.velocity(awake) == Some(velocity));
        world.wake(disabled);
        assert_eq!(world.velocity(disabled), Some(velocity));
    }

    #[test]
    fn a_body_falls_through_a_static_model_once_their_pair_is_off() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let slab = world.add_static_hull(&slab_corners(0.0)).unwrap();
        let [through, kept] = [-50.0, 50.0].map(|x| world.add_body(&crate_box([x, 0.0, 100.0].into())));
        world.set_pair_collision(Solid::Body(through), Solid::Static(slab), false);
        for _ in 0..60 {
            world.step(STEP);
        }
        let z = |id| world.pose(id).unwrap().0.z;
        assert!(z(through) < -40.0 && z(kept) > 10.0, "through at {}, kept at {}", z(through), z(kept));
        world.remove_static(slab);
        assert!(world.hooks.disabled_statics.is_empty());
    }

    #[test]
    fn a_touch_or_a_joint_constrains_a_body() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        floor(&mut world);
        let [resting, flying, hung] = [[0.0, 0.0, 16.0], [200.0, 0.0, 500.0], [400.0, 0.0, 500.0]].map(|at| world.add_body(&crate_box(at.into())));
        let frame = JointFrame { anchor: [0.0; 3].into(), axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into()] };
        world.add_joint(&PlacedJoint { first: hung, second: None, frames: [frame, JointFrame { anchor: [400.0, 0.0, 500.0].into(), ..frame }], kind: JointKind::BallSocket, collision: JointCollision::Kept });
        world.step(STEP);
        assert!(world.is_constrained(resting) && world.is_constrained(hung) && !world.is_constrained(flying));
    }

    #[test]
    fn a_tensor_set_without_an_offset_keeps_the_centre_of_mass() {
        let mut world = World::new([0.0; 3].into());
        let offset = p2_math::Vector::from([10.0, 0.0, -5.0]);
        let tensor = [1000.0, 0.0, 0.0, 1000.0, 0.0, 1000.0];
        let id = world.add_body(&BodyParams { inertia: Inertia::Tensor(tensor), com_offset: offset, ..crate_box([0.0; 3].into()) });
        world.set_inertia(id, tensor.map(|x| x * 2.0), None);
        assert_eq!(from_rapier(world.bodies[id.0].local_center_of_mass()), offset);
        world.set_inertia(id, tensor, Some(p2_math::Vector::ZERO));
        assert_eq!(from_rapier(world.bodies[id.0].local_center_of_mass()), p2_math::Vector::ZERO);
    }

    #[test]
    fn karma_bounds_absolute_moments_on_creation_and_refresh() {
        let mut world = World::new(p2_math::Vector::ZERO);
        let id = world.add_body(&BodyParams { mass: 3.0, inertia: Inertia::Tensor([0.0; 6]), ..crate_box([0.0; 3].into()) });
        let moments = |world: &World| world.bodies[id.0].mass_properties().local_mprops.principal_inertia();
        assert!((moments(&world) - Vector::splat(25.0)).length() < 0.001);
        world.set_inertia(id, [100000.0, 0.0, 0.0, 100000.0, 0.0, 100000.0], None);
        assert!((moments(&world) - Vector::splat(250000.0)).length() < 0.1);
    }

    #[test]
    fn spherical_inertia_has_equal_principal_moments() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let id = world.add_body(&BodyParams { shapes: vec![Shape::Box([100.0, 10.0, 10.0].into())], inertia: Inertia::Spherical, ..crate_box([0.0; 3].into()) });
        let moments = world.bodies[id.0].mass_properties().local_mprops.principal_inertia();
        assert!((moments.x - moments.y).abs() < 1e-3 && (moments.y - moments.z).abs() < 1e-3, "{moments:?}");
    }

    #[test]
    fn com_offset_moves_the_centre_of_mass() {
        let mut world = World::new([0.0, 0.0, -950.0].into());
        let offset = p2_math::Vector::from([10.0, 0.0, -5.0]);
        let tensor = Inertia::sphere_of([1000.0, 0.0, 0.0, 2000.0, 0.0, 500.0]);
        let id = world.add_body(&BodyParams { inertia: tensor, com_offset: offset, ..crate_box([0.0; 3].into()) });
        assert_eq!(from_rapier(world.bodies[id.0].local_center_of_mass()), offset);
    }
}
