use p2_math::Vector;
use crate::native_id::group;
use crate::{Error, Kind, LoaderRef, NameId, ObjectId, Value, Vm};
use super::{bool_arg, float_arg, given, int_arg, is_struct_value, name_arg, object_arg, set_out, str_arg};
use crate::classes;
use p2_package::flags::RF_PUBLIC;

const CLASS: &str = p2_package::NAME_CLASS;
const MID_DEFAULT_COUNT: i32 = 65535;
const CPF_CONST: u32 = 0x2;

pub(super) fn text_native(native: group::Text, args: &mut [Value]) -> Value {
    match native {
        group::Text::SplitString => {
            let (text, delims) = (str_arg(args, 0), str_arg(args, 1));
            // Retail splits on any one of the delimiter characters, skips empty pieces and appends to the array it is given.
            let found: Vec<Value> = text.split(|c| delims.contains(c)).filter(|piece| !piece.is_empty()).map(|piece| Value::Str(piece.into())).collect();
            let mut pieces = match args.get_mut(2) {
                Some(Value::Array(existing)) => std::mem::take(existing),
                _ => Vec::new(),
            };
            pieces.extend(found);
            let count = pieces.len() as i32;
            set_out(args, 2, Value::Array(pieces));
            Value::Int(count)
        }
        group::Text::SplitStringSingle => {
            let (text, delim) = (str_arg(args, 0), str_arg(args, 1));
            // Retail returns false only for an empty text; without the delimiter the whole text becomes the head.
            let split = (!text.is_empty()).then(|| text.find(delim).map_or((text, ""), |at| (&text[..at], &text[at + delim.len()..])));
            let found = split.is_some();
            let (head, rest) = split.map_or((String::new(), String::new()), |(head, rest)| (head.to_owned(), rest.to_owned()));
            set_out(args, 0, Value::Str(rest.into()));
            set_out(args, 2, Value::Str(head.into()));
            Value::Bool(found)
        }
    }
}

pub(crate) fn pure_text(native: group::PureText, args: &[Value]) -> Value {
    match native {
        group::PureText::Concat_StrStr => Value::Str([str_arg(args, 0), str_arg(args, 1)].concat().into()),
        group::PureText::At_StrStr => Value::Str([str_arg(args, 0), " ", str_arg(args, 1)].concat().into()),
        group::PureText::EqualEqual_StrStr => Value::Bool(str_order(args).is_eq()),
        group::PureText::NotEqual_StrStr => Value::Bool(str_order(args).is_ne()),
        group::PureText::Less_StrStr => Value::Bool(str_order(args).is_lt()),
        group::PureText::Greater_StrStr => Value::Bool(str_order(args).is_gt()),
        group::PureText::LessEqual_StrStr => Value::Bool(str_order(args).is_le()),
        group::PureText::GreaterEqual_StrStr => Value::Bool(str_order(args).is_ge()),
        group::PureText::ComplementEqual_StrStr => Value::Bool(units(str_arg(args, 0)).map(ascii_lower).eq(units(str_arg(args, 1)).map(ascii_lower))),
        group::PureText::Len => Value::Int(str_arg(args, 0).chars().count() as i32),
        group::PureText::Caps => Value::Str(str_arg(args, 0).to_ascii_uppercase().into()),
        group::PureText::Locs => Value::Str(str_arg(args, 0).to_ascii_lowercase().into()),
        group::PureText::Left => Value::Str(chars_from(str_arg(args, 0), 0, int_arg(args, 1).max(0) as usize).into()),
        group::PureText::Right => {
            let text = str_arg(args, 0);
            let count = text.chars().count();
            Value::Str(chars_from(text, count.saturating_sub(int_arg(args, 1).max(0) as usize), usize::MAX).into())
        }
        group::PureText::Mid => {
            let text = str_arg(args, 0);
            let len = text.chars().count() as u32;
            // Retail clamps start and end as unsigned: a negative start gives "", a start plus count below zero reads to the end.
            let start = int_arg(args, 1) as u32;
            let end = start.wrapping_add((if given(args, 2) { int_arg(args, 2) } else { MID_DEFAULT_COUNT }) as u32);
            let from = start.min(len);
            let to = if end < from { from } else { end.min(len) };
            Value::Str(chars_from(text, from as usize, (to - from) as usize).into())
        }
        group::PureText::Asc => Value::Int(str_arg(args, 0).encode_utf16().next().map_or(0, i32::from)),
        group::PureText::Chr => Value::Str(match int_arg(args, 0) as u16 {
            0 => String::new(),
            unit => char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER).to_string(),
        }.into()),
        group::PureText::InStr => Value::Int(str_arg(args, 0).find(str_arg(args, 1)).map_or(-1, |at| str_arg(args, 0)[..at].chars().count() as i32)),
    }
}

// Retail compares UTF-16 units and stops at the first NUL.
fn units(text: &str) -> impl Iterator<Item = u16> {
    text.encode_utf16().take_while(|&unit| unit != 0)
}

fn str_order(args: &[Value]) -> std::cmp::Ordering {
    units(str_arg(args, 0)).cmp(units(str_arg(args, 1)))
}

fn ascii_lower(unit: u16) -> u16 {
    u8::try_from(unit).map_or(unit, |byte| u16::from(byte.to_ascii_lowercase()))
}

fn chars_from(text: &str, start: usize, count: usize) -> &str {
    let byte = |text: &str, chars: usize| text.char_indices().nth(chars).map_or(text.len(), |(at, _)| at);
    let rest = &text[byte(text, start)..];
    &rest[..byte(rest, count)]
}

pub(super) fn random_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Random, args: &[Value]) -> Value {
    match native {
        group::Random::RotRand => {
            let mut turn = || (vm.rng.rand() * 2) % 0xffff;
            let (yaw, pitch) = (turn(), turn());
            Value::Rotator([pitch, yaw, if bool_arg(args, 0) { turn() } else { 0 }].into())
        }
        group::Random::FRand => Value::Float(vm.rng.frand()),
        group::Random::Rand => Value::Int(if int_arg(args, 0) > 0 { vm.rng.rand() % int_arg(args, 0) } else { 0 }),
        group::Random::VRand => loop {
            let v = Vector::from([0; 3].map(|_| vm.rng.frand() * 2.0 - 1.0));
            let size_squared = v.y * v.y + v.x * v.x + v.z * v.z;
            if size_squared <= 1.0 {
                break Value::Vector(v * (1.0 / (f64::from(size_squared).sqrt() as f32)));
            }
        },
    }
}

impl<L: LoaderRef> Vm<L> {
    /// Retail seeds the random stream from the clock at start-up; `Vm::new` keeps a fixed seed for tests and tools.
    pub fn seed_random_from_clock(&mut self) {
        self.rng = p2_math::Rng::new(chrono::Utc::now().timestamp() as u32);
    }
}

pub(super) fn reflect_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Reflect, this: Option<ObjectId>, args: &[Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        group::Reflect::GetEnum => Value::Name(match object_arg(args, 0) {
            Some(e) => vm.enum_name(e, int_arg(args, 1)),
            None => NameId::NONE,
        }),
        group::Reflect::GetPropertyText => Value::Str(match this.filter(|&this| public_property_flags(vm, this, str_arg(args, 0)).is_some()) {
            Some(this) => vm.property_text(this, str_arg(args, 0)),
            None => String::new(),
        }.into()),
        group::Reflect::SetPropertyText => {
            if let Some(this) = this.filter(|&this| public_property_flags(vm, this, str_arg(args, 0)).is_some_and(|flags| flags & CPF_CONST == 0)) {
                vm.set_property_text(this, str_arg(args, 0), str_arg(args, 1));
            }
            return Ok(None);
        }
        group::Reflect::FindObject => {
            let class = object_arg(args, 1).map(|class| vm.store.name(vm.store.object(class).name).to_owned()).unwrap_or_default();
            Value::Object(vm.find_object_by_path(str_arg(args, 0), &class))
        }
        group::Reflect::DynamicLoadObject => {
            let path = match str_arg(args, 0).to_owned() {
                name if name.len() > 4 && name.get(..4).is_some_and(|prefix| prefix.eq_ignore_ascii_case("ini:")) => vm.ini_name(&name[4..]).unwrap_or(name),
                name => name,
            };
            let Some(class) = object_arg(args, 1) else { return Ok(Some(Value::Object(None))) };
            let class_name = vm.store.name(vm.store.object(class).name).to_owned();
            if class_name.eq_ignore_ascii_case(CLASS) {
                let package = if path.contains('.') { None } else { vm.class_package(&path) };
                let path = match package {
                    Some(package) => format!("{package}.{path}"),
                    None => path,
                };
                if let Some((package, _)) = path.split_once('.') {
                    vm.load_package(package);
                }
                let stub = vm.stub(&path, CLASS);
                match vm.class_of_object(stub)? {
                    Some(_) => Value::Object(Some(stub)),
                    None => {
                        vm.diagnostics.log.push(format!("DynamicLoadObject: class {path} not found"));
                        Value::Object(None)
                    }
                }
            } else if path.contains('.') {
                vm.load_package(path.split('.').next().unwrap_or_default());
                match vm.export_class(&path, &class_name) {
                    Some(Some(class)) => Value::Object(Some(vm.stub(&path, &class))),
                    Some(None) => {
                        if !bool_arg(args, 2) {
                            vm.diagnostics.log.push(format!("DynamicLoadObject: {path} not found"));
                        }
                        Value::Object(None)
                    }
                    None => Value::Object(Some(vm.stub(&path, &class_name))),
                }
            } else {
                Value::Object(None)
            }
        }
        group::Reflect::IsA => {
            let class = name_arg(args, 0);
            Value::Bool(this.is_some_and(|this| vm.store.is_a(this, class)))
        }
        group::Reflect::ClassIsChildOf => {
            let class = |vm: &mut Vm<L>, n: usize| match args.get(n) {
                Some(&Value::Object(Some(object))) => vm.class_of_object(object),
                _ => Ok(None),
            };
            let (test, parent) = (class(vm, 0)?, class(vm, 1)?);
            Value::Bool(match (test, parent) {
                (Some(test), Some(parent)) => vm.class_is_a(test, vm.store.class(parent).name),
                _ => false,
            })
        }
    };
    Ok(Some(value))
}

/// The property flags, when the object's class has a property of that name that is not private.
fn public_property_flags<L: LoaderRef>(vm: &Vm<L>, object: ObjectId, name: &str) -> Option<u32> {
    let class = vm.store.object(object).class?;
    let index = vm.store.property_index(class, name)?;
    let owner = vm.store.ancestors(class).filter(|&id| vm.store.property_index(id, name).is_some()).last()?;
    let (package, export) = vm.loader.loaded_export_by_path(&format!("{}.{name}", vm.full_class_name(owner)))?;
    let public = vm.loader.package(package).package.exports.get(export)?.object_flags & RF_PUBLIC != 0;
    public.then(|| vm.store.class(class).layout.properties[index].flags)
}

pub(super) fn state_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::State, this: Option<ObjectId>, args: &[Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        group::State::GotoState => {
            if let Some(this) = this {
                let state = if matches!(args.first(), Some(Value::Map)) { vm.state_name(this) } else { name_arg(args, 0) };
                vm.goto_state(this, state, name_arg(args, 1))?;
            }
            return Ok(None);
        }
        // A stateless object's state is its class: retail reports the class name and IsInState walks the class chain.
        group::State::GetStateName => Value::Name(match this {
            Some(this) if vm.state_name(this) == NameId::NONE => vm.store.object(this).class.map_or(NameId::NONE, |class| vm.store.class(class).name),
            Some(this) => vm.state_name(this),
            None => NameId::NONE,
        }),
        group::State::IsInState => Value::Bool(match this {
            Some(this) if vm.state_name(this) == NameId::NONE => vm.store.object(this).class.is_some_and(|class| vm.class_is_a(class, name_arg(args, 0))),
            Some(this) => vm.is_in_state(this, name_arg(args, 0))?,
            None => false,
        }),
        group::State::Sleep => {
            vm.script.latent.sleep = Some(float_arg(args, 0));
            return Ok(None);
        }
        group::State::FinishInterpolation => {
            if let Some(this) = this {
                vm.finish_interpolation(this);
            }
            return Ok(None);
        }
        group::State::SetTimer => {
            if let Some(this) = this {
                vm.store.set(this, classes::Actor::TimerRate, Value::Float(float_arg(args, 0)));
                vm.store.set(this, classes::Actor::TimerCounter, Value::Float(0.0));
                vm.store.set(this, classes::Actor::bTimerLoop, Value::Bool(bool_arg(args, 1)));
            }
            return Ok(None);
        }
        group::State::Disable | group::State::Enable => {
            let (Some(this), Some(&Value::Name(probe))) = (this, args.first()) else { return Ok(None) };
            let Some(bit) = crate::states::probe_bit(vm.store.name(probe)) else { return Ok(None) };
            vm.script.states.stir(this);
            let disabled = vm.script.states.probes_disabled.entry(this).or_insert(0);
            if native == group::State::Disable {
                *disabled |= 1 << bit;
            } else {
                *disabled &= !(1 << bit);
            }
            return Ok(None);
        }
        group::State::Initialize if this.is_some_and(|this| vm.store.is_a(this, Kind::Interaction)) => {
            if let Some(this) = this {
                vm.event(this, crate::states::Event::Initialized, Vec::new())?;
            }
            return Ok(None);
        }
        group::State::Initialize => return Err(Error::unknown_native(native)),
    };
    Ok(Some(value))
}

pub(super) fn lifetime_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Lifetime, this: Option<ObjectId>, args: &[Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        group::Lifetime::Destroy => Value::Bool(match this {
            Some(this) => vm.destroy(this)?,
            None => false,
        }),
        group::Lifetime::Spawn => {
            let class = match args.first() {
                Some(&Value::Object(Some(class))) => vm.class_of_object(class)?,
                _ => None,
            };
            let property_lists = [classes::Actor::SpawnPropertyText, classes::Actor::SpawnPropertyValue];
            let spawner = this.filter(|_| bool_arg(args, 6));
            let properties = spawner.map_or_else(Vec::new, |this| {
                let [names, values] = property_lists.map(|field| match vm.store.get(this, field) {
                    Some(Value::Array(list)) => list,
                    _ => Vec::new(),
                });
                (0..names.len().min(values.len())).map(|i| (str_arg(&names, i).to_owned(), str_arg(&values, i).to_owned())).collect()
            });
            let actor = match class {
                Some(class) => {
                    let given = |index: usize| args.get(index).filter(|value| is_struct_value(value)).cloned();
                    let placement = [
                        given(3).or_else(|| this.and_then(|this| vm.store.get(this, classes::Actor::Location))),
                        given(4).or_else(|| this.and_then(|this| vm.store.get(this, classes::Actor::Rotation))),
                    ];
                    let instigator = this.and_then(|this| vm.store.read_or(this, classes::Actor::Instigator, None));
                    let extras = crate::actors::SpawnExtras { skin: object_arg(args, 5), properties };
                    vm.spawn_actor_with(class, object_arg(args, 1), instigator, placement, extras)?
                }
                None => None,
            };
            if let Some(this) = spawner {
                for field in property_lists {
                    vm.store.set(this, field, Value::Array(Vec::new()));
                }
            }
            if let (Some(actor), Some(&Value::Name(tag))) = (actor, args.get(2))
                && tag != NameId::NONE
            {
                vm.store.set(actor, classes::Actor::Tag, Value::Name(tag));
            }
            Value::Object(actor)
        }
    };
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> Value {
        Value::Str(text.into())
    }

    #[test]
    fn mid_clamps_like_retail() {
        let mid = |start: i32, count: Option<i32>| {
            let mut args = vec![Value::Str("abcdef".into()), Value::Int(start)];
            args.extend(count.map(Value::Int));
            pure_text(group::PureText::Mid, &args)
        };
        assert_eq!(mid(2, Some(2)), s("cd"));
        assert_eq!(mid(2, None), s("cdef"));
        assert_eq!(mid(2, Some(0)), s(""));
        assert_eq!(mid(2, Some(-1)), s(""));
        assert_eq!(mid(2, Some(-5)), s("cdef"));
        assert_eq!(mid(-1, Some(3)), s(""));
        assert_eq!(mid(9, Some(3)), s(""));
        assert_eq!(mid(1, Some(i32::MAX)), s("bcdef"));
    }

    #[test]
    fn chr_asc_and_case_follow_sixteen_bit_ascii_rules() {
        assert_eq!(pure_text(group::PureText::Chr, &[Value::Int(0)]), s(""));
        assert_eq!(pure_text(group::PureText::Chr, &[Value::Int(65)]), s("A"));
        assert_eq!(pure_text(group::PureText::Chr, &[Value::Int(65536 + 65)]), s("A"));
        assert_eq!(pure_text(group::PureText::Chr, &[Value::Int(233)]), s("\u{e9}"));
        assert_eq!(pure_text(group::PureText::Asc, &[Value::Str("".into())]), Value::Int(0));
        assert_eq!(pure_text(group::PureText::Asc, &[Value::Str("\u{e9}x".into())]), Value::Int(233));
        assert_eq!(pure_text(group::PureText::Caps, &[Value::Str("ab\u{e9}\u{df}z".into())]), s("AB\u{e9}\u{df}Z"));
        assert_eq!(pure_text(group::PureText::Locs, &[Value::Str("AB\u{c9}Z".into())]), s("ab\u{c9}z"));
    }

    fn strs(texts: &[&str]) -> Vec<Value> {
        texts.iter().map(|text| Value::Str((*text).into())).collect()
    }

    #[test]
    fn split_string_tokenizes_on_any_delimiter_and_appends() {
        let mut args = vec![Value::Str(",a;;b,".into()), Value::Str(",;".into()), Value::Array(strs(&["x"]))];
        assert_eq!(text_native(group::Text::SplitString, &mut args), Value::Int(3));
        assert_eq!(args[2], Value::Array(strs(&["x", "a", "b"])));
        let mut args = vec![Value::Str("".into()), Value::Str(",".into()), Value::Array(Vec::new())];
        assert_eq!(text_native(group::Text::SplitString, &mut args), Value::Int(0));
        let mut args = vec![Value::Str("ab".into()), Value::Str("".into()), Value::Array(Vec::new())];
        assert_eq!(text_native(group::Text::SplitString, &mut args), Value::Int(1));
    }

    #[test]
    fn split_string_single_eats_up_to_the_delimiter() {
        let single = |text: &str, delim: &str| {
            let mut args = strs(&[text, delim, "old"]);
            let found = text_native(group::Text::SplitStringSingle, &mut args);
            (found, args[0].clone(), args[2].clone())
        };
        assert_eq!(single("a, b", ", "), (Value::Bool(true), Value::Str("b".into()), Value::Str("a".into())));
        assert_eq!(single("ab", ","), (Value::Bool(true), Value::Str("".into()), Value::Str("ab".into())));
        assert_eq!(single("ab", ""), (Value::Bool(true), Value::Str("ab".into()), Value::Str("".into())));
        assert_eq!(single("", ","), (Value::Bool(false), Value::Str("".into()), Value::Str("".into())));
    }

    #[test]
    fn string_compares_use_sixteen_bit_units_up_to_nul() {
        let cmp = |native: group::PureText, a: &str, b: &str| pure_text(native, &strs(&[a, b]));
        assert_eq!(cmp(group::PureText::Less_StrStr, "\u{ffff}", "\u{10000}"), Value::Bool(false));
        assert_eq!(cmp(group::PureText::Greater_StrStr, "\u{ffff}", "\u{10000}"), Value::Bool(true));
        assert_eq!(cmp(group::PureText::EqualEqual_StrStr, "ab\0c", "ab"), Value::Bool(true));
        assert_eq!(cmp(group::PureText::LessEqual_StrStr, "B", "a"), Value::Bool(true));
        assert_eq!(cmp(group::PureText::ComplementEqual_StrStr, "\u{c9}A", "\u{c9}a"), Value::Bool(true));
        assert_eq!(cmp(group::PureText::ComplementEqual_StrStr, "\u{c9}", "\u{e9}"), Value::Bool(false));
    }
}
