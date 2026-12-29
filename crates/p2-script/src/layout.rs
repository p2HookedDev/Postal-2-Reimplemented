use std::ops::Deref;
use std::sync::Arc;

use p2_package::{Caseless, Loader, Package, TagKind, Text, import_path};
use rustc_hash::{FxBuildHasher, FxHashMap};

use crate::flags::{CPF_NATIVE, CPF_TRANSIENT, CPF_TRAVEL};
use crate::{Error, PropertyKind, ScriptObject, read_child, read_export};

const MAX_DEPTH: usize = 64;

const BINARY_STRUCTS: [&str; 3] = ["Vector", "Rotator", "Color"];

#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub package: &'a Package,
    pub data: &'a [u8],
}

pub trait Resolve {
    fn resolve_import(&self, from: &Package, import: usize) -> Option<(Source<'_>, usize)>;
}

impl Resolve for Loader {
    fn resolve_import(&self, from: &Package, import: usize) -> Option<(Source<'_>, usize)> {
        let (id, export) = match self.id_of(from) {
            Some(id) => self.loaded_export(id, -(import as i32) - 1)?,
            None => self.loaded_export_by_path_of_class(&import_path(from, import), from.name(from.imports.get(import)?.class_name))?,
        };
        let loaded = self.package(id);
        Some((Source { package: &loaded.package, data: &loaded.data }, export))
    }
}

#[derive(Debug)]
pub struct StructLayout {
    pub name: String,
    pub properties: Vec<FieldLayout>,
    pub super_field: i32,
    pub defaults_offset: Option<usize>,
    pub(crate) binary: bool,
    first_by_name: FxHashMap<Caseless, u32>,
    enum_names: FxHashMap<u32, Arc<[String]>>,
    object_classes: FxHashMap<u32, ObjectClass>,
}

#[derive(Debug, Clone)]
pub struct ObjectClass {
    pub class: Arc<str>,
    pub meta_class: Option<Arc<str>>,
    pub travel_actor: bool,
}

#[derive(Debug, Clone)]
pub struct FieldLayout {
    pub name: Arc<str>,
    pub array_dim: u32,
    pub flags: u32,
    pub ty: Type,
}

#[derive(Debug, Clone)]
pub enum Type {
    Byte,
    Int,
    Bool,
    Float,
    Object,
    Class,
    Name,
    Str,
    String,
    Array(Box<Self>),
    Struct(Arc<StructLayout>),
    Map,
    FixedArray(Box<Self>, u32),
    Delegate,
}

impl Type {
    /// `None` for delegates, whose tag id depends on a runtime name index (unverified).
    pub fn id(&self) -> Option<TagKind> {
        Some(match self {
            Self::Byte => TagKind::Byte,
            Self::Int => TagKind::Int,
            Self::Bool => TagKind::Bool,
            Self::Float => TagKind::Float,
            Self::Object | Self::Class => TagKind::Object,
            Self::Name => TagKind::Name,
            Self::String => TagKind::String,
            Self::Array(_) => TagKind::Array,
            Self::Struct(_) => TagKind::Struct,
            Self::Str => TagKind::Str,
            Self::Map => TagKind::Map,
            Self::FixedArray(..) => TagKind::FixedArray,
            Self::Delegate => return None,
        })
    }
}

impl FieldLayout {
    pub fn is_serialized(&self) -> bool {
        self.flags & (CPF_NATIVE | CPF_TRANSIENT) == 0
    }
}

impl StructLayout {
    pub fn new(name: String, properties: Vec<FieldLayout>, super_field: i32, defaults_offset: Option<usize>) -> Self {
        let mut first_by_name = FxHashMap::with_capacity_and_hasher(properties.len(), FxBuildHasher);
        for (index, property) in properties.iter().enumerate() {
            first_by_name.entry(Caseless(Box::from(&*property.name))).or_insert(index as u32);
        }
        let binary = BINARY_STRUCTS.iter().any(|s| s.eq_ignore_ascii_case(&name));
        Self { name, properties, super_field, defaults_offset, binary, first_by_name, enum_names: FxHashMap::default(), object_classes: FxHashMap::default() }
    }

    pub fn enum_names(&self, index: usize) -> Option<&[String]> {
        self.enum_names.get(&u32::try_from(index).ok()?).map(|names| &**names)
    }

    pub fn object_class(&self, index: usize) -> Option<&ObjectClass> {
        self.object_classes.get(&u32::try_from(index).ok()?)
    }

    pub fn find(&self, name: &str) -> Option<&FieldLayout> {
        self.first_by_name.get(&name as &dyn Text).map(|&index| &self.properties[index as usize])
    }
}

#[derive(Default, Clone)]
pub struct LayoutCache(Arc<FxHashMap<(usize, usize), Arc<StructLayout>>>);

pub(crate) fn layout_key(package: &Package, export: usize) -> (usize, usize) {
    (std::ptr::from_ref(package) as usize, export)
}

pub struct Layouts<D> {
    resolver: D,
    pub(crate) cache: LayoutCache,
    depth: usize,
}

impl<D> Layouts<D>
where
    D: Deref + Clone,
    D::Target: Resolve,
{
    pub fn new(resolver: D) -> Self {
        Self::with_cache(resolver, LayoutCache::default())
    }

    pub fn with_cache(resolver: D, cache: LayoutCache) -> Self {
        Self { resolver, cache, depth: 0 }
    }

    pub fn layout(&mut self, src: Source<'_>, export: usize) -> Result<Arc<StructLayout>, Error> {
        let resolver = self.resolver.clone();
        self.layout_in(&*resolver, src, export)
    }

    pub fn class_layout(&mut self, src: Source<'_>, export: usize) -> Result<Arc<StructLayout>, Error> {
        let resolver = self.resolver.clone();
        let index = src.package.exports.get(export).map_or(0, |e| e.class_index);
        let (class_src, class_export) = reference(&*resolver, src, index)?;
        self.layout_in(&*resolver, class_src, class_export)
    }

    fn layout_in<'s>(&mut self, resolver: &'s D::Target, src: Source<'s>, export: usize) -> Result<Arc<StructLayout>, Error> {
        let key = layout_key(src.package, export);
        if let Some(layout) = self.cache.0.get(&key) {
            return Ok(Arc::clone(layout));
        }
        self.enter(src, export)?;
        let layout = self.build(resolver, src, export);
        self.depth -= 1;
        let layout = Arc::new(layout?);
        Arc::make_mut(&mut self.cache.0).insert(key, Arc::clone(&layout));
        Ok(layout)
    }

    fn enter(&mut self, src: Source<'_>, export: usize) -> Result<(), Error> {
        if self.depth >= MAX_DEPTH {
            let offset = src.package.exports.get(export).map_or(0, |e| e.serial_offset);
            return Err(Error::TooDeep { limit: MAX_DEPTH, offset });
        }
        self.depth += 1;
        Ok(())
    }

    fn build<'s>(&mut self, resolver: &'s D::Target, src: Source<'s>, export: usize) -> Result<StructLayout, Error> {
        let object = read_export(src.package, src.data, export)?;
        let Some(base) = object.as_ref().and_then(ScriptObject::as_struct) else {
            return Err(Error::WrongKind { export, expected: "struct" });
        };
        let name = src.package.name(src.package.exports[export].object_name).to_owned();
        let defaults_offset = match &object {
            Some(ScriptObject::Class(class)) => Some(class.defaults_offset),
            _ => None,
        };
        let mut properties = Vec::new();
        let (mut enum_names, mut object_classes) = (FxHashMap::default(), FxHashMap::default());
        let mut child = base.children;
        let max_steps = src.package.exports.len() + src.package.imports.len();
        let mut steps = 0;
        while child != 0 {
            if steps >= max_steps {
                let offset = src.package.exports[export].serial_offset;
                return Err(p2_package::Error::Invalid { what: "children chain", offset }.into());
            }
            steps += 1;
            let (child_src, child_export) = reference(resolver, src, child)?;
            let (next, property) = read_child(child_src.package, child_src.data, child_export)?;
            if let Some(property) = property {
                let index = properties.len() as u32;
                let (kind_src, kind) = match property.kind {
                    PropertyKind::Array { inner } => inner_kind(resolver, child_src, inner).unwrap_or((child_src, property.kind)),
                    kind => (child_src, kind),
                };
                match kind {
                    PropertyKind::Byte { enum_ } => enum_names.extend(read_enum_names(resolver, kind_src, enum_).map(|names| (index, names))),
                    PropertyKind::Object { class } => {
                        if let Some(mut declared) = object_class(kind_src.package, class, None) {
                            declared.travel_actor = property.flags & CPF_TRAVEL != 0 && matches!(property.kind, PropertyKind::Object { .. })
                                && derives_from(resolver, kind_src, class, "Actor");
                            object_classes.insert(index, declared);
                        }
                    }
                    PropertyKind::Class { class, meta_class } => {
                        object_classes.extend(object_class(kind_src.package, class, Some(meta_class)).map(|class| (index, class)));
                    }
                    _ => {}
                }
                properties.push(FieldLayout {
                    name: Arc::from(child_src.package.name(child_src.package.exports[child_export].object_name)),
                    array_dim: u32::try_from(property.array_dim).unwrap_or(0),
                    flags: property.flags,
                    ty: self.ty(resolver, child_src, property.kind)?,
                });
            }
            child = next;
        }
        // A function's super field points to the function it overrides, which has its own call frame.
        let parent = match &object {
            Some(ScriptObject::Function(_)) => None,
            _ => match reference(resolver, src, base.field.super_field) {
                Ok((super_src, super_export)) => Some(self.layout_in(resolver, super_src, super_export)?),
                // A class may extend one that only native code declares; it then inherits no script properties.
                Err(Error::Unresolved { .. }) if defaults_offset.is_some() || base.field.super_field == 0 => None,
                Err(error) => return Err(error),
            },
        };
        if let Some(parent) = parent {
            let offset = properties.len() as u32;
            enum_names.extend(parent.enum_names.iter().map(|(&index, names)| (index + offset, Arc::clone(names))));
            object_classes.extend(parent.object_classes.iter().map(|(&index, class)| (index + offset, class.clone())));
            properties.extend(parent.properties.iter().cloned());
        }
        let mut layout = StructLayout::new(name, properties, base.field.super_field, defaults_offset);
        layout.enum_names = enum_names;
        layout.object_classes = object_classes;
        Ok(layout)
    }

    fn ty<'s>(&mut self, resolver: &'s D::Target, src: Source<'s>, kind: PropertyKind) -> Result<Type, Error> {
        Ok(match kind {
            PropertyKind::Byte { .. } => Type::Byte,
            PropertyKind::Int => Type::Int,
            PropertyKind::Bool => Type::Bool,
            PropertyKind::Float => Type::Float,
            PropertyKind::Object { .. } => Type::Object,
            PropertyKind::Class { .. } => Type::Class,
            PropertyKind::Name => Type::Name,
            PropertyKind::Str => Type::Str,
            PropertyKind::String => Type::String,
            PropertyKind::Array { inner } => Type::Array(Box::new(self.inner_ty(resolver, src, inner)?)),
            PropertyKind::Struct { struct_ } => {
                let (struct_src, struct_export) = reference(resolver, src, struct_)?;
                Type::Struct(self.layout_in(resolver, struct_src, struct_export)?)
            }
            PropertyKind::Map { .. } => Type::Map,
            PropertyKind::FixedArray { inner, count } => {
                Type::FixedArray(Box::new(self.inner_ty(resolver, src, inner)?), u32::try_from(count).unwrap_or(0))
            }
            PropertyKind::Delegate { .. } => Type::Delegate,
        })
    }

    fn inner_ty<'s>(&mut self, resolver: &'s D::Target, src: Source<'s>, inner: i32) -> Result<Type, Error> {
        let (inner_src, inner_export) = reference(resolver, src, inner)?;
        let Some(ScriptObject::Property(property)) = read_export(inner_src.package, inner_src.data, inner_export)? else {
            return Err(Error::WrongKind { export: inner_export, expected: "property" });
        };
        self.enter(inner_src, inner_export)?;
        let ty = self.ty(resolver, inner_src, property.kind);
        self.depth -= 1;
        ty
    }

}

fn inner_kind<'s, R: Resolve + ?Sized>(resolver: &'s R, src: Source<'s>, inner: i32) -> Option<(Source<'s>, PropertyKind)> {
    let (src, export) = reference(resolver, src, inner).ok()?;
    let Some(ScriptObject::Property(property)) = read_export(src.package, src.data, export).ok()? else { return None };
    Some((src, property.kind))
}

fn derives_from<'s, R: Resolve + ?Sized>(resolver: &'s R, mut src: Source<'s>, mut class: i32, base: &str) -> bool {
    for _ in 0..MAX_DEPTH {
        if src.package.object_name(class).is_some_and(|name| name.eq_ignore_ascii_case(base)) {
            return true;
        }
        let Ok((parent, export)) = reference(resolver, src, class) else { break };
        let Some(entry) = parent.package.exports.get(export) else { break };
        src = parent;
        class = entry.super_index;
    }
    false
}

fn object_class(package: &Package, class: i32, meta_class: Option<i32>) -> Option<ObjectClass> {
    let meta_class = meta_class.and_then(|meta_class| package.object_name(meta_class)).map(Arc::from);
    Some(ObjectClass { class: Arc::from(package.object_name(class)?), meta_class, travel_actor: false })
}

fn read_enum_names<R: Resolve + ?Sized>(resolver: &R, src: Source<'_>, index: i32) -> Option<Arc<[String]>> {
    if index == 0 {
        return None;
    }
    let (src, export) = reference(resolver, src, index).ok()?;
    let ScriptObject::Enum(enumeration) = read_export(src.package, src.data, export).ok()?? else { return None };
    Some(enumeration.names.iter().map(|&name| src.package.name(name).to_owned()).collect())
}

pub(crate) fn reference<'s, R: Resolve + ?Sized>(resolver: &'s R, src: Source<'s>, index: i32) -> Result<(Source<'s>, usize), Error> {
    match index {
        1.. => Ok((src, index as usize - 1)),
        0 => Err(Error::Unresolved { index }),
        _ => resolver.resolve_import(src.package, index.unsigned_abs() as usize - 1).ok_or(Error::Unresolved { index }),
    }
}
