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
