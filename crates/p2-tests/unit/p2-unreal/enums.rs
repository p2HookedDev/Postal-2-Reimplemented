use super::*;

#[test]
fn bytes_round_trip_and_unknown_ones_read_as_none() {
    for byte in 0..=14 {
        assert_eq!(EPhysics::from_byte(byte).map(|physics| physics as u8), Some(byte));
    }
    assert_eq!(EPhysics::from_byte(15), None);
    for byte in [1, 2, 8, 10, 11] {
        assert_eq!(EDrawType::from_byte(byte).map(|draw_type| draw_type as u8), Some(byte));
    }
    assert_eq!(EDrawType::from_byte(0), None);
}

#[test]
fn every_variant_round_trips_through_from_byte() {
    for &physics in EPhysics::ALL {
        assert_eq!(EPhysics::from_byte(physics as u8), Some(physics));
    }
    for &occlusion in ESoundOcclusion::ALL {
        assert_eq!(ESoundOcclusion::from_byte(occlusion as u8), occlusion);
    }
    assert_eq!(ESoundOcclusion::from_byte(5), ESoundOcclusion::Default);
    for &role in ENetRole::ALL {
        assert_eq!(ENetRole::from_byte(role as u8), Some(role));
    }
    for &status in ESAStatus::ALL {
        assert_eq!(ESAStatus::from_byte(status as u8), Some(status));
    }
    for &orientation in ECamOrientation::ALL {
        assert_eq!(ECamOrientation::from_byte(orientation as u8), Some(orientation));
    }
    for &style in EPathStyle::ALL {
        assert_eq!(EPathStyle::from_byte(style as u8), Some(style));
    }
    for &prop in ESceneProp::ALL {
        assert_eq!(ESceneProp::from_byte(prop as u8), Some(prop));
    }
}

#[test]
fn a_corona_actor_draws_nothing_and_the_filter_writes_dt_none() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let class = package.class("Actor", None);
    package.property(class, "bCorona", PropertyType::Bool, 0);
    package.property(class, "DrawType", PropertyType::Byte, 0);
    let dir = package.write_to_temp("corona-drawn-type").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fixture", "Actor").unwrap();
    let [lamp, sign] = [(); 2].map(|()| vm.new_object(class, None));
    for actor in [lamp, sign] {
        vm.store.set(actor, classes::Actor::DrawType, crate::Value::Byte(EDrawType::StaticMesh as u8));
        vm.filter_corona(actor);
    }
    vm.store.set(lamp, classes::Actor::bCorona, crate::Value::Bool(true));
    assert_eq!([lamp, sign].map(|actor| vm.drawn_type(actor)), [None, Some(EDrawType::StaticMesh)]);
    assert_eq!(vm.draw_type_of(lamp), Some(EDrawType::StaticMesh));
    for actor in [lamp, sign] {
        vm.filter_corona(actor);
    }
    assert_eq!([lamp, sign].map(|actor| vm.draw_type_of(actor)), [None, Some(EDrawType::StaticMesh)]);
}
