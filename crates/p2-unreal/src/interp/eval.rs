use p2_package::PackageId;
use crate::{ClassId, Error, NameId, LoaderRef, Value, Vm};
use super::{Frame, MAX_SCRIPT_DEPTH, cast_link, cast_of_link, linked, set_link};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(super) fn name_const(&mut self, frame: &Frame, link: Option<u32>, name: usize) -> NameId {
        if let Some(id) = linked(frame, link) {
            return NameId(id as u32);
        }
        let id = self.package_name(frame.function.package, name);
        set_link(frame, link, u64::from(id.0));
        id
    }

    pub(crate) fn object_const(&mut self, package: PackageId, reference: i32) -> Value {
        if let Some(&object) = self.script.lookups.object_consts.get(&(package, reference)) {
            return Value::Object(Some(object));
        }
        let loader = self.loader.clone();
        let object = self.object_ref(&loader.package(package).package, package, reference);
        if let Some(object) = object {
            self.script.lookups.object_consts.insert((package, reference), object);
        }
        Value::Object(object)
    }

    pub(super) fn new_from(&mut self, outer: Option<Value>, name: Option<Value>, flags: i32, class: Value) -> Result<Value, Error> {
        let outer = match outer {
            Some(Value::Object(outer)) => outer,
            _ => None,
        };
        let name = match name {
            Some(Value::Name(name)) if name != NameId::NONE => Some(self.store.name(name).to_owned()),
            Some(Value::Str(name)) if !name.is_empty() => Some(name.to_string()),
            _ => None,
        };
        let class = match class {
            Value::Object(Some(object)) => self.class_of_object(object)?,
            _ => None,
        };
        Ok(match class {
            Some(class) => {
                let object = self.allocate_object(class, name.as_deref());
                self.store.set(object, classes::Object::Outer, Value::Object(outer));
                // Scripts may set only these bits during construction.
                const SCRIPT_FLAGS: i32 = 0x0078_4085;
                self.store.set(object, classes::Object::ObjectFlags, Value::Int(flags & SCRIPT_FLAGS));
                self.load_made_object_config(object, class);
                Value::Object(Some(object))
            }
            None => Value::Object(None),
        })
    }

    pub(super) fn in_place_ok(&self) -> bool {
        self.diagnostics.function_profile.is_none() && self.diagnostics.script_trace.is_none() && self.script.script_depth < MAX_SCRIPT_DEPTH
    }

    pub(super) fn meta_cast(&mut self, frame: &Frame, link: Option<u32>, class: i32, value: Value) -> Result<Value, Error> {
        let package = frame.function.package;
        Ok(match value {
            Value::Object(Some(object)) => match self.class_of_object(object)? {
                Some(of) => {
                    let key = (of, package, class, true);
                    let keeps = match self.known_cast(frame, link, key) {
                        Some(keeps) => keeps,
                        None => {
                            let target = self.cast_target(package, class);
                            let keeps = self.class_is_a(of, target);
                            self.script.lookups.casts.insert(key, keeps);
                            keeps
                        }
                    };
                    Value::Object(keeps.then_some(object))
                }
                None => Value::Object(None),
            },
            _ => Value::Object(None),
        })
    }

    pub(super) fn dynamic_cast(&mut self, frame: &Frame, link: Option<u32>, class: i32, value: Value) -> Value {
        let package = frame.function.package;
        let Value::Object(Some(object)) = value else { return Value::Object(None) };
        // The host viewport shares its script class with remote players, so its exception cannot enter the class cache.
        if self.viewport() == Some(object) {
            let target = self.cast_target(package, class);
            if self.store.name(target).eq_ignore_ascii_case(crate::client::VIEWPORT) {
                return Value::Object(Some(object));
            }
        }
        let key = self.store.object(object).class.map(|of| (of, package, class, false));
        if let Some(keeps) = key.and_then(|key| self.known_cast(frame, link, key)) {
            return Value::Object(keeps.then_some(object));
        }
        let target = self.cast_target(package, class);
        let class_name = self.store.name(target);
        let keeps = self.store.is_a(object, target) || self.stub_is_a(object, class_name);
        if let Some(key) = key {
            self.script.lookups.casts.insert(key, keeps);
        }
        Value::Object(keeps.then_some(object))
    }

    fn known_cast(&self, frame: &Frame, link: Option<u32>, key: (ClassId, PackageId, i32, bool)) -> Option<bool> {
        if let Some(keeps) = linked(frame, link).and_then(|value| cast_of_link(value, key.0)) {
            return Some(keeps);
        }
        let keeps = *self.script.lookups.casts.get(&key)?;
        set_link(frame, link, cast_link(key.0, keeps));
        Some(keeps)
    }
}
