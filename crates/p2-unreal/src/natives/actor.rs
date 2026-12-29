use crate::native_id::group;
use crate::physics::Bases;
use crate::senses::SightCheck;
use crate::{Encroachment, Error, LoaderRef, NameId, ObjectId, Value, Vm};
use p2_math::{Rotator, Vector, matrix_to_quat, quat_to_rotator, rotate_by, unrotate_by};
use super::{OutputPair, bool_arg, float_arg, int_arg, is_struct_value, name_arg, object_arg, rot3, vec3};
use crate::classes;

pub(super) fn placement_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Placement, this: Option<ObjectId>, args: &mut [Value], pair: OutputPair) -> Result<Option<Value>, Error> {
    let value = match native {
        group::Placement::SetLocation => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            if matches!(args.first(), Some(Value::Map)) {
                Value::Bool(true)
            } else {
                Value::Bool(vm.far_move_actor(this, vec3(args.first()), if matches!(args.get(1), Some(Value::Bool(true))) { Encroachment::Ignored } else { Encroachment::Checked })?)
            }
        }
        group::Placement::Move => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            Value::Bool(vm.move_actor_outcome(this, vec3(args.first()), Bases::Block)?.moved)
        }
        group::Placement::SetRotation => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            Value::Bool(set_rotation(vm, this, rot3(args.first()))?)
        }
        group::Placement::LinkMesh => {
            if let Some(this) = this
                && let Some(Value::Object(mesh)) = args.first()
                && *mesh != vm.store.read_or(this, classes::Actor::Mesh, None)
            {
                vm.store.set(this, classes::Actor::Mesh, Value::Object(*mesh));
                if bool_arg(args, 1) {
                    vm.keep_anim_on_new_mesh(this);
                }
            }
            return Ok(None);
        }
        group::Placement::SetBase => {
            let Some(this) = this else { return Ok(None) };
            let base = object_arg(args, 0);
            let floor = match args.get(1) {
                Some(value) if is_struct_value(value) => vec3(Some(value)),
                _ => [0.0, 0.0, 1.0].into(),
            };
            vm.set_base(this, base, floor)?;
            return Ok(None);
        }
        group::Placement::SetOwner => {
            let Some(this) = this else { return Ok(None) };
            vm.set_owner(this, object_arg(args, 0))?;
            return Ok(None);
        }
        group::Placement::SetCollision | group::Placement::SetCollisionSize | group::Placement::SetDrawScale | group::Placement::SetDrawScale3D | group::Placement::SetStaticMesh | group::Placement::SetDrawType
        => {
            if let Some(this) = this {
                set_actor_properties(vm, native, this, args)?;
            }
            return Ok((native == group::Placement::SetCollisionSize).then_some(Value::Bool(this.is_some())));
        }
        group::Placement::SetRelativeLocation => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            Value::Bool(set_relative_location(vm, this, vec3(args.first()))?)
        }
        group::Placement::SetRelativeRotation => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            let relative = rot3(args.first());
            if vm.on_bone(this) {
                vm.store.set(this, classes::Actor::RelativeRotation, Value::Rotator(relative));
                Value::Bool(true)
            } else {
                let rotation = match vm.store.read_or(this, classes::Actor::Base, None) {
                    Some(base) => world_rotation(vm.store.rotator_of(base, classes::Actor::Rotation), relative),
                    None => relative,
                };
                Value::Bool(set_rotation(vm, this, rotation)?)
            }
        }
        group::Placement::AttachToBone | group::Placement::DetachFromBone => {
            let (Some(this), Some(&Value::Object(Some(attachment)))) = (this, args.first()) else {
                return Ok(Some(Value::Bool(false)));
            };
            if native == group::Placement::AttachToBone {
                let bone = name_arg(args, 1);
                let matched = bone != NameId::NONE && vm.skeletal_mesh(this).is_some_and(|mesh| {
                    vm.posed_mesh(mesh).is_none_or(|mesh| mesh.match_ref_bone(&vm.store.name(bone).to_ascii_lowercase()).is_some())
                });
                if !matched {
                    return Ok(Some(Value::Bool(false)));
                }
                vm.store.set(attachment, classes::Actor::AttachmentBone, Value::Name(bone));
                vm.set_base(attachment, Some(this), [0.0, 0.0, 1.0].into())?;
            } else {
                if vm.skeletal_mesh(this).is_none() {
                    return Ok(Some(Value::Bool(false)));
                }
                vm.set_base(attachment, None, [0.0, 0.0, 1.0].into())?;
                vm.store.set(attachment, classes::Actor::AttachmentBone, Value::Name(NameId::NONE));
            }
            Value::Bool(true)
        }
        group::Placement::OnlyAffectPawns => {
            if let Some(this) = this {
                only_affect_pawns(vm, this, bool_arg(args, 0))?;
            }
            return Ok(None);
        }
        group::Placement::Warp | group::Placement::UnWarp => {
            if let Some(this) = this && args.len() >= 3 {
                let coords = crate::volumes::coords_of(vm.store.get(this, classes::WarpZoneInfo::WarpCoords).as_ref());
                transform_warp(native, coords, args, pair);
            }
            return Ok(None);
        }
        group::Placement::SetPhysics => {
            if let Some(this) = this {
                vm.set_physics_byte(this, int_arg(args, 0) as u8, None)?;
            }
            return Ok(None);
        }
    };
    Ok(Some(value))
}

fn transform_warp(native: group::Placement, coords: [Vector; 4], args: &mut [Value], pair: OutputPair) {
    let carry = if native == group::Placement::Warp { crate::volumes::warp } else { crate::volumes::carry };
    let (location, velocity, rotation) = carry(coords, vec3(args.first()), vec3(args.get(1)), rot3(args.get(2)));
    // Velocity is read after the point has already been transformed in place.
    let [_, axes @ ..] = coords;
    let velocity = match pair {
        OutputPair::Distinct => velocity,
        OutputPair::Shared if native == group::Placement::Warp => rotate_by(&axes, location),
        OutputPair::Shared => unrotate_by(&axes, location),
    };
    args[0] = Value::Vector(location);
    args[1] = Value::Vector(velocity);
    args[2] = Value::Rotator(rotation);
}

pub(super) fn sense_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Sense, this: Option<ObjectId>, args: &mut [Value], outputs: crate::interp::NativeOutputs<'_>) -> Result<Option<Value>, Error> {
    let value = match native {
        group::Sense::AddController | group::Sense::RemoveController => {
            controller_list(vm, native, this);
            return Ok(None);
        }
        group::Sense::MakeNoise => {
            if let Some(this) = this {
                vm.make_noise(this, float_arg(args, 0))?;
            }
            return Ok(None);
        }
        group::Sense::LineOfSightTo => Value::Bool(match (this, object_arg(args, 0)) {
            (Some(this), Some(other)) => vm.line_of_sight_to(this, other, SightCheck::Full),
            _ => false,
        }),
        group::Sense::PlayerCanSeeMe => Value::Bool(this.is_some_and(|this| vm.player_can_see_me(this))),
        group::Sense::Encompasses => Value::Bool(match (this, object_arg(args, 0)) {
            (Some(this), Some(other)) => {
                let location = vm.store.vector(other, classes::Actor::Location);
                vm.encompasses(this, location)
            }
            _ => false,
        }),
        group::Sense::PickTarget => Value::Object(this.and_then(|this| vm.pick_target(this, args, outputs))),
    };
    Ok(Some(value))
}

pub(super) fn mesh_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Mesh, this: Option<ObjectId>, args: &[Value]) -> Option<Value> {
    let value = match native {
        group::Mesh::GetRenderBoundingSphere => vm.render_bounding_sphere(this?),
        group::Mesh::GetBoneCoords => vm.get_bone_coords(this?, name_arg(args, 0)),
        group::Mesh::GetBoneRotation => vm.get_bone_rotation(this?, name_arg(args, 0)),
        group::Mesh::SetTwistLook => {
            if let Some(this) = this {
                vm.set_twist_look(this, int_arg(args, 1));
            }
            return None;
        }
        group::Mesh::GetRootLocation | group::Mesh::GetRootRotation | group::Mesh::GetRootLocationDelta | group::Mesh::GetRootRotationDelta => vm.root_motion(native, this?),
        group::Mesh::LockRootMotion => {
            if let Some(this) = this {
                vm.lock_root_motion(this, int_arg(args, 0));
            }
            return None;
        }
        group::Mesh::GetNotifyChannel => Value::Int(this.map_or(0, |this| vm.notify_channel(this))),
    };
    Some(value)
}

fn only_affect_pawns<L: LoaderRef>(vm: &mut Vm<L>, this: ObjectId, only: bool) -> Result<(), Error> {
    let colliding = vm.store.read_or(this, classes::Actor::bCollideActors, false);
    if colliding && only != vm.store.read_or(this, classes::Actor::bOnlyAffectPawns, false) {
        vm.set_collision_before(this, colliding, !colliding)?;
        vm.store.set(this, classes::Actor::bOnlyAffectPawns, Value::Bool(only));
        vm.relocate(this);
        vm.set_collision_after(this, !colliding, colliding)?;
    }
    Ok(())
}

fn set_relative_location<L: LoaderRef>(vm: &mut Vm<L>, this: ObjectId, relative: Vector) -> Result<bool, Error> {
    if vm.on_bone(this) {
        vm.store.set(this, classes::Actor::RelativeLocation, Value::Vector(relative));
        return Ok(true);
    }
    let Some(base) = vm.store.read_or(this, classes::Actor::Base, None) else { return Ok(false) };
    let location = vm.store.vector(base, classes::Actor::Location) + vm.store.rotator_of(base, classes::Actor::Rotation).rotate(relative);
    let moved = vm.far_move_attached(this, location, Encroachment::Checked)?;
    vm.update_relative_location(this);
    Ok(moved)
}

fn set_rotation<L: LoaderRef>(vm: &mut Vm<L>, this: ObjectId, rotation: Rotator) -> Result<bool, Error> {
    if vm.immovable(this) {
        return Ok(false);
    }
    if rotation == vm.store.rotator_of(this, classes::Actor::Rotation) {
        return Ok(true);
    }
    if !vm.turn_actor(this, rotation)? {
        return Ok(false);
    }
    vm.update_relative_rotation(this);
    Ok(true)
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn update_relative_rotation(&mut self, actor: ObjectId) {
        if let Some(base) = self.store.read_or(actor, classes::Actor::Base, None)
            && !self.store.read_or(base, classes::Actor::bWorldGeometry, false)
            && !self.on_bone(actor)
        {
            let relative = relative_rotation(self.store.rotator_of(base, classes::Actor::Rotation), self.store.rotator_of(actor, classes::Actor::Rotation));
            self.store.set(actor, classes::Actor::RelativeRotation, Value::Rotator(relative));
        }
    }
}

fn set_actor_properties<L: LoaderRef>(vm: &mut Vm<L>, native: group::Placement, this: ObjectId, args: &[Value]) -> Result<(), Error> {
    let properties: &[_] = match native {
        group::Placement::SetCollision => &[classes::Actor::bCollideActors.erase(), classes::Actor::bBlockActors.erase(), classes::Actor::bBlockPlayers.erase()],
        group::Placement::SetCollisionSize => &[classes::Actor::CollisionRadius.erase(), classes::Actor::CollisionHeight.erase()],
        group::Placement::SetDrawScale => &[classes::Actor::DrawScale.erase()],
        group::Placement::SetDrawScale3D => &[classes::Actor::DrawScale3D.erase()],
        group::Placement::SetStaticMesh => &[classes::Actor::StaticMesh.erase()],
        group::Placement::SetDrawType => &[classes::Actor::DrawType.erase()],
        _ => &[],
    };
    let mesh_swap = native == group::Placement::SetStaticMesh;
    if mesh_swap && args.first() == Some(&Value::Object(vm.store.read_or(this, classes::Actor::StaticMesh, None))) {
        return Ok(());
    }
    let collided = (native == group::Placement::SetCollision).then(|| vm.store.read_or(this, classes::Actor::bCollideActors, false));
    if let Some(was) = collided {
        let now = match args.first() {
            Some(Value::Bool(now)) => *now,
            _ => was,
        };
        vm.set_collision_before(this, was, now)?;
    }
    for (&property, value) in properties.iter().zip(args) {
        if !matches!(value, Value::Map) {
            vm.store.set(this, property, value.clone());
        }
    }
    if mesh_swap {
        vm.forget_placed_shape(this);
    }
    if matches!(native, group::Placement::SetDrawScale | group::Placement::SetDrawScale3D) {
        vm.volume_moved(this);
    }
    let collision = matches!(native, group::Placement::SetCollision | group::Placement::SetCollisionSize);
    let reshaped = matches!(native, group::Placement::SetDrawScale | group::Placement::SetDrawScale3D | group::Placement::SetStaticMesh | group::Placement::SetDrawType);
    if collision || (reshaped && !vm.store.read_or(this, classes::Actor::bStatic, false)) {
        vm.relocate(this);
    }
    if let Some(was) = collided {
        let now = vm.store.read_or(this, classes::Actor::bCollideActors, false);
        vm.set_collision_after(this, was, now)?;
    }
    vm.store.set(this, classes::Actor::bNetDirty, Value::Bool(true));
    Ok(())
}

fn world_rotation(base: Rotator, relative: Rotator) -> Rotator {
    let base_axes = base.axes();
    quat_to_rotator(matrix_to_quat(relative.axes().map(|axis| rotate_by(&base_axes, axis))))
}

fn relative_rotation(base: Rotator, rotation: Rotator) -> Rotator {
    let base_axes = base.axes();
    quat_to_rotator(matrix_to_quat(rotation.axes().map(|axis| unrotate_by(&base_axes, axis))))
}

fn controller_list<L: LoaderRef>(vm: &mut Vm<L>, native: group::Sense, this: Option<ObjectId>) {
    let Some(this) = this else { return };
    let Some(level) = vm.store.read_or(this, classes::Actor::Level, None) else { return };
    let mut previous: Option<ObjectId> = None;
    let mut current = vm.store.read_or(level, classes::LevelInfo::ControllerList, None);
    let mut guard = 0;
    while let Some(controller) = current {
        guard += 1;
        if guard > 100_000 {
            break;
        }
        let after = vm.store.read_or(controller, classes::Controller::nextController, None);
        if controller == this {
            match previous {
                Some(previous) => vm.store.set(previous, classes::Controller::nextController, Value::Object(after)),
                None => vm.store.set(level, classes::LevelInfo::ControllerList, Value::Object(after)),
            };
            break;
        }
        previous = Some(controller);
        current = after;
    }
    if native == group::Sense::AddController {
        let first = vm.store.read_or(level, classes::LevelInfo::ControllerList, None);
        vm.store.set(this, classes::Controller::nextController, Value::Object(first));
        vm.store.set(level, classes::LevelInfo::ControllerList, Value::Object(Some(this)));
    }
}

#[cfg(test)]
mod attachments;

#[cfg(test)]
mod tests {
    use super::{relative_rotation, world_rotation};
    use p2_math::Rotator;

    fn close(a: Rotator, b: Rotator) -> bool {
        a.axes().iter().zip(b.axes()).all(|(x, y)| (*x - y).size() < 1e-3)
    }

    #[test]
    fn relative_rotation_turns_with_the_base() {
        let relative = Rotator::new(2000, 4000, 1000);
        assert!(close(world_rotation(Rotator::default(), relative), relative));
        assert!(close(world_rotation(Rotator::new(0, 16384, 0), Rotator::new(0, 16384, 0)), Rotator::new(0, 32768, 0)));
        let base = Rotator::new(0, 8192, 0);
        let world = world_rotation(base, Rotator::new(4096, 0, 0));
        assert!((world.axes()[0] - base.rotate(Rotator::new(4096, 0, 0).axes()[0])).size() < 1e-3);
    }

    fn fixture_vm<const N: usize>(dir: &str, properties: [(&str, p2_test_package::PropertyType); N]) -> crate::Vm<std::sync::Arc<p2_package::Loader>> {
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        for (name, ty) in properties {
            package.property(actor, name, ty, 0);
        }
        package.class("SkeletalMesh", None);
        let dir = package.write_to_temp(dir).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        crate::Vm::new(std::sync::Arc::new(loader))
    }

    #[test]
    fn attach_to_bone_takes_an_attachment_destroyed_this_tick() {
        use crate::{Value, classes, native_id::group};
        use p2_test_package::PropertyType;
        let mut vm = fixture_vm("attach-destroyed", [("Mesh", PropertyType::Object), ("Base", PropertyType::Object), ("AttachmentBone", PropertyType::Name), ("bDeleteMe", PropertyType::Bool)]);
        let [actor, skeletal] = [("Fixture", "Actor"), ("Fixture", "SkeletalMesh")].map(|(package, name)| vm.find_class(package, name).unwrap());
        let [pawn, weapon] = [(); 2].map(|()| vm.new_object(actor, None));
        let mesh = vm.new_object(skeletal, None);
        vm.store.set(pawn, classes::Actor::Mesh, Value::Object(Some(mesh)));
        vm.store.set(weapon, classes::Actor::bDeleteMe, Value::Bool(true));
        let mut args = [Value::Object(Some(weapon)), Value::Name(vm.intern("weapon_bone"))];
        assert_eq!(super::placement_native(&mut vm, group::Placement::AttachToBone, Some(pawn), &mut args, super::OutputPair::Distinct).unwrap(), Some(Value::Bool(true)));
        assert_eq!(vm.store.read_or(weapon, classes::Actor::Base, None), Some(pawn));
    }

    #[test]
    fn setters_mark_the_actor_net_dirty_and_the_same_static_mesh_does_nothing() {
        use crate::{Value, classes, native_id::group};
        use p2_test_package::PropertyType;
        let mut vm = fixture_vm("setters-net-dirty", [("StaticMesh", PropertyType::Object), ("DrawScale", PropertyType::Float), ("bNetDirty", PropertyType::Bool)]);
        let actor = vm.find_class("Fixture", "Actor").unwrap();
        let [prop, mesh] = [(); 2].map(|()| vm.new_object(actor, None));
        let set = |vm: &mut crate::Vm<std::sync::Arc<p2_package::Loader>>, native: group::Placement, value: Value| {
            vm.store.set(prop, classes::Actor::bNetDirty, Value::Bool(false));
            super::placement_native(vm, native, Some(prop), &mut [value], super::OutputPair::Distinct).unwrap();
            vm.store.read_or(prop, classes::Actor::bNetDirty, false)
        };
        assert!(!set(&mut vm, group::Placement::SetStaticMesh, Value::Object(None)));
        assert!(set(&mut vm, group::Placement::SetStaticMesh, Value::Object(Some(mesh))));
        assert_eq!(vm.store.read_or(prop, classes::Actor::StaticMesh, None), Some(mesh));
        assert!(set(&mut vm, group::Placement::SetDrawScale, Value::Float(2.0)));
    }

    #[test]
    fn relative_rotation_undoes_world_rotation() {
        let base = Rotator::new(1500, 9000, -3000);
        let relative = Rotator::new(2000, 4000, 1000);
        assert!(close(relative_rotation(base, world_rotation(base, relative)), relative));
        assert!(close(relative_rotation(Rotator::new(0, 16384, 0), Rotator::new(0, 32768, 0)), Rotator::new(0, 16384, 0)));
    }
}
