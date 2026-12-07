use std::fmt::Write as _;
use std::marker::PhantomData;
use std::sync::Arc;

use p2_math::{Rotator, Vector};
use p2_package::flags::RF_NATIVE;
use p2_script::{StructLayout, Type};

use crate::memory::{self, Shape, StructKind};
use crate::{ClassId, Error, LoaderRef, NameId, ObjectId, ObjectStore, PropertyName, Vm};

pub mod classes;
mod mirror;
mod retail;
mod rows;

use classes::CLASSES;
pub use mirror::{Mirror, NativeWords};
pub use rows::{NativeRead, ROWS};

/// The names of the fields the host re-reads whenever a script writes them.
pub(crate) static DRAWN: std::sync::LazyLock<Box<[&'static str]>> =
    std::sync::LazyLock::new(|| ROWS.iter().filter(|&&(_, read)| read == NativeRead::Drawn).map(|&(field, _)| field.declared().name).collect());

/// The retail packages whose classes the game's DLLs implement.
pub const PACKAGES: [&str; 7] = ["Core", "Engine", "Fire", "FPSGame", "BaseFX", "IpDrv", "UWeb"];

/// Whether a class load compares the native packages with the generated header.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NativeLayout {
    #[default]
    Checked,
    /// Only while the header itself is generated, from packages it may not match yet.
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
    /// Every property of the class, inherited ones included.
    pub properties: u32,
    /// The properties the class declares itself, in the order of its layout.
    pub fields: &'static [Declared],
}

/// A property declared by a native class, at the word every subclass keeps it in.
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

    /// The declaring class's place in the header and the field's among the class's own.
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
}

pub struct Str;
pub struct Array;
pub struct Struct;
pub struct Map;
pub struct Delegate;
/// A property of more than one element (`var float X[4]`).
pub struct Elements;
/// Any field, as the row table holds them.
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
        if self.checked_in(store, class) {
            let declaring = CLASSES[self.class as usize].properties as usize;
            return Some(store.class(class).layout.properties.len() - declaring + self.own as usize);
        }
        store.property_index(class, self.declared().name)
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

pub trait FieldValue: Typed + Sized {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self;
    /// The value from its words; missing words read as zero.
    fn from_words(words: &[u32]) -> Self;
}

fn word(words: &[u32], at: usize) -> u32 {
    words.get(at).copied().unwrap_or(0)
}

impl FieldValue for u8 {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.byte_of(object, field)
    }
    fn from_words(words: &[u32]) -> Self {
        word(words, 0) as Self
    }
}
impl FieldValue for i32 {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.int_of(object, field)
    }
    fn from_words(words: &[u32]) -> Self {
        word(words, 0) as Self
    }
}
impl FieldValue for bool {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.flag_of(object, field)
    }
    fn from_words(words: &[u32]) -> Self {
        word(words, 0) != 0
    }
}
impl FieldValue for f32 {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.float_of(object, field)
    }
    fn from_words(words: &[u32]) -> Self {
        Self::from_bits(word(words, 0))
    }
}
impl FieldValue for Option<ObjectId> {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.object_of(object, field)
    }
    fn from_words(words: &[u32]) -> Self {
        memory::object(word(words, 0))
    }
}
impl FieldValue for NameId {
    fn read(store: &ObjectStore, object: ObjectId, field: Field<Self>) -> Self {
        store.name_of(object, field)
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

/// The script's name and the Rust type's are the same word.
const BOOL: &str = "bool";
const ELEMENTS: &str = "super::Elements";

fn type_text(ty: &Type) -> String {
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

fn own_count(layout: &StructLayout, super_layout: Option<&StructLayout>) -> usize {
    layout.properties.len() - super_layout.map_or(0, |s| s.properties.len())
}

/// Whose fields a class keeps at the header's words: the native classes it derives from, itself included when the
/// package marks it native and the header knows it, and the words they lay out. A field that differs from the header
/// is an error.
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
    /// Every class the native packages mark native, in the header's order.
    fn native_classes(&mut self) -> Result<Vec<(&'static str, ClassId)>, Error> {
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

    /// The source of `native/classes.rs`, with the fields each native class declares.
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
}
