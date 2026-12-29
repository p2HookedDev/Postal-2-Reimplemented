use p2_package::NAME_NONE;

use crate::token::{self, Token};

use super::*;

impl<'a, B: Build> Decoder<'_, '_, 'a, B> {
    #[expect(clippy::too_many_lines, reason = "one match over every expression kind; the link step grew it")]
    pub(super) fn token_expr(&mut self) -> Result<(u8, B::Node), Error> {
        let offset = self.r.pos();
        let byte = self.byte()?;
        let Some(token) = Token::from_byte(byte) else {
            return Ok((byte, self.native_call(byte, offset)?));
        };
        let node = match token {
            Token::Return | Token::Switch | Token::Jump | Token::JumpIfNot | Token::Stop | Token::Assert
            | Token::Case | Token::Nothing | Token::LabelTable | Token::GotoLabel | Token::EatString => self.flow_expr(token, offset)?,
            Token::IntConst | Token::FloatConst | Token::StringConst | Token::ObjectConst | Token::NameConst | Token::RotationConst
            | Token::VectorConst | Token::ByteConst | Token::IntConstByte | Token::UnicodeStringConst => self.const_expr(token, offset)?,
            Token::LocalVariable => {
                let index = self.object()?;
                self.link(|| Expr::LocalVariable(index))
            }
            Token::InstanceVariable => {
                let index = self.object()?;
                self.link(|| Expr::InstanceVariable(index))
            }
            Token::DefaultVariable => {
                let index = self.object()?;
                self.link(|| Expr::DefaultVariable(index))
            }
            Token::Let => {
                let (target, value) = (self.child()?, self.child()?);
                B::node(|| Expr::Let { target: B::boxed(target), value: B::boxed(value) })
            }
            Token::DynArrayElement => {
                let (index, array) = (self.child()?, self.child()?);
                B::node(|| Expr::DynArrayElement { index: B::boxed(index), array: B::boxed(array) })
            }
            Token::New => {
                let (outer, name, flags, class) = (self.child()?, self.child()?, self.child()?, self.child()?);
                B::node(|| Expr::New { outer: B::boxed(outer), name: B::boxed(name), flags: B::boxed(flags), class: B::boxed(class) })
            }
            Token::ClassContext | Token::Context => self.context(token)?,
            Token::MetaCast => {
                let (class, value) = (self.object()?, self.child()?);
                self.link(|| Expr::MetaCast { class, value: B::boxed(value) })
            }
            Token::LetBool => {
                let (target, value) = (self.child()?, self.child()?);
                B::node(|| Expr::LetBool { target: B::boxed(target), value: B::boxed(value) })
            }
            Token::EndFunctionParms => B::node(|| Expr::EndFunctionParms),
            Token::SelfObject => B::node(|| Expr::SelfObject),
            Token::Skip => {
                let (size, value) = (self.word()?, self.child()?);
                B::node(|| Expr::Skip { size, value: B::boxed(value) })
            }
            Token::ArrayElement => {
                let (index, array) = (self.child()?, self.child()?);
                B::node(|| Expr::ArrayElement { index: B::boxed(index), array: B::boxed(array) })
            }
            Token::VirtualFunction => {
                let name = self.name()?;
                self.call(Callee::Virtual(name))?
            }
            Token::FinalFunction => {
                let function = self.object()?;
                self.call(Callee::Final(function))?
            }
            Token::IntZero => B::node(|| Expr::IntZero),
            Token::IntOne => B::node(|| Expr::IntOne),
            Token::True => B::node(|| Expr::True),
            Token::False => B::node(|| Expr::False),
            Token::NativeParm => {
                let property = self.object()?;
                B::node(|| Expr::NativeParm(property))
            }
            Token::NoObject => B::node(|| Expr::NoObject),
            Token::BoolVariable => {
                let variable = self.child()?;
                B::node(|| Expr::BoolVariable(B::boxed(variable)))
            }
            Token::DynamicCast => {
                let (class, value) = (self.object()?, self.child()?);
                self.link(|| Expr::DynamicCast { class, value: B::boxed(value) })
            }
            Token::Iterator => {
                let (iterator, end) = (self.child()?, self.word()?);
                B::node(|| Expr::Iterator { iterator: B::boxed(iterator), end })
            }
            Token::IteratorPop => B::node(|| Expr::IteratorPop),
            Token::IteratorNext => B::node(|| Expr::IteratorNext),
            Token::StructCmpEq => {
                let (structure, left, right) = (self.object()?, self.child()?, self.child()?);
                B::node(|| Expr::StructCmpEq { structure, left: B::boxed(left), right: B::boxed(right) })
            }
            Token::StructCmpNe => {
                let (structure, left, right) = (self.object()?, self.child()?, self.child()?);
                B::node(|| Expr::StructCmpNe { structure, left: B::boxed(left), right: B::boxed(right) })
            }
            Token::StructMember => {
                let (member, value) = (self.object()?, self.child()?);
                self.link(|| Expr::StructMember { member, value: B::boxed(value) })
            }
            Token::DynArrayLength => {
                let array = self.child()?;
                B::node(|| Expr::DynArrayLength(B::boxed(array)))
            }
            Token::GlobalFunction => {
                let name = self.name()?;
                self.call(Callee::Global(name))?
            }
            Token::PrimitiveCast => {
                let (kind, value) = (self.byte()?, self.child()?);
                B::node(|| Expr::PrimitiveCast { kind, value: B::boxed(value) })
            }
            Token::DynArrayInsert => {
                let (array, index, count) = (self.child()?, self.child()?, self.child()?);
                B::node(|| Expr::DynArrayInsert { array: B::boxed(array), index: B::boxed(index), count: B::boxed(count) })
            }
            Token::DynArrayRemove => {
                let (array, index, count) = (self.child()?, self.child()?, self.child()?);
                B::node(|| Expr::DynArrayRemove { array: B::boxed(array), index: B::boxed(index), count: B::boxed(count) })
            }
            Token::DebugInfo => {
                let (version, line, position, opcode) = (self.int()?, self.int()?, self.int()?, self.c_string()?);
                B::node(|| Expr::DebugInfo { version, line, position, opcode: latin1(opcode) })
            }
            Token::DelegateFunction => {
                let property = self.object()?;
                let name = self.name()?;
                self.call(Callee::Delegate { property, name })?
            }
            Token::DelegateProperty => {
                let name = self.name()?;
                B::node(|| Expr::DelegateProperty(name))
            }
            Token::LetDelegate => {
                let (target, value) = (self.child()?, self.child()?);
                B::node(|| Expr::LetDelegate { target: B::boxed(target), value: B::boxed(value) })
            }
        };
        Ok((byte, node))
    }

    fn context(&mut self, token: Token) -> Result<B::Node, Error> {
        let (object, skip, size) = (self.child()?, self.word()?, self.byte()?);
        let start = self.code;
        let member = self.child()?;
        // A call can absorb a following debug record that the skip does not cover.
        let member_size = match self.trailing_debug {
            Some((debug, end)) if end == self.code && debug == start + u32::from(skip) => debug - start,
            _ => self.code - start,
        };
        Ok(B::node(|| {
            let (object, member) = (B::boxed(object), B::boxed(member));
            if token == Token::Context {
                Expr::Context { object, skip, size, member_size, member }
            } else {
                Expr::ClassContext { object, skip, size, member_size, member }
            }
        }))
    }

    fn native_call(&mut self, byte: u8, offset: usize) -> Result<B::Node, Error> {
        let index = match byte {
            token::FIRST_NATIVE..=u8::MAX => u16::from(byte),
            token::EXTENDED_NATIVE..=token::LAST_EXTENDED_NATIVE => u16::from(byte - token::EXTENDED_NATIVE) << 8 | u16::from(self.byte()?),
            _ => return Err(Error::BadToken { token: byte, offset }),
        };
        self.call(Callee::Native(index))
    }

    fn flow_expr(&mut self, token: Token, offset: usize) -> Result<B::Node, Error> {
        Ok(match token {
            Token::Return => {
                let value = self.child()?;
                B::node(|| Expr::Return(B::boxed(value)))
            }
            Token::Switch => {
                let (size, value) = (self.byte()?, self.child()?);
                B::node(|| Expr::Switch { size, value: B::boxed(value) })
            }
            Token::Jump => {
                let target = self.word()?;
                B::node(|| Expr::Jump(target))
            }
            Token::JumpIfNot => {
                let (target, condition) = (self.word()?, self.child()?);
                B::node(|| Expr::JumpIfNot { target, condition: B::boxed(condition) })
            }
            Token::Stop => B::node(|| Expr::Stop),
            Token::Assert => {
                let (line, condition) = (self.word()?, self.child()?);
                B::node(|| Expr::Assert { line, condition: B::boxed(condition) })
            }
            Token::Case => {
                let next = self.word()?;
                let value = if next == 0xffff { None } else { Some(self.child()?) };
                B::node(|| Expr::Case { next, value: value.map(B::boxed) })
            }
            Token::Nothing => B::node(|| Expr::Nothing),
            Token::LabelTable => {
                let mut labels = Vec::new();
                loop {
                    let name = self.name()?;
                    let code = self.int()?;
                    if self.pkg.name(name).eq_ignore_ascii_case(NAME_NONE) {
                        break B::node(|| Expr::LabelTable(labels));
                    }
                    labels.push((name, code));
                }
            }
            Token::GotoLabel => {
                let value = self.child()?;
                B::node(|| Expr::GotoLabel(B::boxed(value)))
            }
            Token::EatString => {
                let value = self.child()?;
                B::node(|| Expr::EatString(B::boxed(value)))
            }
            _ => return Err(Error::BadToken { token: token as u8, offset }),
        })
    }

    fn const_expr(&mut self, token: Token, offset: usize) -> Result<B::Node, Error> {
        Ok(match token {
            Token::IntConst => {
                let value = self.int()?;
                B::node(|| Expr::IntConst(value))
            }
            Token::FloatConst => {
                let value = self.float()?;
                B::node(|| Expr::FloatConst(value))
            }
            Token::StringConst => {
                let text = self.c_string()?;
                B::node(|| Expr::StringConst(latin1(text)))
            }
            Token::ObjectConst => {
                let object = self.object()?;
                B::node(|| Expr::ObjectConst(object))
            }
            Token::NameConst => {
                let name = self.name()?;
                self.link(|| Expr::NameConst(name))
            }
            Token::RotationConst => {
                let value = [self.int()?, self.int()?, self.int()?];
                B::node(|| Expr::RotationConst(value))
            }
            Token::VectorConst => {
                let value = [self.float()?, self.float()?, self.float()?];
                B::node(|| Expr::VectorConst(value))
            }
            Token::ByteConst => {
                let value = self.byte()?;
                B::node(|| Expr::ByteConst(value))
            }
            Token::IntConstByte => {
                let value = self.byte()?;
                B::node(|| Expr::IntConstByte(value))
            }
            // Words until one whose high byte is 0 (the engine tests the last byte read); a final 0 is no character.
            Token::UnicodeStringConst => {
                let start = self.r.pos();
                while self.word()? >> 8 != 0 {}
                let bytes = self.r.read_since(start)?;
                B::node(|| {
                    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&unit| u16::from_le_bytes(unit)).collect();
                    let text = match units.split_last() {
                        Some((&0, text)) => text,
                        _ => units.as_slice(),
                    };
                    Expr::UnicodeStringConst(String::from_utf16_lossy(text))
                })
            }
            _ => return Err(Error::BadToken { token: token as u8, offset }),
        })
    }
}
