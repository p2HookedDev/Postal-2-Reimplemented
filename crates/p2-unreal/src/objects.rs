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
        } else if self.store.is_a(id, crate::Kind::MaterialSwitch) {
            self.actor_fx.material_switches.insert(id);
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
                self.set_loader(loader);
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
#[path = "../../p2-tests/unit/p2-unreal/objects.rs"]
mod tests;
