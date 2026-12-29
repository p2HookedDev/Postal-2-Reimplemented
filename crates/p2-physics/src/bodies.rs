use rapier3d::prelude::*;
use rustc_hash::FxHashSet;

use crate::{
    Blocks, BodyId, BodyParams, Bounce, Contacts, Error, Inertia, LEVEL_FRICTION, LEVEL_RESTITUTION, MOVER_REACH, STEP, Shape, Solid, StaticId, World,
    body_collider, body_pair, collider, from_rapier, level_contact, pose, stepping::Motion, to_rapier, vectors, with_material,
};

// Karma bounds absolute moments. Rapier interprets zero inertia as locked rotation.
fn tensor_matrix([xx, xy, xz, yy, yz, zz]: [f32; 6], mass: f32) -> Matrix {
    let unit = crate::UNITS_PER_METER.powi(2);
    let [xx, yy, zz] = [xx, yy, zz].map(|v| (v * mass).clamp(unit / 100.0, unit * 100.0));
    let [xy, xz, yz] = [xy, xz, yz].map(|v| v * mass);
    symmetric_matrix([xx, xy, xz, yy, yz, zz])
}

pub(super) fn symmetric_matrix([xx, xy, xz, yy, yz, zz]: [f32; 6]) -> Matrix {
    Matrix::from_cols_array(&[xx, xy, xz, xy, yy, yz, xz, yz, zz])
}

impl World {
    fn add_level(&mut self, collider: ColliderBuilder) -> StaticId {
        let handle = self.colliders.insert(with_material(collider, LEVEL_FRICTION, LEVEL_RESTITUTION));
        self.level.push(handle);
        StaticId(handle)
    }

    pub fn remove_static(&mut self, id: StaticId) {
        let Some(reach) = self.colliders.get(id.0).map(|c| c.compute_aabb().loosened(MOVER_REACH)) else { return };
        self.wake_in(&[(Solid::Static(id), reach)]);
        self.level.retain(|&h| h != id.0);
        self.hooks.loose_only.remove(&id.0);
        self.hooks.disabled_statics.retain(|&(_, s)| s != id.0);
        self.colliders.remove(id.0, &mut self.islands, &mut self.bodies, &mut self.soft_bodies, true);
    }

    /// A triangle's front is the side its corners run counter-clockwise from.
    pub fn add_static_mesh(&mut self, vertices: &[[f32; 3]], triangles: Vec<[u32; 3]>) -> Result<(), Error> {
        let flags = TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED | TriMeshFlags::DELETE_DEGENERATE_TRIANGLES;
        let collider = ColliderBuilder::trimesh_with_flags(vectors(vertices), triangles, flags)
            .map_err(|e| Error::Mesh(e.to_string()))?
            .user_data(level_contact::ONE_SIDED)
            .active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS);
        self.add_level(collider);
        Ok(())
    }

    pub fn add_static_hull(&mut self, points: &[[f32; 3]]) -> Result<StaticId, Error> {
        let points = vectors(points);
        let collider = ColliderBuilder::convex_hull(&points).ok_or_else(|| Error::Mesh(format!("no convex hull of {} points", points.len())))?;
        Ok(self.add_level(collider))
    }

    pub fn add_static_shape(&mut self, shape: &Shape, location: p2_math::Vector, rotation: [f32; 4], blocks: Blocks) -> Result<StaticId, Error> {
        let Some(collider) = collider(shape) else { return Err(Error::Mesh("no convex hull".to_owned())) };
        let id = self.add_level(collider.position(pose(location, rotation)));
        if blocks == Blocks::LooseBodies {
            self.hooks.loose_only.insert(id.0);
        }
        Ok(id)
    }

    pub fn set_material(&mut self, solid: Solid, friction: f32, restitution: f32) {
        let apply = |c: &mut Collider| {
            c.set_friction(friction);
            c.set_restitution(restitution);
        };
        match solid {
            Solid::Body(id) => self.each_collider(id, apply),
            Solid::Static(id) => {
                if let Some(c) = self.colliders.get_mut(id.0) {
                    apply(c);
                }
            }
        }
    }

    pub fn add_body(&mut self, params: &BodyParams) -> BodyId {
        let mut body = RigidBodyBuilder::dynamic()
            .pose(pose(params.location, params.rotation))
            .linear_damping(params.linear_damping)
            .angular_damping(params.angular_damping)
            .ccd_enabled(true)
            .build();
        if params.stay_upright {
            body.set_enabled_rotations(false, false, params.allow_yaw, false);
        }
        if params.asleep {
            body.set_body_type(RigidBodyType::Fixed, false);
        }
        let activation = body.activation_mut();
        activation.normalized_linear_threshold = 0.0;
        activation.time_until_sleep = STEP / 2.0;
        let handle = self.bodies.insert(body);
        if params.asleep {
            self.dormant.insert(handle);
        }
        self.pending_poses.insert(handle);
        self.motion.insert(handle, Motion::default());
        let mut builders: Vec<ColliderBuilder> = params.shapes.iter().filter_map(collider).collect();
        if builders.is_empty() {
            builders.push(ColliderBuilder::ball(1.0));
        }
        let colliders: Vec<Collider> = builders
            .into_iter()
            .map(|builder| {
                let collider = body_collider(builder, params.friction, params.restitution);
                match params.bounce {
                    Bounce::Multiplied => collider,
                    Bounce::Own => collider.restitution_combine_rule(CoefficientCombineRule::Max),
                }
                .build()
            })
            .collect();
        let volume: f32 = colliders.iter().map(Collider::volume).sum();
        for mut collider in colliders {
            if params.mass > 0.0 && volume > 0.0 {
                collider.set_mass(params.mass * collider.volume() / volume);
            }
            self.colliders.insert_with_parent(collider, handle, &mut self.bodies);
        }
        // Rapier applies the mass at the next step; until then an impulse would move nothing.
        let Some(body) = self.bodies.get_mut(handle) else { return BodyId(handle) };
        body.recompute_mass_properties_from_colliders(&self.colliders);
        if params.inertia != Inertia::Shape || params.com_offset != p2_math::Vector::ZERO {
            let shaped = body.mass_properties().local_mprops;
            let com = to_rapier(params.com_offset);
            let props = match params.inertia {
                Inertia::Shape => MassProperties { local_com: shaped.local_com + com, ..shaped },
                Inertia::Spherical => {
                    let m = shaped.reconstruct_inertia_matrix();
                    MassProperties::new(shaped.local_com + com, shaped.mass(), Vector::splat(m.x_axis.x.max(m.y_axis.y).max(m.z_axis.z)))
                }
                Inertia::Tensor(tensor) => MassProperties::with_inertia_matrix(com, shaped.mass(), tensor_matrix(tensor, shaped.mass())),
            };
            self.set_mass_properties(handle, props);
        }
        BodyId(handle)
    }

    pub fn set_inertia(&mut self, id: BodyId, tensor: [f32; 6], com_offset: Option<p2_math::Vector>) {
        let Some(body) = self.bodies.get(id.0) else { return };
        let (mass, com) = (body.mass(), com_offset.map_or(body.mass_properties().local_mprops.local_com, to_rapier));
        let matrix = tensor_matrix(tensor, mass);
        // A zero script tensor tips a large tire sideways before Rapier can enforce the axle lock,
        // so only this case takes the sphere's inertia across the axle.
        let props = if tensor == [0.0; 6]
            && let Some(tire) = self.hooks.tires.get(&id.0)
            && let [collider] = body.colliders()
            && let Some(ball) = self.colliders[*collider].shape().as_ball()
        {
            let spin = matrix.x_axis.x;
            let transverse = (0.4 * mass * ball.radius.powi(2)).max(spin);
            let frame = Rotation::from_rotation_arc(Vector::Y, tire.local_axle);
            MassProperties::with_principal_inertia_frame(com, mass, Vector::new(transverse, spin, transverse), frame)
        } else {
            MassProperties::with_inertia_matrix(com, mass, matrix)
        };
        if body.mass_properties().local_mprops != props {
            self.set_mass_properties(id.0, props);
        }
    }

    pub fn is_constrained(&self, id: BodyId) -> bool {
        let Some(body) = self.bodies.get(id.0) else { return false };
        body.locked_axes().intersects(LockedAxes::ROTATION_LOCKED)
            || self.impulse_joints.attached_joints(id.0).next().is_some()
            || body.colliders().iter().any(|&c| self.narrow_phase.contact_pairs_with(c).any(ContactPair::has_any_active_contact))
    }

    fn set_mass_properties(&mut self, handle: RigidBodyHandle, props: MassProperties) {
        let Some(body) = self.bodies.get_mut(handle) else { return };
        for &collider in body.colliders() {
            if let Some(collider) = self.colliders.get_mut(collider) {
                collider.set_mass(0.0);
            }
        }
        body.set_additional_mass_properties(props, false);
        body.recompute_mass_properties_from_colliders(&self.colliders);
    }

    pub fn add_mover(&mut self, shapes: &[Shape], location: p2_math::Vector, rotation: [f32; 4]) -> Result<BodyId, Error> {
        let builders: Vec<ColliderBuilder> = shapes.iter().filter_map(collider).collect();
        if builders.is_empty() {
            return Err(Error::Mesh("no mover shape".to_owned()));
        }
        let handle = self.bodies.insert(RigidBodyBuilder::kinematic_position_based().pose(pose(location, rotation)).build());
        for builder in builders {
            self.colliders.insert_with_parent(with_material(builder, LEVEL_FRICTION, LEVEL_RESTITUTION), handle, &mut self.bodies);
        }
        self.hooks.movers.insert(handle);
        Ok(BodyId(handle))
    }

    pub fn move_mover(&mut self, id: BodyId, location: p2_math::Vector, rotation: [f32; 4]) {
        if self.hooks.movers.contains(&id.0) {
            self.moving.insert(id.0, pose(location, rotation));
        }
    }

    pub fn remove_body(&mut self, id: BodyId) {
        let loads = self.supported_by(&[id]);
        if self.hooks.movers.contains(&id.0) {
            self.wake_near_movers([(id.0, None)]);
        }
        self.hooks.tires.remove(&id.0);
        self.hooks.disabled.retain(|&(a, b)| a != id.0 && b != id.0);
        self.hooks.disabled_statics.retain(|&(b, _)| b != id.0);
        self.hooks.level_only.remove(&id.0);
        self.hooks.movers.remove(&id.0);
        self.hooks.ever_joined.remove(&id.0);
        self.motion.remove(&id.0);
        self.moving.remove(&id.0);
        self.forget_ragdoll_part(id.0);
        self.take_out_body(id);
        self.wake_resting(loads);
    }

    pub(crate) fn take_out_body(&mut self, id: BodyId) {
        self.dormant.remove(&id.0);
        self.pending_poses.remove(&id.0);
        self.held.remove(&id.0);
        self.pending_impulses.remove(&id.0);
        self.bodies.remove(id.0, &mut self.islands, &mut self.colliders, &mut self.impulse_joints, &mut self.multibody_joints, &mut self.soft_bodies, true);
    }

    pub fn apply_impulse(&mut self, id: BodyId, impulse: p2_math::Vector, point: Option<p2_math::Vector>) {
        self.wake(id);
        let Some(body) = self.bodies.get_mut(id.0) else { return };
        match point {
            Some(at) => body.apply_impulse_at_point(to_rapier(impulse), to_rapier(at), true),
            None => body.apply_impulse(to_rapier(impulse), true),
        }
    }

    pub fn add_force(&mut self, id: BodyId, force: p2_math::Vector, point: Option<p2_math::Vector>) {
        if self.is_sleeping(id) {
            return;
        }
        let Some(body) = self.bodies.get_mut(id.0) else { return };
        self.forced.push(id.0);
        match point {
            Some(point) => body.add_force_at_point(to_rapier(force), to_rapier(point), false),
            None => body.add_force(to_rapier(force), false),
        }
    }

    pub fn add_acceleration(&mut self, id: BodyId, acceleration: p2_math::Vector) {
        let Some(body) = self.bodies.get_mut(id.0).filter(|body| !body.is_sleeping()) else { return };
        let force = to_rapier(acceleration) * body.mass();
        body.add_force(force, false);
        self.forced.push(id.0);
    }

    pub fn add_torque(&mut self, id: BodyId, torque: p2_math::Vector) {
        if !self.is_sleeping(id)
            && let Some(body) = self.bodies.get_mut(id.0)
        {
            self.forced.push(id.0);
            body.add_torque(to_rapier(torque), false);
        }
    }

    pub fn mass(&self, id: BodyId) -> Option<f32> {
        Some(self.bodies.get(id.0)?.mass())
    }

    pub fn set_mass(&mut self, id: BodyId, mass: f32) {
        let Some(body) = self.bodies.get(id.0) else { return };
        let mut props = body.mass_properties().local_mprops;
        if props.mass() <= 0.0 || mass <= 0.0 {
            return;
        }
        props.set_mass(mass, true);
        self.set_mass_properties(id.0, props);
    }

    pub fn set_damping(&mut self, id: BodyId, linear: f32, angular: f32) {
        if let Some(body) = self.bodies.get_mut(id.0) {
            body.set_linear_damping(linear);
            body.set_angular_damping(angular);
        }
    }

    pub fn set_sleep(&mut self, id: BodyId, speed: f32, spin: f32, seconds: f32) {
        let length_unit = self.parameters.length_unit;
        self.motion.remove(&id.0);
        if let Some(body) = self.bodies.get_mut(id.0) {
            let activation = body.activation_mut();
            activation.normalized_linear_threshold = speed / length_unit;
            activation.angular_threshold = spin;
            activation.time_until_sleep = seconds;
        }
    }

    pub fn set_gravity_scale(&mut self, id: BodyId, scale: f32) {
        if self.bodies.get(id.0).is_some_and(|body| body.gravity_scale() != scale)
            && let Some(body) = self.bodies.get_mut(id.0)
        {
            body.set_gravity_scale(scale, false);
        }
    }

    pub fn set_stay_upright(&mut self, id: BodyId, upright: bool, allow_yaw: bool) {
        if let Some(body) = self.bodies.get_mut(id.0) {
            body.set_enabled_rotations(!upright, !upright, !upright || allow_yaw, true);
        }
    }

    pub fn set_collision(&mut self, id: BodyId, enabled: bool) {
        let loads = if enabled { Vec::new() } else { self.supported_by(&[id]) };
        if !enabled && let Some(body) = self.bodies.get(id.0) {
            let props = body.mass_properties().local_mprops;
            self.set_mass_properties(id.0, props);
        }
        self.each_collider(id, |c| c.set_enabled(enabled));
        self.wake_resting(loads);
    }

    pub fn set_pair_collision(&mut self, a: Solid, b: Solid, enabled: bool) {
        fn listed_off<T: Eq + std::hash::Hash>(off: &mut FxHashSet<T>, pair: T, enabled: bool) {
            if enabled {
                off.remove(&pair);
            } else {
                off.insert(pair);
            }
        }
        match (a, b) {
            (Solid::Body(a), Solid::Body(b)) => listed_off(&mut self.hooks.disabled, body_pair(a.0, b.0), enabled),
            (Solid::Body(body), Solid::Static(model)) | (Solid::Static(model), Solid::Body(body)) => listed_off(&mut self.hooks.disabled_statics, (body.0, model.0), enabled),
            (Solid::Static(_), Solid::Static(_)) => {}
        }
    }

    pub fn set_contacts(&mut self, id: BodyId, contacts: Contacts) {
        match contacts {
            Contacts::All => self.hooks.level_only.remove(&id.0),
            Contacts::LevelOnly => self.hooks.level_only.insert(id.0),
        };
    }

    pub fn set_pose(&mut self, id: BodyId, location: p2_math::Vector, rotation: [f32; 4]) {
        self.before.remove(id.0.0, Pose::IDENTITY);
        let to = pose(location, rotation);
        let moved = self.bodies.get(id.0).is_some_and(|body| *body.position() != to);
        let loads = if moved { self.supported_by(&[id]) } else { Vec::new() };
        if let Some(body) = self.bodies.get_mut(id.0) {
            body.set_position(to, true);
            if moved {
                self.pending_poses.insert(id.0);
            }
        }
        self.wake_resting(loads);
    }

    pub fn set_velocity(&mut self, id: BodyId, velocity: p2_math::Vector) {
        if let Some(body) = self.bodies.get_mut(id.0) {
            body.set_linvel(to_rapier(velocity), true);
        }
    }

    pub fn set_spin(&mut self, id: BodyId, spin: p2_math::Vector) {
        if let Some(body) = self.bodies.get_mut(id.0) {
            body.set_angvel(to_rapier(spin), true);
        }
    }

    pub fn gravity(&self) -> p2_math::Vector {
        from_rapier(self.gravity)
    }

    pub fn limit_speed(&mut self, id: BodyId, max: f32) {
        let Some(body) = self.bodies.get_mut(id.0) else { return };
        let velocity = body.linvel();
        let squared = velocity.length_squared();
        if squared > max * max {
            body.set_linvel(velocity * (max / squared.sqrt()), false);
        }
    }

    fn each_collider(&mut self, id: BodyId, mut change: impl FnMut(&mut Collider)) {
        let Some(body) = self.bodies.get(id.0) else { return };
        for &handle in body.colliders() {
            if let Some(collider) = self.colliders.get_mut(handle) {
                change(collider);
            }
        }
    }
}
