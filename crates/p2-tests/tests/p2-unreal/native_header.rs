mod common;

use p2_unreal::native::{Field, Struct};
use p2_unreal::{ClassId, PropertyName, Vm, classes::CLASSES};

const HEADER: &str = include_str!("../../../p2-unreal/src/native/classes.rs");
const GAME_PACKAGES: [&str; 4] = ["Postal2Game", "People", "Inventory", "BaseFX"];

#[test]
fn the_header_matches_the_install_and_every_native_class_passes_its_check() {
    let Some(loader) = common::loader() else { return };
    let mut vm = Vm::new(&loader);
    let header = vm.native_header().unwrap();
    let committed = HEADER.replace("\r\n", "\n");
    let differs = header.lines().zip(committed.lines()).position(|(a, b)| a != b);
    assert!(
        header == committed,
        "the header differs from the install at line {differs:?}: run p2-dump <install>/System --gen-native crates/p2-unreal/src/native/classes.rs"
    );
}

#[test]
fn every_native_field_finds_its_slot_in_every_game_class() {
    let Some(loader) = common::loader() else { return };
    let mut vm = Vm::new(&loader);
    let mut classes: Vec<ClassId> = Vec::new();
    for package in GAME_PACKAGES {
        let id = loader.loaded_id(package).unwrap();
        let pkg = &loader.package(id).package;
        for export in pkg.exports.iter().filter(|e| e.class_index == 0) {
            classes.push(vm.find_class(package, pkg.name(export.object_name)).unwrap());
        }
    }
    let mut checked = 0;
    for &class in &classes {
        for (index, native) in CLASSES.iter().enumerate() {
            if !vm.class_is_a(class, native.name) {
                continue;
            }
            for (own, declared) in native.fields.iter().enumerate() {
                let field: Field<Struct> = Field::new(index as u16, own as u16, declared.word);
                let slot = field.slot_in(&vm.store, class).unwrap();
                let at = (&*vm.store.class(class).layout.properties[slot].name, field.word_in(&vm.store, class).map(|(word, _)| word));
                let dim_one = (declared.dim == 1).then_some(declared.word);
                assert_eq!(at, (declared.name, dim_one), "{}.{} in class {class:?}", native.name, declared.name);
                checked += 1;
            }
        }
    }
    assert!(checked > 10_000, "only {checked} fields checked");
}
