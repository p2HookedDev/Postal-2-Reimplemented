use super::*;

fn pick(default: (&'static str, i32), candidates: &[(&'static str, i32)], mut inside: impl FnMut(&'static str) -> bool) -> &'static str {
    highest_priority(&mut (), (default, default.1), candidates.iter().copied(), |_, c| Some(c.1), |_, c| inside(c.0)).0
}

#[test]
fn first_of_equal_priorities_wins_and_lower_ones_are_not_tested() {
    let mut tested = Vec::new();
    let best = pick(("default", -1_000_000), &[("low", -2_000_000), ("a", 5), ("b", 5), ("c", 3)], |v| {
        tested.push(v);
        true
    });
    assert_eq!(best, "a");
    assert_eq!(tested, ["a"]);
}

#[test]
fn a_volume_that_does_not_encompass_is_skipped() {
    let best = pick(("none", 0), &[("high", 10), ("low", 5)], |v| v == "low");
    assert_eq!(best, "low");
    assert_eq!(pick(("none", 0), &[("high", 10)], |_| false), "none");
}

#[test]
fn a_candidate_without_a_priority_is_neither_weighed_nor_tested() {
    let mut tested = Vec::new();
    let priority = |_: &(), v: i32| (v != 1).then_some(v * 10);
    let best = highest_priority(&mut (), (0, 0), [1, 2], priority, |_, v| {
        tested.push(v);
        true
    });
    assert_eq!(best, 2);
    assert_eq!(tested, [2]);
}

#[test]
fn the_box_rejects_only_points_outside_it() {
    let bounds = Some((Vector::from([-10.0, 0.0, 5.0]), Vector::from([10.0, 20.0, 6.0])));
    for inside in [[0.0, 10.0, 5.5], [-10.0, 0.0, 5.0], [10.0, 20.0, 6.0]] {
        assert!(box_holds(bounds, inside.into()), "{inside:?}");
    }
    for outside in [[-10.01, 10.0, 5.5], [0.0, 20.01, 5.5], [0.0, 10.0, 4.99], [0.0, 10.0, 6.01]] {
        assert!(!box_holds(bounds, outside.into()), "{outside:?}");
    }
    assert!(box_holds(bounds, [f32::NAN, 10.0, 5.5].into()));
    assert!(box_holds(None, [1e9, -1e9, 0.0].into()));
}

#[test]
fn the_world_box_holds_the_placed_local_box_and_nothing_outside_it_is_inside() {
    let placement = Placement { location: [1000.0, -2000.0, 300.0].into(), rotation: [3000, 12000, -7000].into(), scale: [2.0, -0.5, 3.0].into(), pre_pivot: [10.0, -4.0, 2.0].into() };
    let Placement { location, scale, pre_pivot, .. } = placement;
    let axes = placement.rotation.axes();
    let (min, max) = ([-64.0, -32.0, -128.0], [64.0, 96.0, 16.0]);
    let (low, high) = world_box((min.into(), max.into()), placement, &axes);
    let steps = [0.0, 0.25, 0.5, 0.75, 1.0];
    for tx in steps {
        for ty in steps {
            for tz in steps {
                let t = [tx, ty, tz];
                let local = [0, 1, 2].map(|k| min[k] + (max[k] - min[k]) * t[k]);
                let s = [0, 1, 2].map(|k| (local[k] - pre_pivot[k]) * scale[k]);
                let world = [0, 1, 2].map(|c| location[c] + s[0] * axes[0][c] + s[1] * axes[1][c] + s[2] * axes[2][c]);
                assert!((0..3).all(|c| world[c] >= low[c] && world[c] <= high[c]), "{local:?} -> {world:?} not in {low:?}..{high:?}");
            }
        }
    }
    let middle = [0, 1, 2].map(|c| (low[c] + high[c]) * 0.5);
    for c in 0..3 {
        for beyond in [low[c] - 0.01, high[c] + 0.01] {
            let mut point = middle;
            point[c] = beyond;
            let local = p2_collision::world_to_local(point.into(), location, &axes, scale, pre_pivot).unwrap_or([f32::NAN; 3].into());
            assert!((0..3).any(|k| local[k] < min[k] || local[k] > max[k]), "{point:?} -> {local:?} in the local box");
        }
    }
}

#[test]
fn coords_read_from_a_struct_and_default_to_zero() {
    let frame = [Vector::new(100.0, 0.0, 0.0), Vector::new(0.0, 1.0, 0.0), Vector::new(-1.0, 0.0, 0.0), Vector::new(0.0, 0.0, 1.0)];
    let value = Value::Struct(frame.into_iter().map(Value::Vector).collect());
    assert_eq!(coords_of(Some(&value)), frame);
    assert_eq!(coords_of(None), [Vector::new(0.0, 0.0, 0.0); 4]);
}

#[test]
fn the_zone_number_of_an_actor_is_the_one_in_its_region() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let region = package.struct_type("PointRegion");
    package.property(region, "Zone", PropertyType::Object, 0);
    package.property(region, "iLeaf", PropertyType::Int, 0);
    package.property(region, "ZoneNumber", PropertyType::Byte, 0);
    let class = package.class("Actor", None);
    package.property(class, "Region", PropertyType::Struct(region), 0);
    package.class("Info", None);
    let dir = package.write_to_temp("zone-number-of-region").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let (actor_class, info_class) = (vm.find_class("Fixture", "Actor").unwrap(), vm.find_class("Fixture", "Info").unwrap());
    let (actor, info) = (vm.new_object(actor_class, None), vm.new_object(info_class, None));
    assert_eq!(vm.zone_number_of(actor), 0);
    vm.store.set(actor, classes::Actor::Region, Value::Struct(vec![Value::Object(None), Value::Int(3), Value::Byte(5)]));
    assert_eq!(vm.zone_number_of(actor), 5);
    assert_eq!(vm.zone_number_of(info), 0);
}
