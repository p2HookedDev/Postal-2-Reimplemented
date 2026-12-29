use std::sync::Arc;

use p2_package::{Loader, NAME_CLASS, NAME_CORE};
use p2_test_package::PackageBuilder;

use crate::{LoaderRef, ObjectId, Vm};

pub(crate) struct Imports {
    pub(crate) thing: i32,
    pub(crate) prop: i32,
    pub(crate) body: i32,
    pub(crate) nothing: i32,
    native: i32,
    hidden: i32,
    absent: i32,
    late_thing: i32,
    late_body: i32,
}

pub(crate) fn remap_vm(dir: &str, remap: &str) -> (Vm<Arc<Loader>>, Imports) {
    let mut old = PackageBuilder::new("Old");
    old.class("Kept", None);
    let mut new = PackageBuilder::new("New");
    let thing = new.class("Thing", None);
    new.object(thing, "Prop");
    let hidden = new.object(thing, "Hidden");
    new.private(hidden);
    let mut late = PackageBuilder::new("Late");
    late.class("Early", None);
    let mut meshes = PackageBuilder::new("Meshes");
    let lod_mesh = meshes.import("Engine", (NAME_CORE, NAME_CLASS), p2_package::NAME_LOD_MESH);
    meshes.object(lod_mesh, "Body");
    let mut user = PackageBuilder::new("User");
    let imports = Imports {
        thing: user.import("Old", (NAME_CORE, NAME_CLASS), "Thing"),
        prop: user.import("Old", ("New", "Thing"), "Prop"),
        body: user.import("Meshes", ("Engine", p2_package::NAME_MESH), "Body"),
        nothing: user.import("Old", ("New", "Thing"), "Nothing"),
        native: user.import("New", (NAME_CORE, NAME_CLASS), "Native"),
        hidden: user.import("New", ("New", "Thing"), "Hidden"),
        absent: user.import("Absent", (NAME_CORE, NAME_CLASS), "Thing"),
        late_thing: user.import("Late", (NAME_CORE, NAME_CLASS), "Thing"),
        late_body: user.import("Late", ("Engine", p2_package::NAME_MESH), "Body"),
    };
    let dir = [old, new, meshes, user].map(|package| package.write_to_temp(dir).unwrap())[0].clone();
    std::fs::write(dir.join("Late.usx"), late.bytes()).unwrap();
    let ini = dir.join("Remap.ini");
    std::fs::write(&ini, format!("[Core.System]\nPaths=*.u\nPaths=*.usx\n[PackageRemap]\n{remap}")).unwrap();
    let mut loader = Loader::open_with_ini(&dir, ini, None, &[]).unwrap();
    loader.load_scripts().unwrap();
    (Vm::new(Arc::new(loader)), imports)
}

fn user_ref<L: LoaderRef>(vm: &mut Vm<L>, reference: i32) -> Option<ObjectId> {
    let loader = vm.loader.clone();
    let user = loader.loaded_id("User").unwrap();
    vm.object_ref(&loader.package(user).package, user, reference)
}

#[test]
fn a_class_through_a_remapped_import_is_the_target_class() {
    let (mut vm, imports) = remap_vm("remap-class", "Old=New\n");
    let class = user_ref(&mut vm, imports.thing).unwrap();
    assert_eq!(vm.store.object(class).path, "New.Thing");
    assert_eq!(user_ref(&mut vm, imports.thing), Some(class));
    let target = vm.find_class("New", "Thing").unwrap();
    assert_eq!(vm.class_of_object(class).unwrap(), Some(target));
}

#[test]
fn a_remapped_object_keeps_one_identity_and_the_target_path() {
    let (mut vm, imports) = remap_vm("remap-object", "Old=New\n");
    let prop = user_ref(&mut vm, imports.prop).unwrap();
    assert_eq!(vm.store.object(prop).path, "New.Prop");
    assert!(vm.store.object(prop).class.is_some());
    assert_eq!(user_ref(&mut vm, imports.prop), Some(prop));
    assert_eq!(vm.find_object_by_path(crate::config::ObjectPath::Literal("Old.Prop"), crate::config::ObjectFilter::Named("")), None);
}

#[test]
fn a_mesh_import_binds_the_lod_mesh_export() {
    let (mut vm, imports) = remap_vm("remap-mesh", "");
    let body = user_ref(&mut vm, imports.body).unwrap();
    assert_eq!(vm.store.object(body).path, "Meshes.Body");
    assert_eq!(vm.store.name(vm.store.object(body).class_name), p2_package::NAME_LOD_MESH);
}

#[test]
fn a_failed_import_is_none_and_reported_once() {
    let (mut vm, imports) = remap_vm("remap-missing", "Old=New\n");
    assert_eq!([(); 2].map(|()| user_ref(&mut vm, imports.nothing)), [None, None]);
    assert_eq!(vm.diagnostics.log.iter().filter(|line| *line == "Missing New.Thing Old.Nothing").count(), 1);

    let (mut vm, imports) = remap_vm("remap-missing-target", "Old=New\nOld=Missing\n");
    assert_eq!(user_ref(&mut vm, imports.thing), None);
    assert!(vm.diagnostics.log.iter().any(|line| line.contains("Missing not found")), "{:?}", vm.diagnostics.log);
}

#[test]
fn a_new_loader_reports_a_failed_import_again() {
    let (mut vm, imports) = remap_vm("remap-reported-again", "Old=New\n");
    user_ref(&mut vm, imports.nothing);
    vm.set_loader(vm.loader.clone());
    user_ref(&mut vm, imports.nothing);
    assert_eq!(vm.diagnostics.log.iter().filter(|line| *line == "Missing New.Thing Old.Nothing").count(), 2);
}

#[test]
fn a_class_the_file_lacks_stays_a_stub_for_a_native_class() {
    let (mut vm, imports) = remap_vm("remap-native", "");
    let native = user_ref(&mut vm, imports.native).unwrap();
    assert_eq!(vm.store.object(native).path, "New.Native");
}

#[test]
fn a_private_object_or_a_missing_package_is_none_and_reported() {
    let (mut vm, imports) = remap_vm("remap-private", "");
    assert_eq!([imports.hidden, imports.absent].map(|import| user_ref(&mut vm, import)), [None, None]);
    assert!(vm.diagnostics.log.iter().any(|line| line.ends_with("New.Hidden is not public")), "{:?}", vm.diagnostics.log);
    assert!(vm.diagnostics.log.iter().any(|line| line.contains("package Absent not found")), "{:?}", vm.diagnostics.log);
}

#[test]
fn an_unloaded_package_loads_and_its_import_binds_the_remap_target() {
    let (mut vm, imports) = remap_vm("remap-late", "Late=New\n");
    assert_eq!(vm.loader.loaded_id("Late"), None);
    let thing = user_ref(&mut vm, imports.late_thing).unwrap();
    assert_eq!(vm.store.object(thing).path, "New.Thing");
    assert!(vm.loader.loaded_id("Late").is_some());
}

#[test]
fn a_loader_that_takes_no_more_packages_stubs_a_mesh_import_as_lod_mesh() {
    let (vm, imports) = remap_vm("remap-frozen", "Late=New\n");
    let mut frozen = Vm::new(&*vm.loader);
    let body = user_ref(&mut frozen, imports.late_body).unwrap();
    assert_eq!(frozen.store.object(body).path, "Late.Body");
    assert_eq!(frozen.store.name(frozen.store.object(body).class_name), p2_package::NAME_LOD_MESH);
}
