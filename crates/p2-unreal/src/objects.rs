use std::sync::Arc;
use p2_package::PackageId;
use p2_script::read_properties;
use crate::object::Stamp;
use crate::{ClassId, Error, LoaderRef, Object, ObjectId, Value, Vm, class_export_index, editor_only, interp, memory};

pub(crate) const TRANSIENT: &str = "Transient.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetFailure {
    Skipped,
    Ends,
}

impl<L: LoaderRef> Vm<L> {
    pub fn find_class(&mut self, package: &str, name: &str) -> Result<ClassId, Error> {
        let (id, export) = self.class_export(package, name)?;
        self.load_class(id, export)
    }

    pub(crate) fn class_export(&mut self, package: &str, name: &str) -> Result<(PackageId, usize), Error> {
        let id = self.loader.loaded_id(package).ok_or_else(|| Error::PackageNotLoaded(package.to_owned()))?;
        if !self.store.class_exports.contains_key(&id) {
            let phase = self.profile_start();
            let pkg = &self.loader.package(id).package;
            let index = class_export_index(pkg.exports.iter().map(|e| (e.class_index, pkg.name(e.object_name))));
            self.store.class_exports.insert(id, index);
            self.profile_phase("load: class index", phase);
        }
        let export = self
            .store
            .class_exports
            .get(&id)
            .and_then(|index| index.get(&name.to_ascii_lowercase()).copied())
            .ok_or_else(|| Error::ClassNotFound(format!("{package}.{name}")))?;
        Ok((id, export))
    }

    pub fn overlay_function(&mut self, retail: (&str, &str, &str), ours: (&str, &str, &str)) -> bool {
        let (Some(from), Some(to)) = (self.class_function(retail), self.class_function(ours)) else { return false };
        if self.script.overlays.insert(from, to) != Some(to) {
            self.invalidate_named_calls();
        }
        true
    }

    fn class_function(&mut self, (package, class, function): (&str, &str, &str)) -> Option<(PackageId, usize)> {
        let class = self.find_class(package, class).ok()?;
        let (package, export) = (self.store.class(class).package, self.store.class(class).export);
        self.find_child(package, export, function, false).ok().flatten()
    }

    pub fn new_object(&mut self, class: ClassId, name: Option<&str>) -> ObjectId {
        let object = self.allocate_object(class, name);
        self.load_made_object_config(object, class);
        object
    }

    pub(crate) fn load_made_object_config(&mut self, object: ObjectId, class: ClassId) {
        if !self.store.class(class).reads_object_config() {
            return;
        }
        let mut mem = self.store.object(object).mem().clone();
        self.load_object_config(object, class, &mut mem);
        if let Some((_, slot)) = self.store.mem_mut(object, Stamp::Drawn) {
            *slot = mem;
        }
    }

    pub(crate) fn allocate_object(&mut self, class: ClassId, name: Option<&str>) -> ObjectId {
        let keyed = |path: String| {
            let key = path.to_ascii_lowercase();
            (path, key)
        };
        let (path, key) = match name {
            Some(name) => keyed(format!("{TRANSIENT}{name}")),
            None => loop {
                let counter = self.store.name_counters.entry(class).or_insert(0);
                let (path, key) = keyed(format!("{TRANSIENT}{}{counter}", self.store.names[self.store.classes[class.0 as usize].name.0 as usize]));
                *counter += 1;
                if !self.store.object_ids.contains_key(&key) {
                    break (path, key);
                }
            },
        };
        let mem = self.store.class(class).defaults.clone();
        let name = self.intern(&path[TRANSIENT.len()..]);
        let object = Object::new(name, self.store.class(class).name, path, Some(class), mem);
        let id = ObjectId(self.store.objects.len() as u32);
        self.store.objects.push(object);
        self.store.object_ids.insert(key, id);
        self.set_header(id, class);
        id
    }

    pub(crate) fn duplicate_object(&mut self, template: ObjectId) -> ObjectId {
        let Some(class) = self.store.object(template).class else { return template };
        let copy = self.new_object(class, None);
        let mem = self.store.object(template).mem().clone();
        if let Some((_, slot)) = self.store.mem_mut(copy, Stamp::Drawn) {
            *slot = mem;
        }
        self.set_header(copy, class);
        copy
    }

    /// Written at `Object`'s own slots: a subclass may declare its own `Name`, which a lookup by name finds first.
    fn set_header(&mut self, id: ObjectId, class: ClassId) {
        if self.store.class(class).is_actor() {
            self.store.actor_ids.insert(id);
            self.store.dynamic_ids.added(id);
            self.world.scene_managers.joined(id);
        }
        let name = self.store.object(id).name;
        if let Some(slot) = self.store.class(class).name_slot {
            self.store.set_property_at(id, slot, Value::Name(name));
        }
        let class_object = self.class_object(class);
        if let Some(slot) = self.store.class(class).class_slot {
            self.store.set_property_at(id, slot, Value::Object(Some(class_object)));
        }
    }

    pub(crate) fn class_object(&mut self, class: ClassId) -> ObjectId {
        if let Some(class_object) = self.store.class(class).class_object {
            return class_object;
        }
        let class_path = format!("{}.{}", self.loader.package(self.store.class(class).package).name, self.store.name(self.store.class(class).name));
        let class_object = self.stub(&class_path, crate::class_load::CLASS);
        self.store.classes[class.0 as usize].class_object = Some(class_object);
        class_object
    }

    pub(crate) fn object_key(&self, path: &str, class_name: &str) -> String {
        let key = path.to_ascii_lowercase();
        let Some(&existing) = self.store.object_ids.get(&key) else { return key };
        let existing = self.store.name(self.store.object(existing).class_name);
        if class_name.is_empty() || existing.eq_ignore_ascii_case(class_name) {
            return key;
        }
        let ours = self.loader.loaded_export_by_path_of_class(path, class_name);
        let theirs = self.loader.loaded_export_by_path_of_class(path, existing);
        match (ours, theirs) {
            (Some(ours), Some(theirs)) if ours != theirs => format!("{key}|{}", class_name.to_ascii_lowercase()),
            _ => key,
        }
    }

    pub(crate) fn export_of(&self, object: ObjectId) -> Option<(PackageId, usize)> {
        let object = self.store.object(object);
        let class = self.store.name(object.class_name);
        std::iter::once(class)
            .chain(interp::intrinsic_subclasses(class))
            .find_map(|class| self.loader.loaded_export_by_path_of_class(&object.path, class))
            .or_else(|| self.loader.loaded_export_by_path(&object.path))
    }

    pub fn stub(&mut self, path: &str, class_name: &str) -> ObjectId {
        let key = self.object_key(path, class_name);
        if let Some(&id) = self.store.object_ids.get(&key) {
            return id;
        }
        let name = path.rsplit('.').next().unwrap_or(path);
        let object = Object::new(self.intern(name), self.intern(class_name), path.to_owned(), None, memory::Mem::default());
        let id = ObjectId(self.store.objects.len() as u32);
        self.store.objects.push(object);
        self.store.object_ids.insert(key, id);
        id
    }

    pub(crate) fn load_package(&mut self, package: &str) {
        if self.loader.loaded_id(package).is_some() || self.loader.find(package).is_none() {
            return;
        }
        match self.loader.with_package(package) {
            Some(Ok(loader)) => {
                self.loader = loader;
                self.diagnostics.log.push(format!("Loaded package {package} for script"));
            }
            Some(Err(error)) => self.diagnostics.log.push(format!("Could not load package {package}: {error}")),
            None => {}
        }
    }

    pub(crate) fn static_load_object(&mut self, path: &str, class_name: &str, failure: TargetFailure) -> Result<Option<ObjectId>, Error> {
        if let Some(found) = self.load_by_path(path, class_name)? {
            return Ok(Some(found));
        }
        let Some((outer, name)) = path.rsplit_once('.') else { return Ok(None) };
        let outer = outer.rsplit_once('.').map_or(outer, |(_, last)| last);
        let loader = self.loader.clone();
        for target in loader.remap_targets(outer) {
            match self.load_by_path(&format!("{target}.{name}"), class_name)? {
                Some(found) => return Ok(Some(found)),
                None if failure == TargetFailure::Ends => return Ok(None),
                None => {}
            }
        }
        Ok(None)
    }

    pub(crate) fn static_load_class(&mut self, path: &str) -> Option<ClassId> {
        let class = self.static_load_object(path, crate::class_load::CLASS, TargetFailure::Ends).ok()??;
        self.class_of_object(class).ok()?
    }

    fn load_by_path(&mut self, path: &str, class_name: &str) -> Result<Option<ObjectId>, Error> {
        let Some((package, name)) = path.split_once('.') else { return Ok(None) };
        self.load_package(package);
        let from_file = if class_name.eq_ignore_ascii_case(crate::class_load::CLASS) {
            match self.find_class(package, name) {
                Ok(class) => Some(self.class_object(class)),
                Err(Error::ClassNotFound(_) | Error::PackageNotLoaded(_)) => None,
                Err(e) => return Err(e),
            }
        } else {
            let export_class = match self.export_class(path, class_name) {
                Some(export_class) => export_class,
                None => self.side_export(path).map(|(side, export)| side.package.object_name(side.package.exports[export].class_index).unwrap_or(crate::class_load::CLASS).to_owned()),
            };
            export_class.map(|export_class| self.stub(path, &export_class)).filter(|&found| self.store.is_a(found, class_name) || self.stub_is_a(found, class_name))
        };
        Ok(from_file.or_else(|| self.store.object_ids.get(&self.object_key(path, class_name)).copied().filter(|&found| self.store.is_a(found, class_name))))
    }

    pub(crate) fn load_stub(&mut self, object: ObjectId) {
        if self.store.object(object).class.is_none()
            && let Some((package, export)) = self.export_of(object)
            && self.load_object(package, export).is_err()
        {
            self.diagnostics.log.push(format!("Could not load {}", self.store.object(object).path));
        }
    }

    pub fn load_object(&mut self, package: PackageId, export: usize) -> Result<ObjectId, Error> {
        let loader = self.loader.clone();
        let loaded = loader.package(package);
        let pkg = &loaded.package;
        let entry = pkg.exports.get(export).ok_or(Error::BadExport(export))?;
        let id = self.object_ref(pkg, package, export as i32 + 1).ok_or(Error::BadExport(export))?;
        let Some((class_package, class_export)) = self.loader.loaded_export(package, entry.class_index) else {
            return Ok(id);
        };
        if self.store.object(id).class.is_some() || editor_only(pkg, export) {
            return Ok(id);
        }
        let class = self.load_class(class_package, class_export)?;
        let layout = Arc::clone(&self.store.class(class).layout);
        let mut properties = self.store.class(class).defaults.clone();
        if self.store.class(class).reads_object_config() {
            self.load_object_config(id, class, &mut properties);
        }
        let mut r = pkg.export_reader(&loaded.data, entry)?;
        let tags = read_properties(pkg, &mut r, &layout)?;
        self.apply(pkg, package, &layout, self.store.class(class).mem, &mut properties, tags.values);
        self.store.objects[id.0 as usize].class = Some(class);
        if let Some((_, slot)) = self.store.mem_mut(id, Stamp::Drawn) {
            *slot = properties;
        }
        self.set_header(id, class);
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use p2_package::Loader;
    use p2_test_package::PackageBuilder;

    use crate::{ObjectId, Value, Vm};

    fn per_object_package(name: &str) -> (PackageBuilder, i32, i32) {
        use p2_script::flags::{CLASS_CONFIG, CLASS_PER_OBJECT_CONFIG, CPF_CONFIG};
        let mut package = PackageBuilder::new(name);
        let object = package.class("Object", None);
        package.property(object, "Outer", p2_test_package::PropertyType::Object, 0);
        let browser = package.class("Browser", Some(object));
        package.class_flags(browser, CLASS_CONFIG | CLASS_PER_OBJECT_CONFIG);
        for property in ["Count", "Extra"] {
            package.int_property(browser, property, CPF_CONFIG);
        }
        (package, object, browser)
    }

    fn per_object_vm(package: &PackageBuilder, dir: &str) -> Vm<Arc<Loader>> {
        let dir = package.write_to_temp(dir).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        Vm::new(Arc::new(loader))
    }

    #[test]
    fn a_per_object_config_object_from_a_package_reads_its_outers_ini_before_its_saved_properties() {
        let (mut package, _, browser) = per_object_package("Menus");
        let saved = package.object(browser, "Saved");
        package.default_int(saved, "Count", 9);
        let mut vm = per_object_vm(&package, "per-object-package");
        vm.add_config("Menus", p2_package::Ini::parse("[Saved]\nCount=3\nExtra=4\n"));
        let id = vm.loader().loaded_id("Menus").unwrap();
        let saved = vm.load_object(id, saved as usize - 1).unwrap();
        assert_eq!(["Count", "Extra"].map(|name| vm.store.get(saved, name)), [9, 4].map(|n| Some(Value::Int(n))));
    }

    #[test]
    fn new_sets_the_outer_before_a_per_object_config_picks_its_ini() {
        use p2_test_package::{Script, token::Token};
        let (mut package, object, browser) = per_object_package("Fixture");
        let maker = package.class("Maker", Some(object));
        let make = package.function(maker, "Make", 0);
        let name = package.name("Mine") as i32;
        let new = Script::new().token(Token::Return).token(Token::New).token(Token::SelfObject).token(Token::NameConst).object(name);
        package.script(make, new.token(Token::Nothing).token(Token::ObjectConst).object(browser));
        let mut vm = per_object_vm(&package, "per-object-new");
        vm.add_config("System", p2_package::Ini::parse("[Mine]\nCount=3\n"));
        vm.add_config("Menu", p2_package::Ini::parse("[Mine]\nCount=5\n"));
        let maker = vm.find_class("Fixture", "Maker").unwrap();
        let menu = vm.new_object(maker, Some("Menu"));
        let function = vm.find_function(maker, "Make").unwrap().unwrap();
        let Some(Value::Object(Some(made))) = vm.call(&function, Some(menu), maker, []).unwrap() else { panic!("new made nothing") };
        assert_eq!([vm.store.get(made, "Count"), vm.store.get(made, "Outer")], [Some(Value::Int(5)), Some(Value::Object(Some(menu)))]);
    }

    #[test]
    fn export_class_distinguishes_misses_and_prefers_requested_types_at_one_path() {
        let mut p = PackageBuilder::new("Exports");
        let path = "Exports.Shared";
        let model = "Model";
        let mesh = "Mesh";
        let skeletal = "SkeletalMesh";
        for name in [model, skeletal, mesh] {
            let class = p.class(name, None);
            p.object(class, "Shared");
        }
        let dir = p.write_to_temp("export-priority").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load("Exports").unwrap();
        let vm = Vm::new(Arc::new(loader));
        assert_eq!(vm.export_class("Unloaded.Shared", mesh), None);
        assert_eq!(vm.export_class("Exports.Absent", mesh), Some(None));
        for (wanted, found) in [("", model), ("Unknown", model), ("mesh", mesh), ("LodMesh", skeletal), ("Primitive", skeletal)] {
            assert_eq!(vm.export_class(path, wanted), Some(Some(found.to_owned())), "{wanted}");
        }
    }

    #[test]
    fn dynamic_load_object_loads_a_package_the_map_did_not() {
        let mut assets = PackageBuilder::new("LateAssets");
        assets.class("Thing", None);
        let dir = assets.write_to_temp("late-package").unwrap();
        PackageBuilder::new("EarlyScripts").write_to_temp("late-package").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load("EarlyScripts").unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        assert!(vm.loader().loaded_id("LateAssets").is_none());
        let class = vm.stub("Core.Class", "Class");
        let found = vm.call_native("DynamicLoadObject", None, &mut [Value::Str("LateAssets.Thing".into()), Value::Object(Some(class))]).unwrap();
        assert!(vm.loader().loaded_id("LateAssets").is_some());
        assert!(matches!(found, Some(Value::Object(Some(_)))), "{found:?}");
        assert!(vm.loader().loaded_id("EarlyScripts").is_some());
    }

    #[test]
    fn dynamic_load_object_reads_a_package_a_borrowed_loader_cannot_take() {
        let mut assets = PackageBuilder::new("SideAssets");
        let thing = assets.class("Thing", None);
        assets.int_property(thing, "Count", 0);
        let dir = assets.write_to_temp("side-package").unwrap();
        let loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        let mut vm = Vm::new(&loader);
        let class = vm.stub("Core.IntProperty", "Class");
        let load = |vm: &mut Vm<&Loader>, path: &str| vm.call_native("DynamicLoadObject", None, &mut [Value::Str(path.into()), Value::Object(Some(class))]).unwrap();
        assert!(matches!(load(&mut vm, "SideAssets.Count"), Some(Value::Object(Some(_)))));
        assert_eq!(load(&mut vm, "SideAssets.Missing"), Some(Value::Object(None)));
        assert_eq!(load(&mut vm, "Nowhere.Count"), Some(Value::Object(None)));
    }

    #[test]
    fn dynamic_load_object_finds_an_old_path_in_a_remap_target_and_skips_a_missing_one() {
        let (mut vm, _) = crate::class_load::tests::remap_vm("remap-dynamic-load", "Old=New
Old=Missing
Gone=New
");
        let class = vm.stub("Core.Class", "Class");
        let thing = vm.find_class("New", "Thing").unwrap();
        let thing = vm.class_object(thing);
        let call = |vm: &mut Vm<Arc<Loader>>, native: &str, path: &str, class: ObjectId| match vm.call_native(native, None, &mut [Value::Str(path.into()), Value::Object(Some(class))]).unwrap() {
            Some(Value::Object(found)) => found.map(|found| vm.store.object(found).path.clone()),
            other => panic!("{other:?}"),
        };
        assert_eq!(call(&mut vm, "DynamicLoadObject", "Old.Thing", class).as_deref(), Some("New.Thing"));
        assert_eq!(call(&mut vm, "DynamicLoadObject", "Gone.Thing", class).as_deref(), Some("New.Thing"));
        assert_eq!(call(&mut vm, "DynamicLoadObject", "Old.Prop", thing).as_deref(), Some("New.Prop"));
        assert_eq!(call(&mut vm, "DynamicLoadObject", "Old.Nothing", thing), None);
        assert_eq!(call(&mut vm, "FindObject", "Old.Thing", class), None);
        assert_eq!(vm.static_load_object("Old.Thing", crate::class_load::CLASS, super::TargetFailure::Ends).unwrap(), None);
        let thing_class = vm.find_class("New", "Thing").unwrap();
        let made = vm.new_object(thing_class, Some("Made"));
        let made_path = vm.store.object(made).path.clone();
        assert_eq!(call(&mut vm, "DynamicLoadObject", &made_path, thing), Some(made_path));
    }

    #[test]
    fn an_overlay_answers_every_subclass_lookup_and_needs_both_functions() {
        let mut package = PackageBuilder::new("Pages");
        let page = package.class("Page", None);
        package.function(page, "AddHelpItem", 0);
        package.class("Options", Some(page));
        let graft = package.class("Graft", Some(page));
        package.function(graft, "AddHelpItem", 0);
        let dir = package.write_to_temp("function-overlay").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let found = |vm: &mut Vm<Arc<Loader>>, class: &str| {
            let class = vm.find_class("Pages", class).unwrap();
            vm.find_function(class, "AddHelpItem").unwrap().map(|function| (function.package, function.export))
        };
        let (retail, ours) = (found(&mut vm, "Page"), found(&mut vm, "Graft"));
        assert_ne!(retail, ours);
        assert_eq!(found(&mut vm, "Options"), retail);
        assert!(!vm.overlay_function(("Pages", "Page", "Missing"), ("Pages", "Graft", "AddHelpItem")));
        assert!(vm.overlay_function(("Pages", "Page", "AddHelpItem"), ("Pages", "Graft", "AddHelpItem")));
        assert_eq!(found(&mut vm, "Options"), ours, "the cached retail lookup is dropped");
        assert_eq!(found(&mut vm, "Page"), ours);
    }

    #[test]
    fn the_running_scene_is_the_actor_walks_through_spawns_removals_and_a_stub_loaded_late() {
        use p2_test_package::PropertyType;
        use crate::{Kind, classes, object::Stamp};
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
        let scene = package.class("SceneManager", Some(actor));
        package.property(scene, "bIsRunning", PropertyType::Bool, 0);
        let dir = package.write_to_temp("running-scene").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let (actor, scene) = (vm.find_class("Fixture", "Actor").unwrap(), vm.find_class("Fixture", "SceneManager").unwrap());
        let walked = |vm: &Vm<Arc<Loader>>| vm.actors().find(|&a| vm.store.is_a(a, Kind::SceneManager) && !vm.store.is_deleted(a) && vm.store.read_or(a, classes::SceneManager::bIsRunning, false));
        let both = |vm: &mut Vm<Arc<Loader>>| (vm.running_scene(), walked(vm));
        let run = |vm: &mut Vm<Arc<Loader>>, scene| {
            vm.store.set(scene, classes::SceneManager::bIsRunning, Value::Bool(true));
        };
        let late = vm.stub("Fixture.LateScene", "SceneManager");
        vm.new_object(actor, None);
        let [first, second] = [(); 2].map(|()| vm.new_object(scene, None));
        assert_eq!(both(&mut vm), (None, None));
        run(&mut vm, second);
        assert_eq!(both(&mut vm), (Some(second), Some(second)));
        run(&mut vm, first);
        assert_eq!(both(&mut vm), (Some(first), Some(first)));
        vm.store.actor_ids.remove(&first);
        assert_eq!(both(&mut vm), (Some(second), Some(second)));

        let defaults = vm.store.class(scene).defaults.clone();
        vm.store.objects[late.0 as usize].class = Some(scene);
        if let Some((_, slot)) = vm.store.mem_mut(late, Stamp::Drawn) {
            *slot = defaults;
        }
        vm.set_header(late, scene);
        run(&mut vm, late);
        assert_eq!(both(&mut vm), (Some(late), Some(late)));
    }
}
