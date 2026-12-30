//! An export reference is `index + 1`, an import `-index - 1`, 0 none.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use p2_package::{NAME_CLASS, NAME_CORE, NAME_NONE, NAME_PACKAGE, PACKAGE_TAG, TagKind, TagSize};
use p2_package::flags::RF_PUBLIC;
use p2_script::property_class_name;
use p2_script::token::Token;
pub use p2_script::token;

mod test_dir;
pub use test_dir::TestDir;

const VERSION: u16 = 118;
const LICENSEE: u16 = 2;
const SUMMARY_SIZE: usize = 64;
const NONE: i32 = 0;
const NO_LABEL: i32 = 0xffff;
const TAG_HAS_INDEX: u8 = 0x80;
const TAG_LONG_INDEX: u8 = 0x80;

#[derive(Default)]
pub struct Script {
    bytes: Vec<u8>,
    size: u32,
    label_table: u16,
}

impl Script {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn token(self, token: Token) -> Self {
        self.byte(token as u8)
    }

    pub fn native(self, index: u16) -> Self {
        let [high, low] = index.to_be_bytes();
        assert!(high < token::FIRST_NATIVE - token::EXTENDED_NATIVE);
        if high == 0 && low >= token::FIRST_NATIVE { self.byte(low) } else { self.byte(token::EXTENDED_NATIVE + high).byte(low) }
    }

    pub fn ascii(self, text: &str) -> Self {
        assert!(text.is_ascii() && !text.contains('\0'));
        text.bytes().fold(self.token(Token::StringConst), Self::byte).byte(0)
    }

    pub fn set_instance_int(self, field: i32, value: i32) -> Self {
        self.token(Token::Let).token(Token::InstanceVariable).object(field).token(Token::IntConst).int(value)
    }

    pub fn sleep(self, seconds: f32) -> Self {
        self.native(256).token(Token::FloatConst).int(seconds.to_bits() as i32).token(Token::EndFunctionParms)
    }

    pub fn return_void(self) -> Self {
        self.token(Token::Return).token(Token::Nothing)
    }

    pub fn byte(mut self, value: u8) -> Self {
        self.bytes.push(value);
        self.size += 1;
        self
    }

    pub fn int(mut self, value: i32) -> Self {
        self.bytes.extend(value.to_le_bytes());
        self.size += 4;
        self
    }

    pub fn word(mut self, value: u16) -> Self {
        self.bytes.extend(value.to_le_bytes());
        self.size += 2;
        self
    }

    pub fn object(mut self, reference: i32) -> Self {
        compact(&mut self.bytes, reference);
        self.size += 4;
        self
    }

    pub fn context_field(self, receiver: i32, field: i32, width: u8) -> Self {
        self.token(Token::Context).token(Token::InstanceVariable).object(receiver)
            .word(5).byte(width).token(Token::InstanceVariable).object(field)
    }

    pub fn offset(&self) -> u32 {
        self.size
    }

    pub fn label_table(mut self, labels: &[(usize, u32)]) -> Self {
        self.label_table = self.size as u16;
        self.bytes.push(Token::LabelTable as u8);
        self.size += 1;
        for &(name, offset) in labels {
            compact(&mut self.bytes, name as i32);
            self.bytes.extend(offset.to_le_bytes());
            self.size += 8;
        }
        compact(&mut self.bytes, NONE);
        self.bytes.extend(NO_LABEL.to_le_bytes());
        self.size += 8;
        self
    }
}

#[derive(Clone, Copy)]
pub enum PropertyType {
    Int,
    Float,
    Byte,
    Bool,
    Name,
    Str,
    Object,
    Class,
    ObjectOf(i32),
    Enum(i32),
    Struct(i32),
}

pub enum DefaultValue {
    Str(String),
    Int(i32),
    Float(f32),
    Byte(u8),
    Bool(bool),
    Name(usize),
    Object(i32),
    Vector([f32; 3]),
    Rotator([i32; 3]),
    /// Red, green, blue, alpha. The struct declares its members as B, G, R, A.
    Color([u8; 4]),
    /// Tagged members. Readers expect untagged bytes for `Vector`, `Rotator` and `Color`, so those need their own variants.
    Struct { name: &'static str, fields: Vec<(&'static str, Self)> },
}

enum Kind {
    Class { flags: u32, config: i32 },
    Function { flags: u32, native: u16 },
    State { flags: u32 },
    Struct,
    Property { flags: u32, references: [Option<i32>; 2], dim: i32 },
    Enum { names: Vec<usize> },
    Object { native: Vec<u8> },
    Texture { mips: Vec<([u32; 2], Vec<u8>)> },
    Palette { colors: Vec<[u8; 4]> },
    StaticMesh { corners: [[f32; 3]; 3] },
    StaticMeshInstance { colors: Vec<[u8; 4]> },
}

struct Declared {
    class: i32,
    super_field: i32,
    outer: i32,
    name: usize,
    children: Vec<i32>,
    script: Script,
    defaults: Vec<(usize, Vec<u8>)>,
    probe_mask: u64,
    ignored: u64,
    object_flags: u32,
    kind: Kind,
}

struct Import {
    class_package: usize,
    class_name: usize,
    outer: i32,
    name: usize,
}

pub struct PackageBuilder {
    file_name: String,
    names: Vec<String>,
    imports: Vec<Import>,
    exports: Vec<Declared>,
}

impl PackageBuilder {
    pub fn new(name: &str) -> Self {
        let mut package = Self { file_name: name.to_owned(), names: vec![NAME_NONE.to_owned()], imports: Vec::new(), exports: Vec::new() };
        let core = package.name(NAME_CORE);
        let class_name = package.name(NAME_PACKAGE);
        package.imports.push(Import { class_package: core, class_name, outer: 0, name: core });
        package
    }

    pub fn name(&mut self, text: &str) -> usize {
        if let Some(index) = self.names.iter().position(|name| name.eq_ignore_ascii_case(text)) {
            return index;
        }
        self.names.push(text.to_owned());
        self.names.len() - 1
    }

    pub fn class(&mut self, name: &str, parent: Option<i32>) -> i32 {
        self.declare(0, parent.unwrap_or(0), 0, name, Kind::Class { flags: 0, config: NONE })
    }

    pub fn set_outer(&mut self, export: i32, outer: i32) {
        self.exports[export as usize - 1].outer = outer;
    }

    pub fn object_flags(&mut self, export: i32, flags: u32) {
        self.exports[export as usize - 1].object_flags |= flags;
    }

    pub fn private(&mut self, export: i32) {
        self.exports[export as usize - 1].object_flags &= !RF_PUBLIC;
    }

    pub fn class_flags(&mut self, class: i32, flags: u32) {
        if let Kind::Class { flags: own, .. } = &mut self.exports[class as usize - 1].kind {
            *own = flags;
        }
    }

    pub fn class_config(&mut self, class: i32, name: &str) {
        let name = self.name(name) as i32;
        if let Kind::Class { config, .. } = &mut self.exports[class as usize - 1].kind {
            *config = name;
        }
    }

    pub fn int_property(&mut self, owner: i32, name: &str, flags: u32) -> i32 {
        self.property(owner, name, PropertyType::Int, flags)
    }

    pub fn delegate_property(&mut self, owner: i32, name: &str, signature: i32) -> i32 {
        let class = self.core_class(property_class_name(None));
        self.declare(class, 0, owner, name, Kind::Property { flags: 0, references: [Some(signature), None], dim: 1 })
    }

    pub fn property(&mut self, owner: i32, name: &str, ty: PropertyType, flags: u32) -> i32 {
        let (kind, reference) = match ty {
            PropertyType::Int => (TagKind::Int, None),
            PropertyType::Float => (TagKind::Float, None),
            PropertyType::Byte => (TagKind::Byte, Some(NONE)),
            PropertyType::Bool => (TagKind::Bool, None),
            PropertyType::Name => (TagKind::Name, None),
            PropertyType::Str => (TagKind::Str, None),
            PropertyType::Object => (TagKind::Object, Some(NONE)),
            PropertyType::Class => (TagKind::Class, Some(NONE)),
            PropertyType::ObjectOf(class) => (TagKind::Object, Some(class)),
            PropertyType::Enum(enumeration) => (TagKind::Byte, Some(enumeration)),
            PropertyType::Struct(reference) => (TagKind::Struct, Some(reference)),
        };
        let class = self.core_class(property_class_name(Some(kind)));
        let meta_class = (kind == TagKind::Class).then_some(NONE);
        self.declare(class, 0, owner, name, Kind::Property { flags, references: [reference, meta_class], dim: 1 })
    }

    pub fn property_flags(&mut self, property: i32, flags: u32) {
        if let Kind::Property { flags: declared, .. } = &mut self.exports[property as usize - 1].kind {
            *declared = flags;
        }
    }

    pub fn array_dim(&mut self, property: i32, dim: i32) {
        if let Kind::Property { dim: declared, .. } = &mut self.exports[property as usize - 1].kind {
            *declared = dim;
        }
    }

    pub fn enumeration(&mut self, name: &str, values: &[&str]) -> i32 {
        let class = self.core_class("Enum");
        let names = values.iter().map(|value| self.name(value)).collect();
        self.declare(class, 0, 0, name, Kind::Enum { names })
    }

    pub fn import(&mut self, package: &str, (class_package, class_name): (&str, &str), name: &str) -> i32 {
        let (core, package_class) = (self.name(NAME_CORE), self.name(NAME_PACKAGE));
        let package = self.name(package);
        self.imports.push(Import { class_package: core, class_name: package_class, outer: 0, name: package });
        let outer = -(self.imports.len() as i32);
        let (class_package, class_name, name) = (self.name(class_package), self.name(class_name), self.name(name));
        self.imports.push(Import { class_package, class_name, outer, name });
        -(self.imports.len() as i32)
    }

    pub fn object(&mut self, class: i32, name: &str) -> i32 {
        self.declare(class, 0, 0, name, Kind::Object { native: Vec::new() })
    }

    pub fn native_data(&mut self, object: i32, data: Vec<u8>) {
        let Kind::Object { native } = &mut self.exports[object as usize - 1].kind else { panic!("expected a plain object") };
        *native = data;
    }

    pub fn texture(&mut self, class: i32, name: &str, mips: Vec<([u32; 2], Vec<u8>)>) -> i32 {
        self.declare(class, 0, 0, name, Kind::Texture { mips })
    }

    /// Red, green, blue, alpha, stored in that order unlike a tagged `Color`.
    pub fn palette(&mut self, class: i32, name: &str, colors: Vec<[u8; 4]>) -> i32 {
        self.declare(class, 0, 0, name, Kind::Palette { colors })
    }

    pub fn static_mesh(&mut self, class: i32, name: &str, corners: [[f32; 3]; 3]) -> i32 {
        self.declare(class, 0, 0, name, Kind::StaticMesh { corners })
    }

    pub fn static_mesh_instance(&mut self, class: i32, name: &str, colors: Vec<[u8; 4]>) -> i32 {
        self.declare(class, 0, 0, name, Kind::StaticMeshInstance { colors })
    }

    pub fn struct_type(&mut self, name: &str) -> i32 {
        let class = self.core_class("Struct");
        self.declare(class, 0, 0, name, Kind::Struct)
    }

    pub fn derived_struct(&mut self, name: &str, parent: i32) -> i32 {
        let index = self.struct_type(name);
        self.exports[index as usize - 1].super_field = parent;
        index
    }

    pub fn ignore(&mut self, state: i32, bit: u32) {
        self.exports[state as usize - 1].ignored |= 1 << bit;
    }

    pub fn probe(&mut self, class: i32, bit: u32) {
        self.exports[class as usize - 1].probe_mask |= 1 << bit;
    }

    pub fn default_int(&mut self, class: i32, property: &str, value: i32) {
        self.default_value(class, property, DefaultValue::Int(value));
    }

    pub fn default_value(&mut self, class: i32, property: &str, value: DefaultValue) {
        let name = self.name(property);
        let tag = self.tag(value);
        self.exports[class as usize - 1].defaults.push((name, tag));
    }

    fn tag(&mut self, value: DefaultValue) -> Vec<u8> {
        let mut tag = Vec::new();
        match value {
            DefaultValue::Str(value) => {
                let mut bytes = Vec::new();
                fstring(&mut bytes, &value);
                tag.push(TagKind::Str.info(TagSize::InU32));
                tag.extend((bytes.len() as u32).to_le_bytes());
                tag.extend(bytes);
            }
            DefaultValue::Int(value) => {
                tag.push(TagKind::Int.info(TagSize::Four));
                tag.extend(value.to_le_bytes());
            }
            DefaultValue::Float(value) => {
                tag.push(TagKind::Float.info(TagSize::Four));
                tag.extend(value.to_le_bytes());
            }
            DefaultValue::Byte(value) => tag.extend([TagKind::Byte.info(TagSize::One), value]),
            DefaultValue::Bool(value) => tag.extend([TagKind::bool_info(TagSize::InU8, value), 0]),
            DefaultValue::Name(value) => sized_tag(&mut tag, TagKind::Name, 0, value as i32),
            DefaultValue::Object(value) => sized_tag(&mut tag, TagKind::Object, 0, value),
            DefaultValue::Vector(values) => {
                tag.push(TagKind::Struct.info(TagSize::Twelve));
                compact(&mut tag, self.name("Vector") as i32);
                tag.extend(values.into_iter().flat_map(f32::to_le_bytes));
            }
            DefaultValue::Rotator(values) => {
                tag.push(TagKind::Struct.info(TagSize::Twelve));
                compact(&mut tag, self.name("Rotator") as i32);
                tag.extend(values.into_iter().flat_map(i32::to_le_bytes));
            }
            DefaultValue::Color([r, g, b, a]) => {
                tag.push(TagKind::Struct.info(TagSize::Four));
                compact(&mut tag, self.name("Color") as i32);
                tag.extend([b, g, r, a]);
            }
            DefaultValue::Struct { name, fields } => {
                let name = self.name(name);
                let mut bytes = Vec::new();
                for (field, value) in fields {
                    compact(&mut bytes, self.name(field) as i32);
                    bytes.extend(self.tag(value));
                }
                compact(&mut bytes, NONE);
                let size = TagSize::shortest(bytes.len());
                let width = match size {
                    TagSize::InU8 => 1,
                    TagSize::InU16 => 2,
                    TagSize::InU32 => 4,
                    _ => 0,
                };
                tag.push(TagKind::Struct.info(size));
                compact(&mut tag, name as i32);
                tag.extend_from_slice(&(bytes.len() as u32).to_le_bytes()[..width]);
                tag.extend(bytes);
            }
        }
        tag
    }

    pub fn default_object_at(&mut self, owner: i32, property: &str, index: u8, value: i32) {
        assert!(index < TAG_LONG_INDEX, "array index {index} does not fit one byte");
        let name = self.name(property);
        let mut tag = Vec::new();
        sized_tag(&mut tag, TagKind::Object, index, value);
        self.exports[owner as usize - 1].defaults.push((name, tag));
    }

    pub fn function(&mut self, owner: i32, name: &str, flags: u32) -> i32 {
        self.override_function(owner, name, flags, NONE)
    }

    pub fn override_function(&mut self, owner: i32, name: &str, flags: u32, parent: i32) -> i32 {
        let class = self.core_class("Function");
        self.declare(class, parent, owner, name, Kind::Function { flags, native: 0 })
    }

    pub fn post_increment(&mut self, owner: i32) {
        use p2_script::flags::{CPF_OUT_PARM, CPF_PARM};
        let step = self.native_function(owner, "AddAdd_Int", 165);
        self.int_property(step, "A", CPF_PARM | CPF_OUT_PARM);
    }

    pub fn native_function(&mut self, owner: i32, name: &str, index: u16) -> i32 {
        let class = self.core_class("Function");
        self.declare(class, NONE, owner, name, Kind::Function { flags: p2_script::flags::FUNC_NATIVE, native: index })
    }

    pub fn state(&mut self, owner: i32, name: &str) -> i32 {
        self.derived_state(owner, name, NONE)
    }

    pub fn derived_state(&mut self, owner: i32, name: &str, parent: i32) -> i32 {
        let class = self.core_class("State");
        self.declare(class, parent, owner, name, Kind::State { flags: 0 })
    }

    pub fn state_flags(&mut self, state: i32, flags: u32) {
        let Kind::State { flags: own } = &mut self.exports[state as usize - 1].kind else { panic!("expected state") };
        *own = flags;
    }

    pub fn script(&mut self, owner: i32, script: Script) {
        self.exports[owner as usize - 1].script = script;
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut next = vec![0; self.exports.len()];
        for export in &self.exports {
            for pair in export.children.windows(2) {
                next[pair[0] as usize - 1] = pair[1];
            }
        }
        let mut out = vec![0; SUMMARY_SIZE];
        for name in &self.names {
            fstring(&mut out, name);
            out.extend(0_u32.to_le_bytes());
        }
        let mut serials = Vec::with_capacity(self.exports.len());
        for (export, &next) in self.exports.iter().zip(&next) {
            let start = out.len();
            write_export(export, next, &mut out);
            serials.push((out.len() - start, start));
        }
        let import_offset = out.len();
        for import in &self.imports {
            compact(&mut out, import.class_package as i32);
            compact(&mut out, import.class_name as i32);
            out.extend(import.outer.to_le_bytes());
            compact(&mut out, import.name as i32);
        }
        let export_offset = out.len();
        for (export, &(size, offset)) in self.exports.iter().zip(&serials) {
            compact(&mut out, export.class);
            compact(&mut out, export.super_field);
            out.extend(export.outer.to_le_bytes());
            compact(&mut out, export.name as i32);
            out.extend(export.object_flags.to_le_bytes());
            compact(&mut out, size as i32);
            compact(&mut out, offset as i32);
        }
        out[..SUMMARY_SIZE].copy_from_slice(&self.summary(import_offset, export_offset));
        out
    }

    pub fn write_to_temp(&self, dir: &str) -> std::io::Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("p2-test-package-{dir}"));
        std::fs::create_dir_all(&dir)?;
        let (path, bytes) = (dir.join(format!("{}.u", self.file_name)), self.bytes());
        if std::fs::read(&path).ok().as_deref() != Some(&bytes[..]) {
            std::fs::write(path, bytes)?;
        }
        Ok(dir)
    }

    fn declare(&mut self, class: i32, super_field: i32, outer: i32, name: &str, kind: Kind) -> i32 {
        let name = self.name(name);
        self.exports.push(Declared { class, super_field, outer, name, children: Vec::new(), script: Script::new(), defaults: Vec::new(), probe_mask: 0, ignored: 0, object_flags: RF_PUBLIC, kind });
        let reference = self.exports.len() as i32;
        if outer != 0 {
            self.exports[outer as usize - 1].children.push(reference);
        }
        reference
    }

    fn core_class(&mut self, class: &str) -> i32 {
        let name = self.name(class);
        let index = self.imports.iter().position(|import| import.name == name).unwrap_or_else(|| {
            let class_package = self.name(NAME_CORE);
            let class_name = self.name(NAME_CLASS);
            self.imports.push(Import { class_package, class_name, outer: -1, name });
            self.imports.len() - 1
        });
        -(index as i32) - 1
    }

    fn summary(&self, import_offset: usize, export_offset: usize) -> Vec<u8> {
        let (name_count, export_count) = (self.names.len() as i32, self.exports.len() as i32);
        let mut out = Vec::with_capacity(SUMMARY_SIZE);
        out.extend(PACKAGE_TAG.to_le_bytes());
        out.extend(VERSION.to_le_bytes());
        out.extend(LICENSEE.to_le_bytes());
        let tables = [0, name_count, SUMMARY_SIZE as i32, export_count, export_offset as i32, self.imports.len() as i32, import_offset as i32];
        for value in tables {
            out.extend(value.to_le_bytes());
        }
        out.extend([0; 16]);
        for value in [1, export_count, name_count] {
            out.extend(value.to_le_bytes());
        }
        out
    }

    pub fn array_property(&mut self, owner: i32, name: &str, element: PropertyType, flags: u32) -> i32 {
        let class = self.core_class(property_class_name(Some(TagKind::Array)));
        let array = self.declare(class, 0, owner, name, Kind::Property { flags, references: [None; 2], dim: 1 });
        let inner = self.property(array, name, element, 0);
        self.exports[array as usize - 1].kind = Kind::Property { flags, references: [Some(inner), None], dim: 1 };
        array
    }
}

fn write_export(export: &Declared, next: i32, out: &mut Vec<u8>) {
    if matches!(export.kind, Kind::Object { .. } | Kind::Texture { .. } | Kind::Palette { .. } | Kind::StaticMesh { .. } | Kind::StaticMeshInstance { .. }) {
        write_tags(export, out);
        if let Kind::Object { native } = &export.kind {
            out.extend_from_slice(native);
        }
        if let Kind::Palette { colors } = &export.kind {
            compact(out, colors.len() as i32);
            out.extend_from_slice(colors.as_flattened());
        }
        if let Kind::Texture { mips } = &export.kind {
            compact(out, mips.len() as i32);
            for (size, bytes) in mips {
                let skip = out.len();
                out.extend([0; 4]);
                compact(out, bytes.len() as i32);
                out.extend(bytes);
                let end = out.len() as u32;
                out[skip..skip + 4].copy_from_slice(&end.to_le_bytes());
                for dimension in size {
                    out.extend(dimension.to_le_bytes());
                }
                out.extend(size.map(|dimension| dimension.ilog2() as u8));
            }
        }
        if let Kind::StaticMesh { corners } = export.kind {
            write_static_mesh(corners, out);
        }
        if let Kind::StaticMeshInstance { colors } = &export.kind {
            compact(out, colors.len() as i32);
            out.extend_from_slice(colors.as_flattened());
            let (revision, lights) = (0_i32, 0);
            out.extend(revision.to_le_bytes());
            compact(out, lights);
        }
        return;
    }
    if !matches!(export.kind, Kind::Class { .. }) {
        compact(out, NONE);
    }
    compact(out, export.super_field);
    compact(out, next);
    match export.kind {
        Kind::Property { flags, references, dim } => {
            out.extend(dim.to_le_bytes());
            out.extend(flags.to_le_bytes());
            compact(out, NONE);
            for reference in references.into_iter().flatten() {
                compact(out, reference);
            }
        }
        Kind::Struct => write_struct(export, out),
        Kind::Enum { ref names } => {
            compact(out, names.len() as i32);
            for &name in names {
                compact(out, name as i32);
            }
        }
        Kind::Object { .. } | Kind::Texture { .. } | Kind::Palette { .. } | Kind::StaticMesh { .. } | Kind::StaticMeshInstance { .. } => {}
        Kind::Function { flags, native } => {
            write_struct(export, out);
            out.extend(native.to_le_bytes());
            out.push(0);
            out.extend(flags.to_le_bytes());
        }
        Kind::State { flags } => {
            write_struct(export, out);
            write_state(export, flags, out);
        }
        Kind::Class { flags, config } => {
            write_struct(export, out);
            write_state(export, 0, out);
            write_class(export, flags, config, out);
        }
    }
}

fn write_static_mesh(corners: [[f32; 3]; 3], out: &mut Vec<u8>) {
    const REVISION: [u8; 4] = [0; 4];
    const TRIANGLE: [u16; 3] = [0, 1, 2];
    const UVS: [[f32; 2]; 3] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
    const FACE_AND_SIDE_PLANES: [f32; 16] = [0.0; 16];
    const MATERIAL_SLOT: i32 = 0;
    const NO_NODE: i32 = -1;

    let axes = [0, 1, 2].map(|axis| corners.map(|corner| corner[axis]));
    let min = axes.map(|[a, b, c]| a.min(b).min(c));
    let max = axes.map(|[a, b, c]| a.max(b).max(c));
    let center = [0, 1, 2].map(|axis| f32::midpoint(min[axis], max[axis]));
    let bounds = |out: &mut Vec<u8>| {
        write_mesh_floats(out, &min);
        write_mesh_floats(out, &max);
        out.push(1);
    };
    bounds(out);
    write_mesh_floats(out, &center);
    write_mesh_floats(out, &[length([0, 1, 2].map(|axis| max[axis] - center[axis]))]);

    compact(out, 1);
    let (is_strip, first_index, min_vertex, max_vertex, faces) = (0_i32, 0_u16, 0, 2, 1);
    out.extend(is_strip.to_le_bytes());
    out.extend([first_index, min_vertex, max_vertex, faces, faces].into_iter().flat_map(u16::to_le_bytes));
    bounds(out);

    let normal = front_normal(corners);
    compact(out, corners.len() as i32);
    for corner in corners {
        write_mesh_floats(out, &corner);
        write_mesh_floats(out, &normal);
    }
    out.extend(REVISION);
    for _color_or_alpha in 0..2 {
        compact(out, 0);
        out.extend(REVISION);
    }

    let (uv_streams, coordinate_index) = (1, 0_i32);
    compact(out, uv_streams);
    compact(out, UVS.len() as i32);
    write_mesh_floats(out, UVS.as_flattened());
    out.extend(coordinate_index.to_le_bytes());
    out.extend(REVISION);

    compact(out, TRIANGLE.len() as i32);
    out.extend(TRIANGLE.into_iter().flat_map(u16::to_le_bytes));
    out.extend(REVISION);
    let wireframe_indices = 0;
    compact(out, wireframe_indices);
    out.extend(REVISION);

    let collision_model = NONE;
    compact(out, collision_model);
    compact(out, 1);
    write_mesh_floats(out, &FACE_AND_SIDE_PLANES);
    for index in TRIANGLE {
        compact(out, i32::from(index));
    }
    compact(out, MATERIAL_SLOT);

    compact(out, 1);
    let (triangle, coplanar, children) = (0, NO_NODE, [NO_NODE; 2]);
    for index in [triangle, coplanar, children[0], children[1]] {
        compact(out, index);
    }
    bounds(out);

    let empty_raw_triangles = [0_u8];
    let end = (out.len() + size_of::<u32>() + empty_raw_triangles.len()) as u32;
    out.extend(end.to_le_bytes());
    out.extend(empty_raw_triangles);
    let internal_version = 0_i32;
    out.extend(internal_version.to_le_bytes());
    let physics_props = NONE;
    compact(out, physics_props);
}

fn front_normal([a, b, c]: [[f32; 3]; 3]) -> [f32; 3] {
    let [u, v] = [c, b].map(|corner| [0, 1, 2].map(|axis| corner[axis] - a[axis]));
    let normal = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let size = length(normal);
    assert!(size.is_finite() && size > 0.0, "a mesh fixture needs three non-collinear corners");
    normal.map(|part| part / size)
}

fn length(v: [f32; 3]) -> f32 {
    v.iter().map(|part| part * part).sum::<f32>().sqrt()
}

fn write_mesh_floats(out: &mut Vec<u8>, values: &[f32]) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn write_struct(export: &Declared, out: &mut Vec<u8>) {
    compact(out, 0);
    compact(out, export.children.first().copied().unwrap_or(0));
    compact(out, export.name as i32);
    out.extend(0_i32.to_le_bytes());
    out.extend(0_i32.to_le_bytes());
    out.extend(export.script.size.to_le_bytes());
    out.extend_from_slice(&export.script.bytes);
}

fn write_state(export: &Declared, flags: u32, out: &mut Vec<u8>) {
    let ignore_mask = if export.probe_mask == 0 && export.ignored == 0 { 0 } else { !export.ignored };
    out.extend(export.probe_mask.to_le_bytes());
    out.extend(ignore_mask.to_le_bytes());
    out.extend(export.script.label_table.to_le_bytes());
    out.extend(flags.to_le_bytes());
}

fn write_class(export: &Declared, flags: u32, config: i32, out: &mut Vec<u8>) {
    out.extend(flags.to_le_bytes());
    out.extend([0; 16]);
    compact(out, 0);
    compact(out, 0);
    compact(out, 0);
    compact(out, config);
    compact(out, 0);
    write_tags(export, out);
}

fn write_tags(export: &Declared, out: &mut Vec<u8>) {
    for (name, tag) in &export.defaults {
        compact(out, *name as i32);
        out.extend_from_slice(tag);
    }
    compact(out, NONE);
}

pub fn compact(out: &mut Vec<u8>, value: i32) {
    let magnitude = value.unsigned_abs();
    let mut rest = magnitude >> 6;
    let sign = if value < 0 { 0x80 } else { 0 };
    let more = if rest > 0 { 0x40 } else { 0 };
    out.push(sign | more | (magnitude & 0x3f) as u8);
    while rest > 0 {
        let more = if rest >= 0x80 { 0x80 } else { 0 };
        out.push(more | (rest & 0x7f) as u8);
        rest >>= 7;
    }
}

fn sized_tag(out: &mut Vec<u8>, kind: TagKind, index: u8, value: i32) {
    let mut bytes = Vec::new();
    compact(&mut bytes, value);
    let flag = if index == 0 { 0 } else { TAG_HAS_INDEX };
    out.extend([kind.info(TagSize::InU8) | flag, bytes.len() as u8]);
    if index != 0 {
        out.push(index);
    }
    out.append(&mut bytes);
}

fn fstring(out: &mut Vec<u8>, text: &str) {
    if text.is_ascii() {
        compact(out, text.len() as i32 + 1);
        out.extend_from_slice(text.as_bytes());
        out.push(0);
    } else {
        compact(out, -(text.encode_utf16().count() as i32 + 1));
        out.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-test-package/lib.rs"]
mod tests;
