use crate::flags::RF_HAS_STACK;
use crate::reader::Reader;
use crate::{Error, Export, NAME_NONE, Package, name_ref};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TagKind {
    Byte = 1,
    Int = 2,
    Bool = 3,
    Float = 4,
    Object = 5,
    Name = 6,
    String = 7,
    Class = 8,
    Array = 9,
    Struct = 10,
    Str = 13,
    Map = 14,
    FixedArray = 15,
}

impl TagKind {
    pub const ALL: [Self; 13] = [
        Self::Byte,
        Self::Int,
        Self::Bool,
        Self::Float,
        Self::Object,
        Self::Name,
        Self::String,
        Self::Class,
        Self::Array,
        Self::Struct,
        Self::Str,
        Self::Map,
        Self::FixedArray,
    ];

    pub fn from_byte(byte: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|&kind| kind as u8 == byte)
    }

    pub fn info(self, size_code: u8) -> u8 {
        self as u8 | size_code << INFO_SIZE_SHIFT
    }

    /// A bool tag's info byte: the high bit holds the value instead of marking an array index.
    pub fn bool_info(size_code: u8, value: bool) -> u8 {
        Self::Bool.info(size_code) | if value { INFO_FLAG } else { 0 }
    }
}

/// Size codes 0-4 of a tag; codes 5, 6 and 7 mean the size follows the info byte as a u8, u16 or u32.
pub const TAG_FIXED_SIZES: [usize; 5] = [1, 2, 4, 12, 16];
pub const TAG_SIZE_IN_U8: u8 = 5;
const TAG_SIZE_IN_U16: u8 = 6;
const INFO_KIND: u8 = 0x0f;
const INFO_SIZE_SHIFT: u8 = 4;
const INFO_SIZE: u8 = 0x07;
const INFO_FLAG: u8 = 0x80;

#[derive(Debug, Clone)]
pub struct Property {
    pub name: usize,
    pub array_index: u32,
    pub value: TagValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TagValue {
    Byte(u8),
    Int(i32),
    Bool(bool),
    Float(f32),
    Object(i32),
    Name(usize),
    Str(String),
    Struct { name: usize, data: Vec<u8> },
    Other { kind: Option<TagKind>, data: Vec<u8> },
}

#[derive(Debug, Clone, Copy)]
pub struct PropertyTag {
    pub name: usize,
    pub kind: Option<TagKind>,
    pub struct_name: Option<usize>,
    pub size: usize,
    pub array_index: u32,
    pub bool_value: bool,
}

#[derive(Debug, Clone)]
pub struct ObjectData {
    pub properties: Vec<Property>,
    pub native_offset: usize,
}

impl ObjectData {
    pub fn property<'a>(&'a self, pkg: &Package, name: &str) -> Option<&'a TagValue> {
        self.properties
            .iter()
            .find(|p| p.array_index == 0 && pkg.name(p.name).eq_ignore_ascii_case(name))
            .map(|p| &p.value)
    }
}

impl Package {
    pub fn read_object(&self, file: &[u8], export: &Export) -> Result<ObjectData, Error> {
        self.read_native(file, export).map(|(object, _)| object)
    }

    pub fn read_native<'a>(&self, file: &'a [u8], export: &Export) -> Result<(ObjectData, Reader<'a>), Error> {
        let mut r = self.export_reader(file, export)?;

        let properties = if export.class_index != 0 { self.read_properties(&mut r)? } else { Vec::new() };
        Ok((ObjectData { properties, native_offset: r.pos() }, r))
    }

    pub fn native_reader<'a>(&self, file: &'a [u8], export: &Export) -> Result<Reader<'a>, Error> {
        let mut r = self.export_reader(file, export)?;
        if export.class_index != 0 {
            while let Some(property) = self.read_tag(&mut r)? {
                if property.kind != Some(TagKind::Bool) {
                    r.bytes(property.size)?;
                }
            }
        }
        Ok(r)
    }

    pub fn read_properties(&self, r: &mut Reader) -> Result<Vec<Property>, Error> {
        let mut properties = Vec::new();
        while let Some(property) = self.read_property(r)? {
            properties.push(property);
        }
        Ok(properties)
    }

    pub fn export_reader<'a>(&self, file: &'a [u8], export: &Export) -> Result<Reader<'a>, Error> {
        let end = export.serial_offset.saturating_add(export.serial_size);
        let data = file
            .get(..end)
            .ok_or(Error::Eof { offset: export.serial_offset, needed: export.serial_size })?;
        let mut r = Reader::new(data);
        r.seek(export.serial_offset)?;

        if export.object_flags & RF_HAS_STACK != 0 {
            let node = r.compact()?;
            r.compact()?; // StateNode
            r.bytes(8)?; // ProbeMask
            r.i32()?; // LatentAction
            if node != 0 {
                r.compact()?; // Code offset into Node's script, -1 = none
            }
        }
        Ok(r)
    }

    pub fn read_name(&self, r: &mut Reader) -> Result<usize, Error> {
        name_ref(r, self.names.len())
    }

    pub fn read_tag(&self, r: &mut Reader) -> Result<Option<PropertyTag>, Error> {
        let name = self.read_name(r)?;
        if self.name(name).eq_ignore_ascii_case(NAME_NONE) {
            return Ok(None);
        }
        let info = r.u8()?;
        let kind = TagKind::from_byte(info & INFO_KIND);
        let is_bool = kind == Some(TagKind::Bool);
        let struct_name = if kind == Some(TagKind::Struct) { Some(self.read_name(r)?) } else { None };
        let size = match (info >> INFO_SIZE_SHIFT) & INFO_SIZE {
            TAG_SIZE_IN_U8 => usize::from(r.u8()?),
            TAG_SIZE_IN_U16 => usize::from(r.u16()?),
            code => match TAG_FIXED_SIZES.get(usize::from(code)) {
                Some(&size) => size,
                None => r.u32()? as usize,
            },
        };
        let flag = info & INFO_FLAG != 0;
        let array_index = if flag && !is_bool { read_array_index(r)? } else { 0 };
        let bool_value = is_bool && flag;
        Ok(Some(PropertyTag { name, kind, struct_name, size, array_index, bool_value }))
    }

    fn read_property(&self, r: &mut Reader) -> Result<Option<Property>, Error> {
        let Some(PropertyTag { name, kind, struct_name, size, array_index, bool_value }) = self.read_tag(r)? else {
            return Ok(None);
        };

        if kind == Some(TagKind::Bool) {
            return Ok(Some(Property { name, array_index, value: TagValue::Bool(bool_value) }));
        }

        let offset = r.pos();
        let mut v = r.sub(size)?;
        let value = match kind {
            Some(TagKind::Byte) => TagValue::Byte(v.u8()?),
            Some(TagKind::Int) => TagValue::Int(v.i32()?),
            Some(TagKind::Float) => TagValue::Float(v.f32()?),
            Some(TagKind::Object | TagKind::Class) => TagValue::Object(v.compact()?),
            Some(TagKind::Name) => TagValue::Name(self.read_name(&mut v)?),
            Some(TagKind::Str) => TagValue::Str(v.fstring()?),
            Some(TagKind::Struct) => TagValue::Struct { name: struct_name.unwrap_or_default(), data: v.rest().to_vec() },
            _ => TagValue::Other { kind, data: v.rest().to_vec() },
        };
        if !v.at_end() {
            return Err(Error::Invalid { what: "property size", offset });
        }
        Ok(Some(Property { name, array_index, value }))
    }
}

/// Array index: 1 byte (< 0x80), 2 bytes (`10xxxxxx`), or 4 bytes (`11xxxxxx`), big-endian.
fn read_array_index(r: &mut Reader) -> Result<u32, Error> {
    let first = u32::from(r.u8()?);
    Ok(if first & 0x80 == 0 {
        first
    } else if first & 0xc0 == 0x80 {
        (first & 0x7f) << 8 | u32::from(r.u8()?)
    } else {
        let [a, b, c] = r.array()?;
        (first & 0x3f) << 24 | u32::from_be_bytes([0, a, b, c])
    })
}
