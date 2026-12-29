use std::marker::PhantomData;

use p2_package::{Package, Reader};

use crate::Error;
use crate::token::Token;

mod tokens;

const DEBUG_INFO_VERSION: i32 = 100;
const MIN_DEBUG_INFO_BYTES: u32 = 1 + 3 * 4 + 1;
const MAX_EXPR_DEPTH: usize = 512;

const CASTS: [&str; 33] = [
    "RotatorToVector",
    "ByteToInt",
    "ByteToBool",
    "ByteToFloat",
    "IntToByte",
    "IntToBool",
    "IntToFloat",
    "BoolToByte",
    "BoolToInt",
    "BoolToFloat",
    "FloatToByte",
    "FloatToInt",
    "FloatToBool",
    "",
    "ObjectToBool",
    "NameToBool",
    "StringToByte",
    "StringToInt",
    "StringToBool",
    "StringToFloat",
    "StringToVector",
    "StringToRotator",
    "VectorToBool",
    "VectorToRotator",
    "RotatorToBool",
    "ByteToString",
    "IntToString",
    "BoolToString",
    "FloatToString",
    "ObjectToString",
    "NameToString",
    "VectorToString",
    "RotatorToString",
];

pub fn cast_name(kind: u8) -> Option<&'static str> {
    CASTS.get(usize::from(kind.checked_sub(0x39)?)).copied().filter(|name| !name.is_empty())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub offset: u32,
    pub expr: Expr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callee {
    Virtual(usize),
    Final(i32),
    Global(usize),
    Delegate { property: i32, name: usize },
    Native(u16),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    LocalVariable(i32),
    InstanceVariable(i32),
    DefaultVariable(i32),
    Return(Box<Self>),
    Switch { size: u8, value: Box<Self> },
    Jump(u16),
    JumpIfNot { target: u16, condition: Box<Self> },
    Stop,
    Assert { line: u16, condition: Box<Self> },
    Case { next: u16, value: Option<Box<Self>> },
    Nothing,
    LabelTable(Vec<(usize, i32)>),
    GotoLabel(Box<Self>),
    EatString(Box<Self>),
    Let { target: Box<Self>, value: Box<Self> },
    DynArrayElement { index: Box<Self>, array: Box<Self> },
    New { outer: Box<Self>, name: Box<Self>, flags: Box<Self>, class: Box<Self> },
    ClassContext { object: Box<Self>, skip: u16, size: u8, member_size: u32, member: Box<Self> },
    MetaCast { class: i32, value: Box<Self> },
    LetBool { target: Box<Self>, value: Box<Self> },
    EndFunctionParms,
    SelfObject,
    Skip { size: u16, value: Box<Self> },
    Context { object: Box<Self>, skip: u16, size: u8, member_size: u32, member: Box<Self> },
    ArrayElement { index: Box<Self>, array: Box<Self> },
    Call { callee: Callee, args: Vec<Self> },
    IntConst(i32),
    FloatConst(f32),
    StringConst(String),
    ObjectConst(i32),
    NameConst(usize),
    RotationConst([i32; 3]),
    VectorConst([f32; 3]),
    ByteConst(u8),
    IntZero,
    IntOne,
    True,
    False,
    NativeParm(i32),
    NoObject,
    IntConstByte(u8),
    BoolVariable(Box<Self>),
    DynamicCast { class: i32, value: Box<Self> },
    Iterator { iterator: Box<Self>, end: u16 },
    IteratorPop,
    IteratorNext,
    StructCmpEq { structure: i32, left: Box<Self>, right: Box<Self> },
    StructCmpNe { structure: i32, left: Box<Self>, right: Box<Self> },
    UnicodeStringConst(String),
    StructMember { member: i32, value: Box<Self> },
    DynArrayLength(Box<Self>),
    PrimitiveCast { kind: u8, value: Box<Self> },
    DynArrayInsert { array: Box<Self>, index: Box<Self>, count: Box<Self> },
    DynArrayRemove { array: Box<Self>, index: Box<Self>, count: Box<Self> },
    DebugInfo { version: i32, line: i32, position: i32, opcode: String },
    DelegateProperty(usize),
    LetDelegate { target: Box<Self>, value: Box<Self> },
    Linked { link: u32, expr: Box<Self> },
}

pub fn decode_script(pkg: &Package, script: &[u8], size: u32) -> Result<Vec<Statement>, Error> {
    decode_tree(pkg, script, size, None).map(|(statements, _)| statements)
}

pub fn decode_script_linked(pkg: &Package, script: &[u8], size: u32) -> Result<(Vec<Statement>, u32), Error> {
    decode_tree(pkg, script, size, Some(0))
}

pub(crate) fn skip_script(pkg: &Package, r: &mut Reader, size: u32) -> Result<(), Error> {
    decode::<Walk>(pkg, r, size, None, |_, ()| {}).map(drop)
}

fn decode_tree(pkg: &Package, script: &[u8], size: u32, links: Option<u32>) -> Result<(Vec<Statement>, u32), Error> {
    let mut statements = Vec::new();
    let links = decode::<Tree>(pkg, &mut Reader::new(script), size, links, |offset, expr| statements.push(Statement { offset, expr }))?;
    Ok((statements, links))
}

fn decode<B: Build>(pkg: &Package, r: &mut Reader, size: u32, links: Option<u32>, mut statement: impl FnMut(u32, B::Node)) -> Result<u32, Error> {
    let start = r.pos();
    let mut decoder = Decoder { pkg, r, code: 0, size, links, depth: 0, trailing_debug: None, build: PhantomData::<B> };
    while decoder.code < size {
        let offset = decoder.code;
        statement(offset, decoder.child()?);
    }
    if decoder.code != size {
        return Err(Error::ScriptSize { walked: decoder.code, declared: size, offset: start });
    }
    Ok(decoder.links.unwrap_or(0))
}

trait Build {
    type Node;
    fn node(make: impl FnOnce() -> Expr) -> Self::Node;
    fn expr(node: Self::Node) -> Expr;

    fn boxed(node: Self::Node) -> Box<Expr> {
        Box::new(Self::expr(node))
    }
}

struct Tree;
struct Walk;

impl Build for Tree {
    type Node = Expr;

    fn node(make: impl FnOnce() -> Expr) -> Expr {
        make()
    }

    fn expr(node: Expr) -> Expr {
        node
    }
}

impl Build for Walk {
    type Node = ();

    fn node(_: impl FnOnce() -> Expr) {}

    fn expr((): ()) -> Expr {
        Expr::Nothing
    }
}

struct Decoder<'p, 'r, 'a, B> {
    pkg: &'p Package,
    r: &'r mut Reader<'a>,
    code: u32,
    size: u32,
    links: Option<u32>,
    depth: usize,
    trailing_debug: Option<(u32, u32)>,
    build: PhantomData<B>,
}

impl<'a, B: Build> Decoder<'_, '_, 'a, B> {
    fn link(&mut self, make: impl FnOnce() -> Expr) -> B::Node {
        match &mut self.links {
            Some(next) => {
                let link = *next;
                *next += 1;
                B::node(|| Expr::Linked { link, expr: Box::new(make()) })
            }
            None => B::node(make),
        }
    }

    fn byte(&mut self) -> Result<u8, Error> {
        self.code += 1;
        Ok(self.r.u8()?)
    }

    fn word(&mut self) -> Result<u16, Error> {
        self.code += 2;
        Ok(self.r.u16()?)
    }

    fn int(&mut self) -> Result<i32, Error> {
        self.code += 4;
        Ok(self.r.i32()?)
    }

    fn float(&mut self) -> Result<f32, Error> {
        self.code += 4;
        Ok(self.r.f32()?)
    }

    fn object(&mut self) -> Result<i32, Error> {
        self.code += 4;
        Ok(self.r.compact()?)
    }

    fn name(&mut self) -> Result<usize, Error> {
        self.code += 4;
        Ok(self.pkg.read_name(self.r)?)
    }

    fn child(&mut self) -> Result<B::Node, Error> {
        Ok(self.expr()?.1)
    }

    fn c_string(&mut self) -> Result<&'a [u8], Error> {
        let start = self.r.pos();
        while self.byte()? != 0 {}
        let text = self.r.read_since(start)?;
        Ok(text.strip_suffix(&[0]).unwrap_or(text))
    }

    fn call(&mut self, callee: Callee) -> Result<B::Node, Error> {
        let is_delegate = matches!(callee, Callee::Delegate { .. });
        let mut args = Vec::new();
        loop {
            match self.expr()? {
                (byte, _) if byte == Token::EndFunctionParms as u8 => break,
                (_, arg) => args.push(arg),
            }
        }
        // A trailing iterator offset can start with the debug tag even at the end of a script.
        if !is_delegate && self.size.saturating_sub(self.code) >= MIN_DEBUG_INFO_BYTES && self.r.remaining() >= MIN_DEBUG_INFO_BYTES as usize {
            let pos = self.r.pos();
            let version = if self.r.u8()? == Token::DebugInfo as u8 { self.r.i32()? } else { -1 };
            self.r.seek(pos)?;
            if version == DEBUG_INFO_VERSION {
                let start = self.code;
                self.expr()?;
                self.trailing_debug = Some((start, self.code));
            }
        }
        let call = move || Expr::Call { callee, args: args.into_iter().map(B::expr).collect() };
        Ok(if is_delegate { B::node(call) } else { self.link(call) })
    }

    fn expr(&mut self) -> Result<(u8, B::Node), Error> {
        if self.depth >= MAX_EXPR_DEPTH {
            return Err(Error::TooDeep { limit: MAX_EXPR_DEPTH, offset: self.r.pos() });
        }
        self.depth += 1;
        let expr = self.token_expr();
        self.depth -= 1;
        expr
    }
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&byte| char::from(byte)).collect()
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-script/bytecode.rs"]
mod tests;
