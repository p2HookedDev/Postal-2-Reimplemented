use std::fmt::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use p2_package::PackageId;
use p2_script::flags::{CPF_OUT_PARM, FUNC_NATIVE};
use p2_script::{Expr, Statement, StructLayout};

use p2_math::{Rotator, Vector};
use rustc_hash::FxHashMap;

use crate::memory::{Heap, LayoutId, Mem, Shape};
use crate::{ClassId, Error, NameId, ObjectId, LoaderRef, Value, Vm, natives};

pub(crate) mod compile;
mod call;
pub(crate) use call::NativeOutputs;
mod context;
mod eval;
mod exec;
mod lookup;
mod place;
mod run;

const MAX_SCRIPT_DEPTH: u32 = 1000;
const RECURSION_CHAIN: usize = 24;
const RUNAWAY: usize = 1_000_000;

#[derive(Debug)]
pub struct Function {
    pub object_name: String,
    pub package: PackageId,
    pub export: usize,
    pub layout: Arc<StructLayout>,
    pub(crate) mem: LayoutId,
    pub statements: Vec<Statement>,
    pub native: u16,
    pub flags: u32,
    pub params: Vec<usize>,
    pub return_value: Option<usize>,
    pub(crate) fast: Option<crate::native_id::Native>,
    pub(crate) native_id: Option<crate::native_id::Native>,
    pub(crate) hook: Option<crate::script_hooks::ScriptHook>,
    pub(crate) probe: Option<u32>,
    pub(crate) links: Box<[AtomicU64]>,
    pub(crate) index: u32,
    pub(crate) labels: FxHashMap<NameId, u32>,
}

const UNLINKED: u64 = u64::MAX;
const NO_MEMBER: u64 = u32::MAX as u64;

fn linked(frame: &Frame, link: Option<u32>) -> Option<u64> {
    let value = frame.function.links.get(link? as usize)?.load(Ordering::Relaxed);
    (value != UNLINKED).then_some(value)
}

fn set_link(frame: &Frame, link: Option<u32>, value: u64) {
    if let Some(entry) = link.and_then(|link| frame.function.links.get(link as usize)) {
        entry.store(value, Ordering::Relaxed);
    }
}

fn member_link(class: ClassId, index: Option<usize>) -> u64 {
    (u64::from(class.0) << 32) | index.map_or(NO_MEMBER, |index| index as u64)
}

fn member_of_link(value: u64, class: ClassId) -> Option<Option<usize>> {
    if (value >> 32) as u32 != class.0 {
        return None;
    }
    let index = value & NO_MEMBER;
    Some((index != NO_MEMBER).then_some(index as usize))
}

// Cache entries pack class, state and function index from high to low. All ones marks an empty entry.
const SITE_FUNCTION_BITS: u32 = 24;
const SITE_STATE_BITS: u32 = 20;
const SITE_FUNCTION_MASK: u64 = (1 << SITE_FUNCTION_BITS) - 1;

fn site_key(class: ClassId, state: u32) -> Option<u64> {
    let fits = u64::from(class.0) < (1 << (64 - SITE_FUNCTION_BITS - SITE_STATE_BITS)) - 1 && u64::from(state) < (1 << SITE_STATE_BITS) - 1;
    fits.then_some((u64::from(class.0) << (SITE_FUNCTION_BITS + SITE_STATE_BITS)) | (u64::from(state) << SITE_FUNCTION_BITS))
}

fn cast_link(class: ClassId, keeps: bool) -> u64 {
    (u64::from(class.0) << 1) | u64::from(keeps)
}

fn cast_of_link(value: u64, class: ClassId) -> Option<bool> {
    (value >> 1 == u64::from(class.0)).then_some(value & 1 != 0)
}

pub(crate) fn is_native_declaration(native: u16, flags: u32) -> bool {
    native != 0 || flags & FUNC_NATIVE != 0
}

pub(crate) fn function_slots(layout: &StructLayout) -> (Vec<usize>, Option<usize>) {
    use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM};
    use rustc_hash::FxHashSet;
    let mut seen = FxHashSet::default();
    let (mut params, mut return_value) = (Vec::new(), None);
    for (index, field) in layout.properties.iter().enumerate() {
        if !seen.insert(field.name.to_ascii_lowercase()) {
            continue;
        }
        if field.flags & CPF_RETURN_PARM != 0 {
            return_value = Some(index);
        } else if field.flags & CPF_PARM != 0 {
            params.push(index);
        }
    }
    (params, return_value)
}

impl Function {
    pub(crate) fn zero_return(&self) -> Option<Value> {
        self.return_value.map(|index| {
            let field = &self.layout.properties[index];
            crate::zero_slot(&field.ty, field.array_dim)
        })
    }

    pub(crate) fn is_native(&self) -> bool {
        is_native_declaration(self.native, self.flags)
    }

    fn is_logical(&self) -> bool {
        matches!(self.native_id, Some(crate::native_id::Native::AndAnd_BoolBool | crate::native_id::Native::OrOr_BoolBool))
    }

    fn is_out(&self, param: usize) -> bool {
        self.layout.properties[param].flags & CPF_OUT_PARM != 0
    }
}

fn statement_at(statements: &[Statement], offset: u16) -> Result<usize, Error> {
    statements.binary_search_by_key(&u32::from(offset), |s| s.offset).map_err(|_| Error::BadJump(offset))
}

const FRAME_POOL: usize = 256;
const ARG_POOL: usize = 256;

pub(crate) enum StepResult {
    Next,
    Goto(usize),
    End,
}

enum Flow {
    Next,
    Jump(u16),
    Goto(usize),
    Return(Option<Value>),
}

pub(crate) struct Frame {
    function: Arc<Function>,
    this: Option<ObjectId>,
    class: ClassId,
    pub(crate) locals: Mem,
    switch: Option<(u8, Value)>,
    iterators: Vec<Iteration>,
    pc: usize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Caller {
    pub(crate) this: Option<ObjectId>,
    pub(crate) package: PackageId,
    pub(crate) export: usize,
    pub(crate) offset: u32,
    pub(crate) link: Option<u32>,
}

struct Iteration {
    items: Vec<Value>,
    next: usize,
    targets: [Option<Place>; 3],
    clear_before_scan: bool,
    end: usize,
    body: usize,
    walk: Option<ListWalk>,
    sight: Option<natives::ItemSight>,
    touching: Option<natives::TouchingWalk>,
}

struct ListWalk {
    native: crate::native_id::group::Iterator,
    target: Option<ObjectId>,
    args: Vec<Value>,
    first_new: u32,
}

const MAX_HOPS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    Local,
    Instance(ObjectId),
    Default(ClassId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hop {
    heap: u32,
    index: u32,
    elem: LayoutId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    root: Root,
    hops: [Hop; MAX_HOPS],
    depth: u8,
    word: u32,
    heap: u32,
    shape: Shape,
    dim: u32,
    grows: bool,
}

impl Place {
    fn new(root: Root, field: &crate::memory::Field) -> Self {
        let hop = Hop { heap: 0, index: 0, elem: LayoutId::NONE };
        Self { root, hops: [hop; MAX_HOPS], depth: 0, word: field.word, heap: field.heap, shape: field.shape, dim: field.dim, grows: false }
    }
}

enum Target {
    Place(Place),
    Nowhere,
    Constant(Value),
}

fn block<'m>(mut mem: &'m Mem, place: &Place) -> Option<&'m Mem> {
    for hop in &place.hops[..place.depth as usize] {
        let Some(Heap::Array(array)) = mem.heap.get(hop.heap as usize) else { return None };
        if hop.index >= array.len {
            return None;
        }
        mem = &array.mem;
    }
    Some(mem)
}

fn block_mut<'m>(mut mem: &'m mut Mem, place: &Place) -> Option<&'m mut Mem> {
    for hop in &place.hops[..place.depth as usize] {
        let Some(Heap::Array(array)) = mem.heap.get_mut(hop.heap as usize) else { return None };
        if hop.index >= array.len {
            return None;
        }
        mem = &mut array.mem;
    }
    Some(mem)
}

pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Byte(v) => *v != 0,
        Value::Int(v) => *v != 0,
        Value::Float(v) => *v != 0.0,
        Value::Object(o) => o.is_some(),
        _ => false,
    }
}

pub(crate) fn int(value: &Value) -> i32 {
    match value {
        Value::Byte(v) => i32::from(*v),
        Value::Int(v) => *v,
        Value::Bool(v) => i32::from(*v),
        Value::Float(v) => p2_math::trunc_i32(*v),
        _ => 0,
    }
}

pub(crate) fn float(value: &Value) -> f32 {
    match value {
        Value::Float(v) => *v,
        other => int(other) as f32,
    }
}

fn is_place(expr: &Expr) -> bool {
    match expr {
        Expr::Linked { expr, .. } => is_place(expr),
        Expr::LocalVariable(_) | Expr::InstanceVariable(_) | Expr::DefaultVariable(_) => true,
        Expr::ArrayElement { array, .. } | Expr::DynArrayElement { array, .. } => is_place(array),
        Expr::StructMember { value, .. } | Expr::BoolVariable(value) => is_place(value),
        Expr::Context { member, .. } | Expr::ClassContext { member, .. } => is_place(member),
        _ => false,
    }
}

fn unlink(expr: &Expr) -> (&Expr, Option<u32>) {
    match expr {
        Expr::Linked { link, expr } => (expr, Some(*link)),
        _ => (expr, None),
    }
}

/// Superclasses of C++-only engine classes; no script class holds them (unverified).
const INTRINSIC_SUPER: [(&str, &str); 6] = [
    ("SkeletalMesh", "LodMesh"),
    ("VertMesh", "LodMesh"),
    ("LodMesh", "Mesh"),
    ("Mesh", "Primitive"),
    ("StaticMesh", "Primitive"),
    ("Model", "Primitive"),
];

fn is_zero(value: &Value) -> bool {
    match value {
        Value::Byte(v) => *v == 0,
        Value::Int(v) => *v == 0,
        Value::Bool(v) => !*v,
        Value::Float(v) => *v == 0.0,
        Value::Object(object) => object.is_none(),
        Value::Name(name) => *name == NameId::NONE,
        Value::Str(text) => text.is_empty(),
        Value::Array(items) | Value::Struct(items) => items.iter().all(is_zero),
        Value::Vector(v) => *v == Vector::ZERO,
        Value::Rotator(r) => r.pitch == 0 && r.yaw == 0 && r.roll == 0,
        Value::Delegate { object, function } => object.is_none() && *function == NameId::NONE,
        Value::Map => false,
    }
}

fn same_value(left: &Value, right: &Value) -> bool {
    let typeless = Value::Int(0);
    left == right || (*left == typeless && is_zero(right)) || (*right == typeless && is_zero(left))
}

// Only descend through word-aligned numeric fields. Values alone cannot recover padding or packed flags.
fn case_words(remaining: &mut usize, left: &Value, right: &Value) -> Option<bool> {
    let mut word = |a: u32, b: u32| {
        let width = (*remaining).min(4);
        *remaining -= width;
        a.to_le_bytes()[..width] == b.to_le_bytes()[..width]
    };
    match (left, right) {
        (Value::Int(a), Value::Int(b)) => Some(word(*a as u32, *b as u32)),
        (Value::Float(a), Value::Float(b)) => Some(word(a.to_bits(), b.to_bits())),
        (Value::Vector(a), Value::Vector(b)) => {
            let [a, b] = [*a, *b].map(<[f32; 3]>::from);
            Some(a.into_iter().zip(b).all(|(a, b)| word(a.to_bits(), b.to_bits())))
        }
        (Value::Rotator(a), Value::Rotator(b)) => {
            let [a, b] = [*a, *b].map(<[i32; 3]>::from);
            Some(a.into_iter().zip(b).all(|(a, b)| word(a as u32, b as u32)))
        }
        (Value::Struct(a), Value::Struct(b)) if a.len() == b.len() => {
            for (a, b) in a.iter().zip(b) {
                if *remaining == 0 {
                    break;
                }
                if !case_words(remaining, a, b)? {
                    return Some(false);
                }
            }
            Some(true)
        }
        _ => None,
    }
}

fn case_matches(size: u8, switch: &Value, case: &Value) -> bool {
    let bits = |value: &Value| match value {
        Value::Float(v) => Some(v.to_bits()),
        Value::Int(v) => Some(*v as u32),
        Value::Byte(v) => Some(u32::from(*v)),
        Value::Bool(v) => Some(u32::from(*v)),
        _ => None,
    };
    let width = usize::from(size);
    match (size, switch, case) {
        (0, Value::Str(a), Value::Str(b)) => natives::before_nul(a).eq_ignore_ascii_case(natives::before_nul(b)),
        (1.., Value::Struct(a), Value::Struct(b)) if width <= a.len() && a.len() == b.len()
            && a.iter().chain(b).all(|v| matches!(v, Value::Byte(_))) => a[..width] == b[..width],
        (1.., Value::Vector(_) | Value::Rotator(_) | Value::Struct(_), _) => {
            let mut remaining = width;
            match case_words(&mut remaining, switch, case) {
                Some(false) => false,
                Some(true) if remaining == 0 => true,
                _ => same_value(switch, case),
            }
        }
        (1..=4, a, b) => {
            let (Some(a), Some(b)) = (bits(a), bits(b)) else { return same_value(a, b) };
            a.to_le_bytes()[..width] == b.to_le_bytes()[..width]
        }
        _ => same_value(switch, case),
    }
}

pub(crate) fn intrinsic_subclasses(class: &str) -> Vec<&'static str> {
    let below = |sub: &str| {
        let mut current = sub;
        for _ in 0..8 {
            let Some(&(_, parent)) = INTRINSIC_SUPER.iter().find(|(c, _)| *c == current) else { return false };
            if parent.eq_ignore_ascii_case(class) {
                return true;
            }
            current = parent;
        }
        false
    };
    INTRINSIC_SUPER.iter().map(|&(sub, _)| sub).filter(|sub| below(sub)).collect()
}

#[derive(Debug, Clone, Copy)]
pub(super) enum PrimCast {
    ToInt,
    ToByte,
    ToFloat,
    ToBool,
    ToStr,
    ToStrOr(&'static str),
    VectorToStr,
    RotatorToBool,
    RotatorToVector,
    VectorToRotator,
    StringToVector,
    StringToRotator,
    Unknown(u8),
}

const PRIM_CASTS: [PrimCast; 33] = [
    PrimCast::RotatorToVector,
    PrimCast::ToInt,
    PrimCast::ToBool,
    PrimCast::ToFloat,
    PrimCast::ToByte,
    PrimCast::ToBool,
    PrimCast::ToFloat,
    PrimCast::ToByte,
    PrimCast::ToInt,
    PrimCast::ToFloat,
    PrimCast::ToByte,
    PrimCast::ToInt,
    PrimCast::ToBool,
    PrimCast::Unknown(0x46),
    PrimCast::ToBool,
    PrimCast::ToBool,
    PrimCast::ToByte,
    PrimCast::ToInt,
    PrimCast::ToBool,
    PrimCast::ToFloat,
    PrimCast::StringToVector,
    PrimCast::StringToRotator,
    PrimCast::ToBool,
    PrimCast::VectorToRotator,
    PrimCast::RotatorToBool,
    PrimCast::ToStr,
    PrimCast::ToStr,
    PrimCast::ToStrOr("False"),
    PrimCast::ToStrOr("0.00"),
    PrimCast::ToStrOr(p2_package::NAME_NONE),
    PrimCast::ToStrOr(p2_package::NAME_NONE),
    PrimCast::VectorToStr,
    PrimCast::ToStrOr("0,0,0"),
];

impl PrimCast {
    pub(super) fn of(kind: u8) -> Self {
        kind.checked_sub(0x39).and_then(|index| PRIM_CASTS.get(usize::from(index))).copied().unwrap_or(Self::Unknown(kind))
    }
}

fn script_int(text: &str) -> i32 {
    p2_package::atoi(text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']))
}

fn script_hundredths(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

fn cast<L: LoaderRef>(vm: &Vm<L>, to: PrimCast, value: Value) -> Result<Value, Error> {
    let to = match to {
        PrimCast::ToStrOr(zero) if value == Value::Int(0) => return Ok(Value::Str(zero.into())),
        PrimCast::VectorToStr if value == Value::Int(0) => return Ok(Value::Str("0.00,0.00,0.00".into())),
        PrimCast::ToStrOr(_) => PrimCast::ToStr,
        to => to,
    };
    Ok(match (to, &value) {
        (PrimCast::RotatorToVector, _) => Value::Vector(crate::operators::axes(natives::rot3(Some(&value)))[0]),
        (PrimCast::VectorToRotator, _) => Value::Rotator(natives::vec3(Some(&value)).rotation()),
        // Only these rotator casts discard whole turns. Equality compares the full axes.
        (PrimCast::RotatorToBool, _) => Value::Bool(natives::rot3(Some(&value)).map(|c| c & 0xffff) != Rotator::ZERO),
        (PrimCast::ToBool, Value::Struct(_) | Value::Vector(_)) => Value::Bool(natives::vec3(Some(&value)) != Vector::ZERO),
        (PrimCast::VectorToStr, Value::Struct(_) | Value::Vector(_) | Value::Rotator(_)) => {
            let Vector { x, y, z } = natives::vec3(Some(&value));
            let [x, y, z] = [x, y, z].map(script_hundredths);
            Value::Str(format!("{x:.2},{y:.2},{z:.2}").into())
        }
        (PrimCast::ToStr, Value::Struct(_) | Value::Vector(_) | Value::Rotator(_)) => {
            let Rotator { pitch: p, yaw: y, roll: r } = natives::rot3(Some(&value)).map(|c| c & 0xffff);
            Value::Str(format!("{p},{y},{r}").into())
        }
        (PrimCast::StringToVector | PrimCast::StringToRotator, Value::Str(s)) => {
            let mut fields = s.split(',');
            let parts = [(); 3].map(|_| fields.next().unwrap_or_default());
            if matches!(to, PrimCast::StringToVector) {
                Value::Vector(parts.map(crate::config::atof).into())
            } else {
                Value::Rotator(parts.map(script_int).into())
            }
        }
        (PrimCast::StringToVector, Value::Int(0)) => Value::Vector(Vector::ZERO),
        (PrimCast::StringToRotator, Value::Int(0)) => Value::Rotator(Rotator::ZERO),
        (PrimCast::ToInt, Value::Str(s)) => Value::Int(script_int(s)),
        (PrimCast::ToByte, Value::Str(s)) => Value::Byte(script_int(s) as u8),
        (PrimCast::ToFloat, Value::Str(s)) => Value::Float(crate::config::atof(s)),
        (PrimCast::ToInt, _) => Value::Int(int(&value)),
        (PrimCast::ToByte, _) => Value::Byte(int(&value) as u8),
        (PrimCast::ToFloat, _) => Value::Float(float(&value)),
        (PrimCast::ToBool, Value::Str(s)) => Value::Bool(s.eq_ignore_ascii_case("true") || script_int(s) != 0),
        (PrimCast::ToBool, Value::Name(n)) => Value::Bool(*n != NameId::NONE),
        (PrimCast::ToBool, _) => Value::Bool(truthy(&value)),
        (PrimCast::ToStr | PrimCast::VectorToStr, Value::Float(v)) => Value::Str(natives::built_text(|text| {
            let _ = write!(text, "{:.2}", script_hundredths(*v));
        })),
        (PrimCast::ToStr | PrimCast::VectorToStr, Value::Bool(v)) => Value::Str(if *v { "True" } else { "False" }.into()),
        (PrimCast::ToStr | PrimCast::VectorToStr, Value::Name(n)) => Value::Str(vm.store.name(*n).into()),
        (PrimCast::ToStr | PrimCast::VectorToStr, Value::Object(o)) => Value::Str(o.map_or(p2_package::NAME_NONE.into(), |o| vm.store.object(o).path.as_str().into())),
        (PrimCast::ToStr | PrimCast::ToStrOr(_) | PrimCast::VectorToStr, _) => Value::Str(natives::built_text(|text| {
            let _ = write!(text, "{}", int(&value));
        })),
        (PrimCast::StringToVector | PrimCast::StringToRotator, _) => return Err(Error::Unsupported(format!("cast {to:?}"))),
        (PrimCast::Unknown(kind), _) => return Err(Error::Unsupported(format!("cast {kind:#x}"))),
    })
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/interp/mod.rs"]
mod tests;
