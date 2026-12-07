use crate::enums::EPhysics;
use crate::native_id::group;
use crate::physics::Bases;
use crate::senses::SightCheck;
use crate::{Encroachment, Error, LoaderRef, NameId, ObjectId, Value, Vm};
use p2_math::{Rotator, Vector, matrix_to_quat, quat_to_rotator, rotate_by, unrotate_by};
use super::{bool_arg, float_arg, int_arg, is_struct_value, name_arg, object_arg, rot3, vec3};
use crate::classes;

pub(super) fn placement_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Placement, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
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
            Value::Bool(move_by(vm, this, vec3(args.first()))?)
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
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            let base = object_arg(args, 0);
            let floor = match args.get(1) {
                Some(value) if is_struct_value(value) => vec3(Some(value)),
                _ => [0.0, 0.0, 1.0].into(),
            };
            vm.set_base(this, base, floor)?;
            Value::Bool(true)
        }
        group::Placement::SetOwner => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            vm.set_owner(this, object_arg(args, 0))?;
            Value::Bool(true)
        }
        group::Placement::SetCollision | group::Placement::SetCollisionSize | group::Placement::SetDrawScale | group::Placement::SetDrawScale3D | group::Placement::SetStaticMesh | group::Placement::SetDrawType
        => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            set_actor_properties(vm, native, this, args)?;
            Value::Bool(true)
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
                let wanted = vm.store.name(bone).to_ascii_lowercase();
                let matched = vm.skeletal_mesh(this).is_some_and(|mesh| {
                    vm.posed_mesh(mesh).is_none_or(|mesh| mesh.match_ref_bone(&wanted).is_some())
                });
                if !matched || vm.store.is_deleted(attachment) {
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
            if let Some(this) = this
                && args.len() >= 3
            {
                let coords = crate::volumes::coords_of(vm.store.get(this, classes::WarpZoneInfo::WarpCoords).as_ref());
                let carry = if native == group::Placement::Warp { crate::volumes::warp } else { crate::volumes::carry };
                let (location, velocity, rotation) = carry(coords, vec3(args.first()), vec3(args.get(1)), rot3(args.get(2)));
                args[0] = Value::Vector(location);
                args[1] = Value::Vector(velocity);
                args[2] = Value::Rotator(rotation);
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

pub(super) fn sense_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Sense, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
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
        group::Sense::PickTarget => Value::Object(this.and_then(|this| vm.pick_target(this, args))),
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

/// Retail cycles a colliding actor's collision around the change, so its touches end and begin again.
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
    let moved = vm.far_move_actor(this, location, Encroachment::Checked)?;
    vm.update_relative_location(this);
    Ok(moved)
}

fn immovable<L: LoaderRef>(vm: &Vm<L>, this: ObjectId) -> bool {
    vm.store.read_or(this, classes::Actor::bStatic, false) || !vm.store.read_or(this, classes::Actor::bMovable, false)
}

fn move_by<L: LoaderRef>(vm: &mut Vm<L>, this: ObjectId, delta: Vector) -> Result<bool, Error> {
    if immovable(vm, this) {
        return Ok(false);
    }
    if vm.is_encroacher(this) {
        let to = vm.store.vector(this, classes::Actor::Location) + delta;
        let rotation = vm.store.rotator_of(this, classes::Actor::Rotation);
        if vm.check_encroachment(this, to, rotation)? {
            return Ok(false);
        }
    }
    Ok(vm.move_actor(this, delta, Bases::Block)?.time > 0.0)
}

fn set_rotation<L: LoaderRef>(vm: &mut Vm<L>, this: ObjectId, rotation: Rotator) -> Result<bool, Error> {
    if immovable(vm, this) {
        return Ok(false);
    }
    if rotation == vm.store.rotator_of(this, classes::Actor::Rotation) {
        return Ok(true);
    }
    let full_move = vm.store.objects_of(this, classes::Actor::Attached).flatten().next().is_some() || vm.store.physics_of(this) == Some(EPhysics::MovingBrush);
    if full_move && vm.is_encroacher(this) {
        let location = vm.store.vector(this, classes::Actor::Location);
        if vm.check_encroachment(this, location, rotation)? {
            return Ok(false);
        }
    }
    if !set_actor_properties(vm, group::Placement::SetRotation, this, &[Value::Rotator(rotation)])? {
        return Ok(false);
    }
    update_relative_rotation(vm, this);
    Ok(true)
}

fn update_relative_rotation<L: LoaderRef>(vm: &mut Vm<L>, this: ObjectId) {
    if let Some(base) = vm.store.read_or(this, classes::Actor::Base, None)
        && !vm.store.read_or(base, classes::Actor::bWorldGeometry, false)
        && !vm.on_bone(this)
    {
        let relative = relative_rotation(vm.store.rotator_of(base, classes::Actor::Rotation), vm.store.rotator_of(this, classes::Actor::Rotation));
        vm.store.set(this, classes::Actor::RelativeRotation, Value::Rotator(relative));
    }
}

/// False when an attached actor refused the turn and the rotation was put back.
fn set_actor_properties<L: LoaderRef>(vm: &mut Vm<L>, native: group::Placement, this: ObjectId, args: &[Value]) -> Result<bool, Error> {
    let properties: &[_] = match native {
        group::Placement::SetCollision => &[classes::Actor::bCollideActors.erase(), classes::Actor::bBlockActors.erase(), classes::Actor::bBlockPlayers.erase()],
        group::Placement::SetCollisionSize => &[classes::Actor::CollisionRadius.erase(), classes::Actor::CollisionHeight.erase()],
        group::Placement::SetDrawScale => &[classes::Actor::DrawScale.erase()],
        group::Placement::SetDrawScale3D => &[classes::Actor::DrawScale3D.erase()],
        group::Placement::SetStaticMesh => &[classes::Actor::StaticMesh.erase()],
        group::Placement::SetDrawType => &[classes::Actor::DrawType.erase()],
        group::Placement::SetRotation => &[classes::Actor::Rotation.erase()],
        _ => &[],
    };
    // Collision turned off untouches before the flags change, as retail.
    let collided = (native == group::Placement::SetCollision).then(|| vm.store.read_or(this, classes::Actor::bCollideActors, false));
    let turned_from = (native == group::Placement::SetRotation).then(|| vm.store.rotator_of(this, classes::Actor::Rotation));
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
    if matches!(native, group::Placement::SetRotation | group::Placement::SetDrawScale | group::Placement::SetDrawScale3D) {
        vm.volume_moved(this);
    }
    let collision = matches!(native, group::Placement::SetCollision | group::Placement::SetCollisionSize);
    let reshaped = matches!(native, group::Placement::SetDrawScale | group::Placement::SetDrawScale3D | group::Placement::SetStaticMesh | group::Placement::SetDrawType | group::Placement::SetRotation);
    if collision || (reshaped && !vm.store.read_or(this, classes::Actor::bStatic, false)) {
        vm.relocate(this);
    }
    let carried = match turned_from {
        Some(old_rotation) => vm.turn_attached(this, old_rotation)?,
        None => true,
    };
    if let Some(was) = collided {
        let now = vm.store.read_or(this, classes::Actor::bCollideActors, false);
        vm.set_collision_after(this, was, now)?;
    }
    Ok(carried)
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

    #[test]
    fn relative_rotation_undoes_world_rotation() {
        let base = Rotator::new(1500, 9000, -3000);
        let relative = Rotator::new(2000, 4000, 1000);
        assert!(close(relative_rotation(base, world_rotation(base, relative)), relative));
        assert!(close(relative_rotation(Rotator::new(0, 16384, 0), Rotator::new(0, 32768, 0)), Rotator::new(0, 16384, 0)));
    }
}
