use crate::native_id::Native;
use crate::physics::Bases;
use crate::senses::SightCheck;
use crate::{Encroachment, Error, LoaderRef, ObjectId, Value, Vm};
use super::{bool_arg, float_arg, int_arg, is_struct_value, name_arg, object_arg, rot3, vec3};
use crate::classes;

pub(super) fn placement_native<L: LoaderRef>(vm: &mut Vm<L>, native: Native, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        Native::SetLocation => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            if matches!(args.first(), Some(Value::Map)) {
                Value::Bool(true)
            } else {
                Value::Bool(vm.far_move_actor(this, vec3(args.first()), if matches!(args.get(1), Some(Value::Bool(true))) { Encroachment::Ignored } else { Encroachment::Checked })?)
            }
        }
        Native::Move => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            vm.move_actor(this, vec3(args.first()), Bases::Block)?;
            Value::Bool(true)
        }
        Native::SetBase => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            let base = object_arg(args, 0);
            let floor = match args.get(1) {
                Some(value) if is_struct_value(value) => vec3(Some(value)),
                _ => [0.0, 0.0, 1.0].into(),
            };
            vm.set_base(this, base, floor)?;
            Value::Bool(true)
        }
        Native::SetOwner => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            vm.set_owner(this, object_arg(args, 0))?;
            Value::Bool(true)
        }
        Native::SetCollision | Native::SetCollisionSize | Native::SetDrawScale | Native::SetDrawScale3D | Native::SetStaticMesh | Native::SetDrawType
        | Native::SetRotation | Native::SetRelativeLocation | Native::SetRelativeRotation | Native::LinkMesh => {
            let Some(this) = this else { return Ok(Some(Value::Bool(false))) };
            set_actor_properties(vm, native, this, args)?;
            Value::Bool(true)
        }
        Native::AttachToBone | Native::DetachFromBone => {
            let (Some(this), Some(&Value::Object(Some(attachment)))) = (this, args.first()) else {
                return Ok(Some(Value::Bool(false)));
            };
            if native == Native::AttachToBone {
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
            } else if vm.store.object_of(attachment, classes::Actor::Base) == Some(this) {
                vm.set_base(attachment, None, [0.0, 0.0, 1.0].into())?;
            }
            Value::Bool(true)
        }
        Native::OnlyAffectPawns => {
            if let Some(this) = this {
                vm.store.set(this, classes::Actor::bOnlyAffectPawns, Value::Bool(bool_arg(args, 0)));
            }
            return Ok(None);
        }
        Native::Warp | Native::UnWarp => {
            if let Some(this) = this
                && args.len() >= 3
            {
                let coords = crate::volumes::coords_of(vm.store.get(this, classes::WarpZoneInfo::WarpCoords).as_ref());
                let carry = if native == Native::Warp { crate::volumes::warp } else { crate::volumes::carry };
                let (location, velocity, rotation) = carry(coords, vec3(args.first()), vec3(args.get(1)), rot3(args.get(2)));
                args[0] = Value::Vector(location);
                args[1] = Value::Vector(velocity);
                args[2] = Value::Rotator(rotation);
            }
            return Ok(None);
        }
        Native::SetPhysics => {
            if let Some(this) = this {
                vm.set_physics_byte(this, int_arg(args, 0) as u8, None)?;
            }
            return Ok(None);
        }
        _ => return Err(Error::unknown_native(native)),
    };
    Ok(Some(value))
}

pub(super) fn sense_native<L: LoaderRef>(vm: &mut Vm<L>, native: Native, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        Native::AddController | Native::RemoveController => {
            controller_list(vm, native, this);
            return Ok(None);
        }
        Native::MakeNoise => {
            if let Some(this) = this {
                vm.make_noise(this, float_arg(args, 0))?;
            }
            return Ok(None);
        }
        Native::LineOfSightTo => Value::Bool(match (this, object_arg(args, 0)) {
            (Some(this), Some(other)) => vm.line_of_sight_to(this, other, SightCheck::Full),
            _ => false,
        }),
        Native::PlayerCanSeeMe => Value::Bool(this.is_some_and(|this| vm.player_can_see_me(this))),
        Native::Encompasses => Value::Bool(match (this, object_arg(args, 0)) {
            (Some(this), Some(other)) => {
                let location = vm.store.vector(other, classes::Actor::Location);
                vm.encompasses(this, location)
            }
            _ => false,
        }),
        Native::PickTarget => Value::Object(this.and_then(|this| vm.pick_target(this, args))),
        _ => return Err(Error::unknown_native(native)),
    };
    Ok(Some(value))
}

pub(super) fn mesh_native<L: LoaderRef>(vm: &mut Vm<L>, native: Native, this: Option<ObjectId>, args: &[Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        Native::GetRenderBoundingSphere => match this {
            Some(this) => vm.render_bounding_sphere(this),
            None => return Ok(None),
        },
        Native::GetBoneCoords => match this {
            Some(this) => vm.get_bone_coords(this, name_arg(args, 0)),
            None => return Ok(None),
        },
        Native::GetBoneRotation => match this {
            Some(this) => vm.get_bone_rotation(this, name_arg(args, 0)),
            None => return Ok(None),
        },
        Native::SetTwistLook => {
            if let Some(this) = this {
                vm.set_twist_look(this, int_arg(args, 1));
            }
            return Ok(None);
        }
        Native::GetRootLocation | Native::GetRootRotation | Native::GetRootLocationDelta | Native::GetRootRotationDelta => match this {
            Some(this) => vm.root_motion(native, this),
            None => return Ok(None),
        },
        Native::LockRootMotion => {
            if let Some(this) = this {
                vm.lock_root_motion(this, int_arg(args, 0));
            }
            return Ok(None);
        }
        Native::GetNotifyChannel => Value::Int(this.map_or(0, |this| vm.notify_channel(this))),
        _ => return Err(Error::unknown_native(native)),
    };
    Ok(Some(value))
}

fn set_actor_properties<L: LoaderRef>(vm: &mut Vm<L>, native: Native, this: ObjectId, args: &[Value]) -> Result<(), Error> {
    let properties: &[_] = match native {
        Native::SetCollision => &[classes::Actor::bCollideActors.erase(), classes::Actor::bBlockActors.erase(), classes::Actor::bBlockPlayers.erase()],
        Native::SetCollisionSize => &[classes::Actor::CollisionRadius.erase(), classes::Actor::CollisionHeight.erase()],
        Native::SetDrawScale => &[classes::Actor::DrawScale.erase()],
        Native::SetDrawScale3D => &[classes::Actor::DrawScale3D.erase()],
        Native::SetStaticMesh => &[classes::Actor::StaticMesh.erase()],
        Native::SetDrawType => &[classes::Actor::DrawType.erase()],
        Native::SetRotation => &[classes::Actor::Rotation.erase()],
        Native::SetRelativeLocation => &[classes::Actor::RelativeLocation.erase()],
        Native::SetRelativeRotation => &[classes::Actor::RelativeRotation.erase()],
        Native::LinkMesh => &[classes::Actor::Mesh.erase()],
        _ => &[],
    };
    // Collision turned off untouches before the flags change, as retail.
    let collided = (native == Native::SetCollision).then(|| vm.store.flag_of(this, classes::Actor::bCollideActors));
    let turned_from = (native == Native::SetRotation).then(|| vm.store.rotator_of(this, classes::Actor::Rotation));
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
    if matches!(native, Native::SetRotation | Native::SetDrawScale | Native::SetDrawScale3D) {
        vm.volume_moved(this);
    }
    let collision = matches!(native, Native::SetCollision | Native::SetCollisionSize);
    let reshaped = matches!(native, Native::SetDrawScale | Native::SetDrawScale3D | Native::SetStaticMesh | Native::SetDrawType | Native::SetRotation | Native::LinkMesh);
    if collision || (reshaped && !vm.store.flag_of(this, classes::Actor::bStatic)) {
        vm.relocate(this);
    }
    if let Some(old_rotation) = turned_from {
        vm.turn_attached(this, old_rotation)?;
    }
    if let Some(was) = collided {
        let now = vm.store.flag_of(this, classes::Actor::bCollideActors);
        vm.set_collision_after(this, was, now)?;
    } else if collision {
        vm.update_touching(this)?;
    }
    Ok(())
}

fn controller_list<L: LoaderRef>(vm: &mut Vm<L>, native: Native, this: Option<ObjectId>) {
    let Some(this) = this else { return };
    let Some(level) = vm.store.object_of(this, classes::Actor::Level) else { return };
    let mut previous: Option<ObjectId> = None;
    let mut current = vm.store.object_of(level, classes::LevelInfo::ControllerList);
    let mut guard = 0;
    while let Some(controller) = current {
        guard += 1;
        if guard > 100_000 {
            break;
        }
        let after = vm.store.object_of(controller, classes::Controller::nextController);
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
    if native == Native::AddController {
        let first = vm.store.object_of(level, classes::LevelInfo::ControllerList);
        vm.store.set(this, classes::Controller::nextController, Value::Object(first));
        vm.store.set(level, classes::LevelInfo::ControllerList, Value::Object(Some(this)));
    }
}
