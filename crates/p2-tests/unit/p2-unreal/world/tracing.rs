use std::sync::Arc;
use crate::ObjectId;
use super::{LayerAlpha, strongest_layer};

#[test]
fn a_terrain_hit_takes_the_texture_of_the_strongest_layer() {
    let layer = |texture, alpha: [u8; 4]| LayerAlpha { texture: ObjectId(texture), alpha: Some(Arc::new((2, 2, alpha.to_vec()))) };
    let layers = [layer(2, [10, 90, 0, 0]), layer(3, [10, 90, 0, 255]), LayerAlpha { texture: ObjectId(4), alpha: None }];
    assert_eq!(strongest_layer(layers.iter().cloned(), (0, 0), (4, 4)), Some(ObjectId(2)));
    assert_eq!(strongest_layer(layers.iter().cloned(), (2, 0), (4, 4)), Some(ObjectId(2)));
    assert_eq!(strongest_layer(layers.iter().cloned(), (3, 3), (4, 4)), Some(ObjectId(3)));
    assert_eq!(strongest_layer(layers.iter().cloned(), (0, 2), (4, 4)), None);
}

#[test]
fn the_actor_gather_reaches_past_every_pulled_back_hit_it_can_keep() {
    use p2_math::Vector;
    use super::gather_end;
    let (start, end) = (Vector::new(-100.0, 20.0, 5.0), Vector::new(49_900.0, 20.0, 5.0));
    let length = (end - start).size();
    let reach = 0.25;
    let farthest_raw_hit = start.lerp(end, reach + 4.0 / length + crate::physics::CYLINDER_PULL_BACK);
    let gathered = gather_end(start, end, length, reach);
    assert!(gathered.x > farthest_raw_hit.x && gathered.x < end.x, "{gathered:?}");
    assert_eq!(gather_end(start, end, length, 1.0), end);
    assert_eq!(gather_end(start, end, length, f32::NAN), end);
    assert_eq!(gather_end(start, start, 0.0, 0.0), start);
    let short = Vector::new(-90.0, 20.0, 5.0);
    assert_eq!(gather_end(start, short, 10.0, 0.5), short);
}

#[test]
fn the_owner_chain_has_no_depth_limit_and_an_owner_loop_ends() {
    use p2_test_package::{PackageBuilder, PropertyType};
    use crate::{Value, Vm, classes};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Actor", None);
    package.property(class, "Owner", PropertyType::Object, 0);
    let dir = package.write_to_temp("owner-chain-depth").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let chain: Vec<ObjectId> = (0..100).map(|_| vm.new_object(class, None)).collect();
    for pair in chain.windows(2) {
        vm.store.set(pair[0], classes::Actor::Owner, Value::Object(Some(pair[1])));
    }
    assert!(vm.is_owned_by(chain[0], chain[99]));
    assert!(vm.is_owned_by(chain[5], chain[5]));
    assert!(!vm.is_owned_by(chain[99], chain[0]));
    assert!(vm.in_owner_chain(chain[0], chain[99]) && !vm.in_owner_chain(chain[5], chain[5]));
    vm.store.set(chain[99], classes::Actor::Owner, Value::Object(Some(chain[0])));
    let stranger = vm.new_object(class, None);
    assert!(!vm.is_owned_by(chain[0], stranger));
}
