use std::fmt::Write as _;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use p2_math::{Rotator, Vector};
use p2_package::flags::RF_NATIVE;
use p2_script::flags::FUNC_EVENT;
use p2_script::{ScriptObject, Source, StructLayout, Type, class_name, read_export};

use crate::interp::is_native_declaration;
use crate::memory::{self, Shape, StructKind};
use crate::{Class, ClassId, Error, LoaderRef, NameId, ObjectId, ObjectStore, PropertyName, Vm};

pub mod classes;
mod function_rows;
mod functions;
mod mirror;
mod rows;

use classes::CLASSES;
pub use function_rows::{EVENTS_NOT_SENT, EVENTS_SENT_BY_NAME, NOT_ROUTED, Why};
pub use functions::FUNCTIONS;
pub use mirror::{Mirror, NativeWords};
pub use rows::{NativeRead, ROWS};

pub(crate) static DRAWN: std::sync::LazyLock<Box<[Field<Untyped>]>> =
    std::sync::LazyLock::new(|| ROWS.iter().filter(|&&(_, read)| read == NativeRead::Drawn).map(|&(field, _)| field).collect());

pub(crate) static LIVE: std::sync::LazyLock<rustc_hash::FxHashSet<(u16, u16)>> = std::sync::LazyLock::new(|| {
    ROWS.iter().filter(|&&(_, read)| matches!(read, NativeRead::Drawn | NativeRead::Tick | NativeRead::Written)).map(|&(field, _)| field.id()).collect()
});

pub(crate) static LIVE_BY_CLASS: std::sync::LazyLock<Box<[Box<[Field<Untyped>]>]>> = std::sync::LazyLock::new(|| {
    let mut by_class = vec![Vec::new(); CLASSES.len()];
    for &(field, _) in ROWS.iter().filter(|&&(field, _)| LIVE.contains(&field.id())) {
        by_class[usize::from(field.class)].push(field);
    }
    by_class.into_iter().map(Vec::into_boxed_slice).collect()
});

pub const PACKAGES: [&str; 7] = ["Core", "Engine", "Fire", "FPSGame", "BaseFX", "IpDrv", "UWeb"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NativeLayout {
    #[default]
    Checked,
    Unchecked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Declared {
    pub name: &'static str,
    pub word: u32,
    pub heap: u32,
    pub dim: u32,
    pub ty: &'static str,
}

#[derive(Debug)]
pub struct NativeClass {
    pub package: &'static str,
    pub name: &'static str,
    pub properties: u32,
    pub fields: &'static [Declared],
}

#[derive(Debug)]
pub struct NativeFunction {
    pub package: &'static str,
    pub class: &'static str,
    pub name: &'static str,
    pub index: u16,
    pub flags: u32,
    pub params: u8,
}

const FUNCTION: &str = "Function";

pub struct Field<T> {
    class: u16,
    own: u16,
    word: u32,
    value: PhantomData<fn() -> T>,
}

impl<T> Clone for Field<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Field<T> {}

impl<T> std::fmt::Debug for Field<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.class().name, self.declared().name)
    }
}

impl<T> Field<T> {
    pub const fn new(class: u16, own: u16, word: u32) -> Self {
        Self { class, own, word, value: PhantomData }
    }

    pub const fn erase(self) -> Field<Untyped> {
        Field { class: self.class, own: self.own, word: self.word, value: PhantomData }
    }

    pub const fn id(self) -> (u16, u16) {
        (self.class, self.own)
    }

    pub fn class(self) -> &'static NativeClass {
        &CLASSES[self.class as usize]
    }

    pub fn declared(self) -> &'static Declared {
        &self.class().fields[self.own as usize]
    }

    fn checked_in(self, store: &ObjectStore, class: ClassId) -> bool {
        store.class(class).natives.contains(&self.class)
    }

    pub(crate) fn slot_among(self, natives: &[u16], properties: usize) -> Option<usize> {
        natives.contains(&self.class).then(|| properties - CLASSES[self.class as usize].properties as usize + self.own as usize)
    }
}

pub struct Str;
pub struct Array;
pub struct Struct;
pub struct Map;
pub struct Delegate;
pub struct Elements;
pub struct Untyped;

pub trait Typed {
    #[doc(hidden)]
    const WORD: Option<Shape> = None;
}

impl Typed for u8 {
    const WORD: Option<Shape> = Some(Shape::Byte);
}
impl Typed for i32 {
    const WORD: Option<Shape> = Some(Shape::Int);
}
impl Typed for bool {
    const WORD: Option<Shape> = Some(Shape::Bool);
}
impl Typed for f32 {
    const WORD: Option<Shape> = Some(Shape::Float);
}
impl Typed for Option<ObjectId> {
    const WORD: Option<Shape> = Some(Shape::Object);
}
impl Typed for NameId {
    const WORD: Option<Shape> = Some(Shape::Name);
}
impl Typed for Vector {}
impl Typed for Rotator {}
impl Typed for Str {}
impl Typed for Array {}
impl Typed for Struct {}
impl Typed for Map {}
impl Typed for Delegate {}
impl Typed for Elements {}
impl Typed for Untyped {}

impl<T: Typed> PropertyName for Field<T> {
    fn slot_in(self, store: &ObjectStore, class: ClassId) -> Option<usize> {
        let class_info = store.class(class);
        self.slot_among(&class_info.natives, class_info.layout.properties.len()).or_else(|| foreign_slot(class_info, self.id()))
    }

    fn is_resolved(self) -> bool {
        true
    }

    fn script_name(self) -> Option<&'static str> {
        Some(self.declared().name)
    }

    #[inline]
    fn word_in(self, store: &ObjectStore, class: ClassId) -> Option<(u32, Shape)> {
        match T::WORD {
            Some(shape) if self.checked_in(store, class) => Some((self.word, shape)),
            _ => self.field_in(store, class).filter(|f| f.dim == 1).map(|f| (f.word, f.shape)),
        }
    }
}

impl<T: Typed> PropertyName for (Field<T>, Field<T>) {
    fn slot_in(self, store: &ObjectStore, class: ClassId) -> Option<usize> {
        either(self, store, class).slot_in(store, class)
    }

    fn is_resolved(self) -> bool {
        true
    }

    fn script_name(self) -> Option<&'static str> {
        Some(self.0.declared().name)
    }

    #[inline]
    fn word_in(self, store: &ObjectStore, class: ClassId) -> Option<(u32, Shape)> {
        either(self, store, class).word_in(store, class)
    }
}

#[derive(Debug)]
pub(crate) struct ForeignSlots([AtomicU64; 4]);

impl Default for ForeignSlots {
    fn default() -> Self {
        Self([const { AtomicU64::new(u64::MAX) }; 4])
    }
}

fn foreign_slot(class: &Class, (native, own): (u16, u16)) -> Option<usize> {
    let entries = &class.foreign_slots.0;
    let first = usize::from(native ^ own) % entries.len();
    let mut entry = &entries[first];
    let key = (u32::from(native) << 16) | u32::from(own);
    for offset in 0..entries.len() {
        let candidate = &entries[(first + offset) % entries.len()];
        let cached = candidate.load(Ordering::Relaxed);
        if (cached >> 32) as u32 == key {
            let slot = cached as u32;
            return (slot != u32::MAX).then_some(slot as usize);
        }
        if cached == u64::MAX {
            entry = candidate;
            break;
        }
    }
    let field = CLASSES.get(usize::from(native))?.fields.get(usize::from(own))?;
    let slot = class.slot_named(field.name);
    entry.store((u64::from(key) << 32) | slot.map_or(u64::from(u32::MAX), |index| index as u64), Ordering::Relaxed);
    slot
}

fn either<T>((first, second): (Field<T>, Field<T>), store: &ObjectStore, class: ClassId) -> Field<T> {
    if !first.checked_in(store, class) && second.checked_in(store, class) { second } else { first }
}

pub trait FieldValue: Typed + Sized {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self;
    fn from_words(words: &[u32]) -> Self;
}

fn word(words: &[u32], at: usize) -> u32 {
    words.get(at).copied().unwrap_or(0)
}

impl FieldValue for u8 {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.read_or(object, field, 0u8)
    }
    fn from_words(words: &[u32]) -> Self {
        word(words, 0) as Self
    }
}
impl FieldValue for i32 {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.read_or(object, field, 0)
    }
    fn from_words(words: &[u32]) -> Self {
        word(words, 0) as Self
    }
}
impl FieldValue for bool {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.read_or(object, field, false)
    }
    fn from_words(words: &[u32]) -> Self {
        word(words, 0) != 0
    }
}
impl FieldValue for f32 {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.read_or(object, field, 0.0)
    }
    fn from_words(words: &[u32]) -> Self {
        Self::from_bits(word(words, 0))
    }
}
impl FieldValue for Option<ObjectId> {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.read_or(object, field, None)
    }
    fn from_words(words: &[u32]) -> Self {
        memory::object(word(words, 0))
    }
}
impl FieldValue for NameId {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.read_or(object, field, Self::NONE)
    }
    fn from_words(words: &[u32]) -> Self {
        Self(word(words, 0))
    }
}
impl FieldValue for Vector {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.vector(object, field)
    }
    fn from_words(words: &[u32]) -> Self {
        std::array::from_fn::<f32, 3, _>(|i| f32::from_bits(word(words, i))).into()
    }
}
impl FieldValue for Rotator {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.rotator_of(object, field)
    }
    fn from_words(words: &[u32]) -> Self {
        std::array::from_fn::<i32, 3, _>(|i| word(words, i) as i32).into()
    }
}

impl ObjectStore {
    pub fn read<T: FieldValue>(&self, object: ObjectId, field: Field<T>) -> T {
        T::read(self, object, field)
    }
}

const BOOL: &str = "bool";
const ELEMENTS: &str = "super::Elements";

pub fn type_text(ty: &Type) -> String {
    match ty {
        Type::Byte => "byte".into(),
        Type::Int => "int".into(),
        Type::Bool => BOOL.into(),
        Type::Float => "float".into(),
        Type::Object => "object".into(),
        Type::Class => "class".into(),
        Type::Name => "name".into(),
        Type::Str => "str".into(),
        Type::String => "string".into(),
        Type::Array(inner) => format!("array<{}>", type_text(inner)),
        Type::Struct(layout) => format!("struct {}", layout.name),
        Type::Map => "map".into(),
        Type::FixedArray(inner, count) => format!("{}[{count}]", type_text(inner)),
        Type::Delegate => "delegate".into(),
    }
}

fn rust_type(ty: &Type, dim: u32) -> &'static str {
    match ty {
        _ if dim > 1 => ELEMENTS,
        Type::Byte => "u8",
        Type::Int => "i32",
        Type::Bool => BOOL,
        Type::Float => "f32",
        Type::Object | Type::Class => "Option<crate::ObjectId>",
        Type::Name => "crate::NameId",
        Type::Str | Type::String => "super::Str",
        Type::Array(_) => "super::Array",
        Type::Struct(layout) => match StructKind::of(layout) {
            StructKind::Vector => "p2_math::Vector",
            StructKind::Rotator => "p2_math::Rotator",
            StructKind::Other => "super::Struct",
        },
        Type::Map => "super::Map",
        Type::FixedArray(..) => ELEMENTS,
        Type::Delegate => "super::Delegate",
    }
}

fn caseless(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes().map(|c| c.to_ascii_lowercase()).cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

pub fn own_count(layout: &StructLayout, super_layout: Option<&StructLayout>) -> usize {
    layout.properties.len() - super_layout.map_or(0, |s| s.properties.len())
}

pub(crate) fn link(
    store: &ObjectStore,
    (package, name, flags): (&str, &str, u32),
    super_class: Option<ClassId>,
    (layout, fields, words): (&StructLayout, &[memory::Field], u32),
    check: NativeLayout,
) -> Result<(Arc<[u16]>, u32), Error> {
    let (inherited, inherited_words) = super_class.map_or((&[][..], 0), |s| (&store.class(s).natives[..], store.class(s).native_words));
    let found = CLASSES.binary_search_by(|c| caseless(c.package, package).then_with(|| caseless(c.name, name)));
    let (Ok(index), true, NativeLayout::Checked) = (found, flags & RF_NATIVE != 0, check) else {
        return Ok((inherited.into(), inherited_words));
    };
    let header = &CLASSES[index];
    let super_layout = super_class.map(|s| &*store.class(s).layout);
    let own = own_count(layout, super_layout);
    let mismatch = |what: String| Error::NativeLayout(format!("{package}.{name}: {what}; regenerate the header with p2-dump --gen-native"));
    if header.properties as usize != layout.properties.len() || header.fields.len() != own {
        return Err(mismatch(format!("{} properties, {own} its own; the header has {} and {}", layout.properties.len(), header.properties, header.fields.len())));
    }
    for (i, declared) in header.fields.iter().enumerate() {
        let (property, field) = (&layout.properties[i], &fields[i]);
        let ty = type_text(&property.ty);
        let live = (&*property.name, field.word, field.heap, field.dim, ty.as_str());
        if live != (declared.name, declared.word, declared.heap, declared.dim, declared.ty) {
            return Err(mismatch(format!("field {i} is {live:?}, the header has {declared:?}")));
        }
    }
    Ok((inherited.iter().copied().chain([index as u16]).collect(), words))
}

const KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let",
    "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static", "struct", "trait", "true", "type", "unsafe",
    "use", "where", "while", "async", "await", "dyn", "abstract", "become", "box", "do", "final", "macro", "override",
    "priv", "typeof", "unsized", "virtual", "yield", "try", "gen",
];

fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name) { format!("r#{name}") } else { name.to_owned() }
}

impl<L: LoaderRef> Vm<L> {
    pub fn native_classes(&mut self) -> Result<Vec<(&'static str, ClassId)>, Error> {
        let mut found = Vec::new();
        for package in PACKAGES {
            let id = self.loader.loaded_id(package).ok_or_else(|| Error::PackageNotLoaded(package.to_owned()))?;
            let pkg = &self.loader.package(id).package;
            let names: Vec<String> = pkg
                .exports
                .iter()
                .filter(|e| e.class_index == 0 && e.object_flags & RF_NATIVE != 0)
                .map(|e| pkg.name(e.object_name).to_owned())
                .collect();
            for name in names {
                found.push((package, self.find_class(package, &name)?));
            }
        }
        let name_of = |class: ClassId| self.store.name(self.store.class(class).name);
        found.sort_by(|&(a, x), &(b, y)| caseless(a, b).then_with(|| caseless(name_of(x), name_of(y))));
        Ok(found)
    }

    pub fn native_header(&mut self) -> Result<String, Error> {
        let found = self.native_classes()?;
        let mut consts = String::new();
        let mut table = String::new();
        for (index, &(package, id)) in found.iter().enumerate() {
            let class = self.store.class(id);
            let name = self.store.name(class.name);
            let own = own_count(&class.layout, class.super_class.map(|s| &*self.store.class(s).layout));
            let fields = &self.store.memory.get(class.mem).fields;
            let _ = writeln!(table, "    NativeClass {{ package: {package:?}, name: {name:?}, properties: {}, fields: &[", class.layout.properties.len());
            if own > 0 {
                let _ = writeln!(consts, "\npub struct {0};\n\nimpl {0} {{", ident(name));
            }
            for (i, (property, field)) in class.layout.properties[..own].iter().zip(fields).enumerate() {
                let ty = rust_type(&property.ty, field.dim);
                let _ = writeln!(consts, "    pub const {}: super::Field<{ty}> = super::Field::new({index}, {i}, {});", ident(&property.name), field.word);
                let _ = writeln!(
                    table,
                    "        Declared {{ name: {:?}, word: {}, heap: {}, dim: {}, ty: {:?} }},",
                    &*property.name,
                    field.word,
                    field.heap,
                    field.dim,
                    type_text(&property.ty)
                );
            }
            let _ = writeln!(table, "    ] }},");
            if own > 0 {
                consts.push_str("}\n");
            }
        }
        Ok(format!(
            "// Generated by `p2-dump --gen-native` from the retail packages: class and field names and our word layout only.\n\
             // Do not edit; regenerate.\n\
             #![allow(non_camel_case_types, non_upper_case_globals, reason = \"named as the scripts declare them\")]\n\
             use super::{{Declared, NativeClass}};\n\
             {consts}\n\
             pub const CLASSES: &[NativeClass] = &[\n{table}];\n"
        ))
    }

    pub fn native_functions_header(&mut self) -> Result<String, Error> {
        let mut found = Vec::new();
        for package in PACKAGES {
            let id = self.loader.loaded_id(package).ok_or_else(|| Error::PackageNotLoaded(package.to_owned()))?;
            let loaded = self.loader.package(id);
            let pkg = &loaded.package;
            for (export, entry) in pkg.exports.iter().enumerate() {
                let outer = usize::try_from(entry.package_index).ok().and_then(|i| i.checked_sub(1)).and_then(|i| pkg.exports.get(i));
                let Some(outer) = outer.filter(|o| o.class_index == 0) else { continue };
                if class_name(pkg, entry) != FUNCTION {
                    continue;
                }
                let Some(ScriptObject::Function(function)) = read_export(pkg, &loaded.data, export)? else { continue };
                let event = function.flags & FUNC_EVENT != 0 && outer.object_flags & RF_NATIVE != 0;
                if !event && !is_native_declaration(function.native, function.flags) {
                    continue;
                }
                let layout = self.layouts.layout(Source { package: pkg, data: &loaded.data }, export)?;
                let params = crate::interp::function_slots(&layout).0.len();
                let (class, name) = (pkg.name(outer.object_name).to_owned(), pkg.name(entry.object_name).to_owned());
                found.push((package, class, name, function.native, function.flags, u8::try_from(params).unwrap_or(u8::MAX)));
            }
        }
        found.sort_by(|a, b| caseless(a.0, b.0).then_with(|| caseless(&a.1, &b.1)).then_with(|| caseless(&a.2, &b.2)));
        let mut table = String::new();
        for (package, class, name, index, flags, params) in found {
            let _ = writeln!(
                table,
                "    NativeFunction {{ package: {package:?}, class: {class:?}, name: {name:?}, index: {index}, flags: {flags:#x}, params: {params} }},"
            );
        }
        Ok(format!(
            "// Generated by `p2-dump --gen-native-functions` from the retail packages; do not edit, regenerate.\n\
             use super::NativeFunction;\n\
             \n\
             pub const FUNCTIONS: &[NativeFunction] = &[\n{table}];\n"
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use p2_test_package::{PackageBuilder, PropertyType};

    use crate::{PropertyName, Vm, classes};

    #[test]
    fn a_header_field_in_a_class_without_its_native_class_takes_the_by_name_slot() {
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Thing", None);
        package.int_property(class, "Count", 0);
        package.property(class, "bdeleteme", PropertyType::Bool, 0);
        package.property(class, "Tag", PropertyType::Name, 0);
        let dir = package.write_to_temp("foreign-native-slots").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Thing").unwrap();
        let deleted = classes::Actor::bDeleteMe;
        let timer = classes::Actor::LatentFloat;
        let cached = || vm.store.class(class).foreign_slots.0.each_ref().map(|slot| slot.load(super::Ordering::Relaxed));
        assert!(deleted.slot_in(&vm.store, class).is_some());
        assert_eq!(timer.slot_in(&vm.store, class), None);
        let warm = cached();
        assert!(deleted.slot_in(&vm.store, class).is_some());
        assert_eq!(cached(), warm);

        for (native, header) in super::CLASSES.iter().enumerate() {
            for (own, declared) in header.fields.iter().enumerate() {
                let field = super::Field::<super::Untyped>::new(native as u16, own as u16, declared.word);
                let expected = vm.store.property_index(class, declared.name);
                for _ in 0..2 {
                    assert_eq!(field.slot_in(&vm.store, class), expected, "{}.{}", header.name, declared.name);
                }
            }
        }
        assert!(classes::Actor::bDeleteMe.slot_in(&vm.store, class).is_some());
        assert!(classes::Actor::Location.slot_in(&vm.store, class).is_none());
    }
}
