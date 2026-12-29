use std::sync::Arc;

use p2_package::Package;
use rustc_hash::FxHashMap;

use crate::layout::{LayoutCache, Layouts, Resolve, Source, layout_key, reference};
use crate::value::{Properties, StoredValue, read_properties};
use crate::{Error, export_at};

#[derive(Debug, Clone)]
pub struct Layer<'a> {
    pub package: &'a Package,
    pub properties: Properties,
}

#[derive(Debug, Clone)]
pub struct ObjectProperties<'a> {
    pub defaults: Arc<[Arc<Layer<'a>>]>,
    pub saved: Layer<'a>,
    pub native_offset: usize,
}

impl<'a> ObjectProperties<'a> {
    pub fn get(&self, name: &str, index: u32) -> Option<(&'a Package, &StoredValue)> {
        self.layers().rev().find_map(|layer| find(&layer.properties, name, index).map(|value| (layer.package, value)))
    }

    pub fn member(&self, name: &str, index: u32, member: &str) -> Option<(&'a Package, &StoredValue)> {
        self.layers().rev().find_map(|layer| match find(&layer.properties, name, index)? {
            StoredValue::Struct(members) => find(members, member, 0).map(|value| (layer.package, value)),
            _ => None,
        })
    }

    pub fn bool(&self, name: &str) -> bool {
        matches!(self.get(name, 0), Some((_, StoredValue::Bool(true))))
    }

    pub fn byte(&self, name: &str) -> u8 {
        match self.get(name, 0) {
            Some((_, &StoredValue::Byte(value))) => value,
            _ => 0,
        }
    }

    pub fn int(&self, name: &str) -> i32 {
        match self.get(name, 0) {
            Some((_, &StoredValue::Int(value))) => value,
            _ => 0,
        }
    }

    pub fn float(&self, name: &str) -> f32 {
        match self.get(name, 0) {
            Some((_, &StoredValue::Float(value))) => value,
            _ => 0.0,
        }
    }

    pub fn object(&self, name: &str) -> Option<(&'a Package, i32)> {
        match self.get(name, 0) {
            Some((package, &StoredValue::Object(reference))) if reference != 0 => Some((package, reference)),
            _ => None,
        }
    }

    pub fn object_in(&self, name: &str, package: &Package) -> Option<i32> {
        self.object(name).filter(|&(found, _)| std::ptr::eq(found, package)).map(|(_, reference)| reference)
    }

    pub fn reference_in(&self, name: &str, package: &Package) -> i32 {
        self.object_in(name, package).unwrap_or(0)
    }

    pub fn vector(&self, name: &str) -> [f32; 3] {
        self.members(name, ["X", "Y", "Z"], |value| match *value {
            StoredValue::Float(value) => Some(value),
            _ => None,
        })
    }

    pub fn rotator(&self, name: &str) -> [i32; 3] {
        self.members(name, ["Pitch", "Yaw", "Roll"], |value| match *value {
            StoredValue::Int(value) => Some(value),
            _ => None,
        })
    }

    pub fn color(&self, name: &str) -> [u8; 4] {
        self.members(name, ["R", "G", "B", "A"], |value| match *value {
            StoredValue::Byte(value) => Some(value),
            _ => None,
        })
    }

    pub fn matrix(&self, name: &str) -> Option<[[f32; 4]; 4]> {
        let mut matrix = None;
        for layer in self.layers() {
            let Some(StoredValue::Struct(planes)) = find(&layer.properties, name, 0) else { continue };
            let rows = matrix.get_or_insert([[0.0; 4]; 4]);
            for (row, plane) in rows.iter_mut().zip(["XPlane", "YPlane", "ZPlane", "WPlane"]) {
                let Some(StoredValue::Struct(members)) = find(planes, plane, 0) else { continue };
                for (component, axis) in row.iter_mut().zip(["X", "Y", "Z", "W"]) {
                    if let Some(&StoredValue::Float(value)) = find(members, axis, 0) {
                        *component = value;
                    }
                }
            }
        }
        matrix
    }

    fn members<T: Default, const N: usize>(&self, name: &str, members: [&str; N], value: impl Fn(&StoredValue) -> Option<T>) -> [T; N] {
        members.map(|member| self.member(name, 0, member).and_then(|(_, stored)| value(stored)).unwrap_or_default())
    }

    fn layers(&self) -> impl DoubleEndedIterator<Item = &Layer<'a>> {
        self.defaults.iter().map(|layer| &**layer).chain(std::iter::once(&self.saved))
    }
}

fn find<'v>(properties: &'v Properties, name: &str, index: u32) -> Option<&'v StoredValue> {
    properties.values.iter().find(|p| p.array_index == index && p.name.eq_ignore_ascii_case(name)).map(|p| &p.value)
}

pub struct Objects<'a, R: ?Sized> {
    resolver: &'a R,
    layouts: Layouts<&'a R>,
    defaults: FxHashMap<(usize, usize), Arc<[Arc<Layer<'a>>]>>,
}

impl<'a, R: Resolve + ?Sized> Objects<'a, R> {
    pub fn new(resolver: &'a R) -> Self {
        Self::with_layout_cache(resolver, LayoutCache::default())
    }

    pub fn with_layout_cache(resolver: &'a R, cache: LayoutCache) -> Self {
        Self { resolver, layouts: Layouts::with_cache(resolver, cache), defaults: FxHashMap::default() }
    }

    pub fn into_layout_cache(self) -> LayoutCache {
        self.layouts.cache
    }

    pub fn read(&mut self, src: Source<'a>, export: usize) -> Result<ObjectProperties<'a>, Error> {
        let entry = export_at(src.package, export)?;
        let (class_src, class_export) = reference(self.resolver, src, entry.class_index)?;
        let defaults = self.defaults(class_src, class_export)?;
        let layout = self.layouts.layout(class_src, class_export)?;
        let mut r = src.package.export_reader(src.data, entry)?;
        let properties = read_properties(src.package, &mut r, &layout)?;
        Ok(ObjectProperties { defaults, saved: Layer { package: src.package, properties }, native_offset: r.pos() })
    }

    fn defaults(&mut self, src: Source<'a>, export: usize) -> Result<Arc<[Arc<Layer<'a>>]>, Error> {
        let key = layout_key(src.package, export);
        if let Some(layers) = self.defaults.get(&key) {
            return Ok(Arc::clone(layers));
        }
        let layout = self.layouts.layout(src, export)?;
        let Some(defaults_offset) = layout.defaults_offset else {
            return Err(Error::WrongKind { export, expected: "class" });
        };
        let mut layers = match layout.super_field {
            0 => Vec::new(),
            index => {
                let (super_src, super_export) = reference(self.resolver, src, index)?;
                self.defaults(super_src, super_export)?.to_vec()
            }
        };
        let mut r = src.package.export_reader(src.data, &src.package.exports[export])?;
        r.seek(defaults_offset)?;
        layers.push(Arc::new(Layer { package: src.package, properties: read_properties(src.package, &mut r, &layout)? }));
        let layers: Arc<[Arc<Layer<'a>>]> = layers.into();
        self.defaults.insert(key, Arc::clone(&layers));
        Ok(layers)
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-script/object.rs"]
mod tests;
