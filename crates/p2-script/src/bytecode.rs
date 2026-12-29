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
mod tests {
    use super::*;

    fn tiny_package() -> Package {
        let mut data = Vec::new();
        data.extend(p2_package::PACKAGE_TAG.to_le_bytes());
        data.extend(118_u16.to_le_bytes());
        data.extend(2_u16.to_le_bytes());
        for value in [0, 1, 56, 0, 66, 0, 66_u32] {
            data.extend(value.to_le_bytes());
        }
        data.extend([0; 16]);
        data.extend(0_u32.to_le_bytes());
        data.extend(b"\x05None\0");
        data.extend(0_u32.to_le_bytes());
        Package::parse(&data).unwrap()
    }

    const SCRIPT: &[u8] = &[
        0x0f, 0x00, 0x40, 0x01, 0x1d, 1, 0, 0, 0,
        0x04, 0x0b,
        0x70, 0x25, 0x16,
        0x0c, 0x00, 0, 0, 0, 0,
    ];

    #[test]
    fn script_counts_memory_size() {
        let pkg = tiny_package();
        let mut r = Reader::new(SCRIPT);
        skip_script(&pkg, &mut r, 25).unwrap();
        assert!(r.at_end());

        let mut r = Reader::new(SCRIPT);
        assert!(matches!(skip_script(&pkg, &mut r, 24), Err(Error::ScriptSize { walked: 25, .. })));
    }

    #[test]
    fn decodes_statements() {
        let pkg = tiny_package();
        let statements = decode_script(&pkg, SCRIPT, 25).unwrap();
        let offsets: Vec<u32> = statements.iter().map(|s| s.offset).collect();
        assert_eq!(offsets, [0, 11, 13, 16]);
        assert_eq!(
            statements[0].expr,
            Expr::Let { target: Box::new(Expr::LocalVariable(64)), value: Box::new(Expr::IntConst(1)) }
        );
        assert_eq!(statements[1].expr, Expr::Return(Box::new(Expr::Nothing)));
        assert_eq!(statements[2].expr, Expr::Call { callee: Callee::Native(0x70), args: vec![Expr::IntZero] });
        assert_eq!(statements[3].expr, Expr::LabelTable(Vec::new()));
    }

    #[test]
    fn bool_variable_wraps_its_variable() {
        let pkg = tiny_package();
        let script = [0x14, 0x2d, 0x01, 0x01, 0x27];
        let statements = decode_script(&pkg, &script, 8).unwrap();
        assert_eq!(
            statements,
            [Statement {
                offset: 0,
                expr: Expr::LetBool {
                    target: Box::new(Expr::BoolVariable(Box::new(Expr::InstanceVariable(1)))),
                    value: Box::new(Expr::True),
                },
            }]
        );
    }

    #[test]
    fn extended_native_indices_consume_two_bytes_and_require_a_terminator() {
        let pkg = tiny_package();
        for (prefix, low, index) in [(0x60, 0xff, 255), (0x61, 0, 256), (0x6f, 0xff, 4095)] {
            let bytes = [prefix, low, Token::EndFunctionParms as u8, Token::Stop as u8];
            let statements = decode_script(&pkg, &bytes, 4).unwrap();
            assert_eq!(statements[0].expr, Expr::Call { callee: Callee::Native(index), args: vec![] });
            assert_eq!(statements[1].offset, 3);
            for len in 1..=2 {
                assert!(decode_script(&pkg, &bytes[..len], 3).is_err());
                assert!(skip_script(&pkg, &mut Reader::new(&bytes[..len]), 3).is_err());
            }
        }
    }

    fn debug_record(version: i32, opcode: &[u8]) -> Vec<u8> {
        let mut bytes = vec![Token::DebugInfo as u8];
        for value in [version, 17, 5] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(opcode);
        bytes.push(0);
        bytes
    }

    #[test]
    fn iterator_end_with_the_debug_tag_low_byte_needs_no_trailing_export_data() {
        let pkg = tiny_package();
        let mut bytes = vec![Token::Nothing as u8; 49];
        bytes.extend([
            Token::Iterator as u8, 0x61, 0x30, Token::ObjectConst as u8, 1, Token::LocalVariable as u8, 2,
            Token::EndFunctionParms as u8, 0x42, 0, Token::IteratorNext as u8, Token::IteratorPop as u8,
        ]);
        let size = 67;
        let mut export = bytes.clone();
        export.extend([0xff; 8]);
        for data in [&bytes, &export] {
            let mut reader = Reader::new(data);
            skip_script(&pkg, &mut reader, size).unwrap();
            assert_eq!(reader.pos(), bytes.len());
            let script = reader.read_since(0).unwrap();
            let statements = decode_script(&pkg, script, size).unwrap();
            assert!(matches!(statements[49].expr, Expr::Iterator { end: 66, .. }));
            assert_eq!(statements[50].offset, 65);
            assert_eq!(statements[51], Statement { offset: 66, expr: Expr::IteratorPop });
            let (linked, links) = decode_script_linked(&pkg, script, size).unwrap();
            assert_eq!(links, 2);
            assert_eq!(linked[50..], statements[50..]);
        }
    }

    #[test]
    fn only_a_matching_debug_version_attaches_to_an_eligible_call() {
        let pkg = tiny_package();
        let calls: &[(&[u8], u32)] = &[
            (&[0x70], 2),
            (&[0x61, 0x30], 3),
            (&[Token::VirtualFunction as u8, 0], 6),
            (&[Token::FinalFunction as u8, 1], 6),
            (&[Token::GlobalFunction as u8, 0], 6),
            (&[Token::DelegateFunction as u8, 1, 0], 10),
        ];
        for &(prefix, call_size) in calls {
            for version in [DEBUG_INFO_VERSION, DEBUG_INFO_VERSION + 1] {
                let mut bytes = prefix.to_vec();
                bytes.push(Token::EndFunctionParms as u8);
                let debug = debug_record(version, b"Call");
                let stop = call_size + debug.len() as u32;
                bytes.extend(debug);
                bytes.push(Token::Stop as u8);
                let mut reader = Reader::new(&bytes);
                skip_script(&pkg, &mut reader, stop + 1).unwrap();
                assert!(reader.at_end());
                let statements = decode_script(&pkg, &bytes, stop + 1).unwrap();
                assert!(matches!(&statements[0].expr, Expr::Call { args, .. } if args.is_empty()));
                let delegate = prefix[0] == Token::DelegateFunction as u8;
                if delegate || version != DEBUG_INFO_VERSION {
                    let expr = Expr::DebugInfo { version, line: 17, position: 5, opcode: "Call".to_owned() };
                    assert_eq!(statements[1], Statement { offset: call_size, expr });
                    assert_eq!(statements.len(), 3);
                } else {
                    assert_eq!(statements.len(), 2);
                }
                assert_eq!(statements.last(), Some(&Statement { offset: stop, expr: Expr::Stop }));
            }
        }
    }

    #[test]
    fn truncated_debug_payloads_are_errors_in_both_decoders() {
        let pkg = tiny_package();
        let mut bytes = vec![0x70, Token::EndFunctionParms as u8];
        bytes.extend(debug_record(DEBUG_INFO_VERSION, b"End"));
        let size = bytes.len() as u32;
        for cut in 3..bytes.len() {
            assert!(skip_script(&pkg, &mut Reader::new(&bytes[..cut]), size).is_err(), "{cut}");
            assert!(decode_script(&pkg, &bytes[..cut], size).is_err(), "{cut}");
        }
    }

    #[test]
    fn context_skip_can_land_on_or_after_a_trailing_debug_record() {
        let pkg = tiny_package();
        for token in [Token::Context, Token::ClassContext] {
            for skip in [2, 16, 3] {
                let mut bytes = vec![token as u8, Token::NoObject as u8, skip, 0, 4, 0x70, Token::EndFunctionParms as u8];
                bytes.extend(debug_record(DEBUG_INFO_VERSION, b""));
                let statements = decode_script(&pkg, &bytes, 21).unwrap();
                let (Expr::Context { member_size, .. } | Expr::ClassContext { member_size, .. }) = statements[0].expr else { panic!() };
                assert_eq!(member_size, if skip == 2 { 2 } else { 16 });
            }
        }
    }

    #[test]
    fn short_circuit_operand_trailer_is_inside_the_enclosing_call() {
        let pkg = tiny_package();
        let end = Token::EndFunctionParms as u8;
        let mut bytes = vec![
            Token::Context as u8, Token::NoObject as u8, 11, 0, 4,
            130, Token::False as u8, Token::Skip as u8, 25, 0,
            Token::FinalFunction as u8, 1, end,
        ];
        bytes.extend(debug_record(DEBUG_INFO_VERSION, b"Cond"));
        bytes.extend([end, Token::Stop as u8]);
        let statements = decode_script(&pkg, &bytes, 36).unwrap();
        let Expr::Context { member, member_size, skip, .. } = &statements[0].expr else { panic!() };
        assert_eq!((*skip, *member_size), (11, 30));
        let Expr::Call { args, .. } = &**member else { panic!() };
        assert!(matches!(args.as_slice(), [Expr::False, Expr::Skip { size: 25, .. }]));
        assert_eq!(statements[1], Statement { offset: 35, expr: Expr::Stop });
    }

    #[test]
    fn linked_decode_numbers_references() {
        let pkg = tiny_package();
        let (statements, links) = decode_script_linked(&pkg, SCRIPT, 25).unwrap();
        assert_eq!(links, 2);
        let local = Box::new(Expr::Linked { link: 0, expr: Box::new(Expr::LocalVariable(64)) });
        assert_eq!(statements[0].expr, Expr::Let { target: local, value: Box::new(Expr::IntConst(1)) });
        let call = Expr::Call { callee: Callee::Native(0x70), args: vec![Expr::IntZero] };
        assert_eq!(statements[2].expr, Expr::Linked { link: 1, expr: Box::new(call) });
        let offsets: Vec<u32> = statements.iter().map(|s| s.offset).collect();
        assert_eq!(offsets, [0, 11, 13, 16]);

        let (statements, links) = decode_script_linked(&pkg, &[0x14, 0x2d, 0x01, 0x01, 0x27], 8).unwrap();
        assert_eq!(links, 1);
        let Expr::LetBool { target, .. } = &statements[0].expr else { panic!("not a LetBool") };
        let Expr::BoolVariable(inner) = &**target else { panic!("not a BoolVariable") };
        assert_eq!(**inner, Expr::Linked { link: 0, expr: Box::new(Expr::InstanceVariable(1)) });
    }

    #[test]
    fn linked_decode_numbers_call_sites_and_casts() {
        let pkg = tiny_package();
        let linked = |script: &[u8], size| decode_script_linked(&pkg, script, size).unwrap();
        let (statements, links) = linked(&[0x1b, 0x00, 0x16], 6);
        assert_eq!(links, 1);
        let call = Expr::Call { callee: Callee::Virtual(0), args: Vec::new() };
        assert_eq!(statements[0].expr, Expr::Linked { link: 0, expr: Box::new(call) });
        let (statements, links) = linked(&[0x2e, 0x00, 0x2a], 6);
        assert_eq!(links, 1);
        let cast = Expr::DynamicCast { class: 0, value: Box::new(Expr::NoObject) };
        assert_eq!(statements[0].expr, Expr::Linked { link: 0, expr: Box::new(cast) });
        let (statements, links) = linked(&[0x43, 0x00, 0x00, 0x16], 10);
        assert_eq!(links, 0);
        assert_eq!(statements[0].expr, Expr::Call { callee: Callee::Delegate { property: 0, name: 0 }, args: Vec::new() });
        let plain = decode_script(&pkg, &[0x1b, 0x00, 0x16], 6).unwrap();
        assert_eq!(plain[0].expr, Expr::Call { callee: Callee::Virtual(0), args: Vec::new() });
    }

    #[test]
    fn nesting_is_limited() {
        let decode = || {
            let pkg = tiny_package();
            let nested = |levels: usize| [vec![0x04_u8; levels], vec![0x0b_u8]].concat();
            let fits = nested(MAX_EXPR_DEPTH - 1);
            assert!(decode_script(&pkg, &fits, fits.len() as u32).is_ok());
            let too_deep = nested(MAX_EXPR_DEPTH + 10);
            let result = decode_script(&pkg, &too_deep, too_deep.len() as u32);
            assert!(matches!(result, Err(Error::TooDeep { offset: MAX_EXPR_DEPTH, .. })));
        };
        std::thread::Builder::new().stack_size(64 << 20).spawn(decode).unwrap().join().unwrap();
    }

    #[test]
    fn unknown_token() {
        let pkg = tiny_package();
        let mut r = Reader::new(&[0x03]);
        assert!(matches!(skip_script(&pkg, &mut r, 1), Err(Error::BadToken { token: 3, offset: 0 })));
    }
}
