use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;
use std::sync::Arc;

use p2_math::Vector;
use crate::native_id::group;
use crate::{Error, Kind, LoaderRef, NameId, ObjectId, Value, Vm};
use super::{bool_arg, float_arg, given, int_arg, is_struct_value, name_arg, object_arg, set_out, str_arg};
use crate::classes;
use crate::objects::TargetFailure;
use p2_package::flags::RF_PUBLIC;

const MID_DEFAULT_COUNT: i32 = 65535;
const CPF_CONST: u32 = 0x2;

pub(super) fn text_native(native: group::Text, args: &mut [Value]) -> Value {
    match native {
        group::Text::SplitString => {
            let (text, delims) = (before_nul(str_arg(args, 0)), before_nul(str_arg(args, 1)));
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
            let (text, delim) = (before_nul(str_arg(args, 0)), before_nul(str_arg(args, 1)));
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
        group::PureText::Concat_StrStr => Value::Str(built_text(|text| text.extend([str_arg(args, 0), str_arg(args, 1)]))),
        group::PureText::At_StrStr => Value::Str(built_text(|text| text.extend([str_arg(args, 0), " ", str_arg(args, 1)]))),
        group::PureText::EqualEqual_StrStr => Value::Bool(str_order(args).is_eq()),
        group::PureText::NotEqual_StrStr => Value::Bool(str_order(args).is_ne()),
        group::PureText::Less_StrStr => Value::Bool(str_order(args).is_lt()),
        group::PureText::Greater_StrStr => Value::Bool(str_order(args).is_gt()),
        group::PureText::LessEqual_StrStr => Value::Bool(str_order(args).is_le()),
        group::PureText::GreaterEqual_StrStr => Value::Bool(str_order(args).is_ge()),
        group::PureText::ComplementEqual_StrStr => Value::Bool(units(str_arg(args, 0)).map(ascii_lower).eq(units(str_arg(args, 1)).map(ascii_lower))),
        group::PureText::Len => Value::Int(utf16_len(str_arg(args, 0))),
        group::PureText::Caps => Value::Str(built_text(|text| {
            text.push_str(before_nul(str_arg(args, 0)));
            text.make_ascii_uppercase();
        })),
        group::PureText::Left => {
            let text = Units::of(str_arg(args, 0));
            Value::Str(text.copy(0..(int_arg(args, 1).max(0) as usize).min(text.len()), Fill::Counted))
        }
        group::PureText::Right => {
            let text = Units::of(str_arg(args, 0));
            Value::Str(text.copy(text.len().saturating_sub(int_arg(args, 1).max(0) as usize)..text.len(), Fill::AtNul))
        }
        group::PureText::Mid => {
            let text = Units::of(str_arg(args, 0));
            let len = text.len() as u32;
            // Retail clamps as unsigned: a negative start gives "", a start plus count below zero reads to the end.
            let start = int_arg(args, 1) as u32;
            let end = start.wrapping_add((if given(args, 2) { int_arg(args, 2) } else { MID_DEFAULT_COUNT }) as u32);
            let from = start.min(len);
            let to = if end < from { from } else { end.min(len) };
            Value::Str(text.copy(from as usize..to as usize, Fill::Counted))
        }
        group::PureText::Asc => Value::Int(str_arg(args, 0).encode_utf16().next().map_or(0, i32::from)),
        group::PureText::Chr => Value::Str(match int_arg(args, 0) as u16 {
            0 => String::new(),
            unit => char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER).to_string(),
        }.into()),
        group::PureText::InStr => {
            let text = before_nul(str_arg(args, 0));
            let wanted = before_nul(str_arg(args, 1));
            Value::Int(text.find(wanted).map_or(-1, |at| utf16_len(&text[..at])))
        }
    }
}

thread_local! {
    static TEXT: Cell<String> = const { Cell::new(String::new()) };
}

pub(crate) fn built_text(build: impl FnOnce(&mut String)) -> Arc<str> {
    let mut text = TEXT.take();
    text.clear();
    build(&mut text);
    let built = Arc::from(text.as_str());
    TEXT.set(text);
    built
}

fn utf16_len(text: &str) -> i32 {
    if text.is_ascii() { text.len() as i32 } else { text.encode_utf16().count() as i32 }
}

#[derive(Clone, Copy)]
enum Fill {
    Counted,
    AtNul,
}

enum Units<'a> {
    Ascii(&'a str),
    Wide(Vec<u16>),
}

impl<'a> Units<'a> {
    fn of(text: &'a str) -> Self {
        if text.is_ascii() { Self::Ascii(text) } else { Self::Wide(text.encode_utf16().collect()) }
    }

    fn len(&self) -> usize {
        match self {
            Self::Ascii(text) => text.len(),
            Self::Wide(units) => units.len(),
        }
    }

    fn copy(&self, range: Range<usize>, fill: Fill) -> Arc<str> {
        let width = range.len();
        let (copied, kept) = match self {
            Self::Ascii(text) => {
                let copied = before_nul(&text[range]);
                (Cow::Borrowed(copied), copied.len())
            }
            Self::Wide(units) => {
                let copied = until_nul(&units[range]);
                (Cow::Owned(String::from_utf16_lossy(copied)), copied.len())
            }
        };
        match fill {
            Fill::Counted if kept < width => built_text(|text| {
                text.push_str(&copied);
                text.extend(std::iter::repeat_n('\0', width - kept));
            }),
            Fill::Counted | Fill::AtNul => Arc::from(&*copied),
        }
    }
}

pub(crate) fn before_nul(text: &str) -> &str {
    text.find('\0').map_or(text, |at| &text[..at])
}

fn until_nul(units: &[u16]) -> &[u16] {
    &units[..units.iter().position(|&unit| unit == 0).unwrap_or(units.len())]
}

fn units(text: &str) -> impl Iterator<Item = u16> {
    text.encode_utf16().take_while(|&unit| unit != 0)
}

fn str_order(args: &[Value]) -> std::cmp::Ordering {
    units(str_arg(args, 0)).cmp(units(str_arg(args, 1)))
}

fn ascii_lower(unit: u16) -> u16 {
    u8::try_from(unit).map_or(unit, |byte| u16::from(byte.to_ascii_lowercase()))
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
                // Core keeps the double root on the x87 stack until after the reciprocal.
                let scale = f64::from(size_squared).sqrt().recip() as f32;
                break Value::Vector(v * scale);
            }
        },
    }
}

impl<L: LoaderRef> Vm<L> {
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
                vm.import_property_text(this, str_arg(args, 0), str_arg(args, 1));
            }
            return Ok(None);
        }
        group::Reflect::FindObject => {
            let filter = crate::config::ObjectFilter::Class(object_arg(args, 1));
            let path = crate::config::ObjectPath::parse(str_arg(args, 0));
            Value::Object(vm.find_object_by_path(path, filter))
        }
        group::Reflect::DynamicLoadObject => {
            let Some(class) = object_arg(args, 1) else {
                vm.diagnostics.log.push("DynamicLoadObject: missing object class".to_owned());
                return Ok(Some(Value::Object(None)));
            };
            let Some(path) = vm.resolve_name(str_arg(args, 0)) else { return Ok(Some(Value::Object(None))) };
            let class_name = vm.store.name(vm.store.object(class).name).to_owned();
            let found = vm.static_load_object(&path, &class_name, TargetFailure::Skipped)?;
            if found.is_none() && !bool_arg(args, 2) {
                vm.diagnostics.log.push(format!("DynamicLoadObject: {path} not found"));
            }
            Value::Object(found)
        }
        group::Reflect::IsA => {
            let class = name_arg(args, 0);
            Value::Bool(this.is_some_and(|this| vm.script_is_a(this, class)))
        }
        group::Reflect::ClassIsChildOf => {
            let class = |vm: &mut Vm<L>, n: usize| match args.get(n) {
                Some(&Value::Object(Some(object))) => vm.class_of_object(object),
                _ => Ok(None),
            };
            let (test, parent) = (class(vm, 0)?, class(vm, 1)?);
            Value::Bool(match (test, parent) {
                (Some(test), Some(parent)) => vm.store.ancestors(test).any(|class| class == parent),
                _ => false,
            })
        }
    };
    Ok(Some(value))
}

fn public_property_flags<L: LoaderRef>(vm: &Vm<L>, object: ObjectId, name: &str) -> Option<u32> {
    let class = vm.store.object(object).class?;
    let index = vm.store.property_index(class, name)?;
    let owner = vm.store.ancestors(class).filter(|&id| vm.store.property_index(id, name).is_some()).last()?;
    let (package, export) = vm.loader.loaded_export_by_path(&format!("{}.{name}", vm.full_class_name(owner)))?;
    let public = vm.loader.package(package).package.exports.get(export)?.object_flags & RF_PUBLIC != 0;
    public.then(|| vm.store.class(class).layout.properties[index].flags)
}

pub(super) fn state_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::State, this: Option<ObjectId>, args: &[Value], initial_state: Option<NameId>) -> Result<Option<Value>, Error> {
    let value = match native {
        group::State::GotoState => {
            if let Some(this) = this {
                let start = initial_state.unwrap_or_else(|| vm.state_name(this));
                let state = if matches!(args.first(), None | Some(Value::Map)) { start } else { name_arg(args, 0) };
                let label = name_arg(args, 1);
                if vm.has_state_frame(this) || state == start {
                    vm.goto_state_from(this, start, state, label)?;
                } else if state != NameId::NONE && state != vm.script.lookups.class_names.auto {
                    vm.log_goto_failure(this, state, label, crate::states::MissingGoto::State);
                }
            }
            return Ok(None);
        }
        group::State::GetStateName => Value::Name(match this.filter(|&this| vm.has_state_frame(this)) {
            Some(this) if vm.state_name(this) == NameId::NONE => vm.store.object(this).class.map_or(NameId::NONE, |class| vm.store.class(class).name),
            Some(this) => vm.state_name(this),
            None => NameId::NONE,
        }),
        group::State::IsInState => Value::Bool(match this.filter(|&this| vm.has_state_frame(this)) {
            Some(this) if vm.state_name(this) == NameId::NONE => vm.store.object(this).class.is_some_and(|class| vm.class_is_a(class, name_arg(args, 0))),
            Some(this) => vm.is_in_state(this, name_arg(args, 0))?,
            None => false,
        }),
        group::State::Sleep => {
            let seconds = float_arg(args, 0);
            if let Some(this) = this {
                vm.start_sleep(this, seconds);
            }
            return Ok(None);
        }
        group::State::FinishInterpolation => {
            if let Some(this) = this {
                vm.script.states.set_latent(this, crate::states::Latent::Interpolation(this));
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
            let Some(this) = this else { return Ok(None) };
            let probe = vm.store.name(name_arg(args, 0));
            let Some(bit) = crate::states::probe_bit(probe).filter(|_| vm.has_state_frame(this)) else {
                vm.diagnostics.log.push(format!("{native:?}: cannot change probe {probe}"));
                return Ok(None);
            };
            vm.change_probe(this, bit, native == group::State::Enable);
            return Ok(None);
        }
        group::State::Initialize if this.is_some_and(|this| vm.store.is_a(this, Kind::Interaction)) => {
            if let Some(this) = this {
                vm.init_execution(this);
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
    use p2_test_package::{PackageBuilder, PropertyType, Script};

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
    }

    #[test]
    fn text_counts_sixteen_bit_units_and_copies_stop_at_nul() {
        let text = pure_text;
        let wide = "a\u{1F600}b";
        assert_eq!(text(group::PureText::Len, &[s(wide)]), Value::Int(4));
        assert_eq!(text(group::PureText::Len, &[s("ab\0c")]), Value::Int(4));
        assert_eq!(text(group::PureText::Left, &[s(wide), Value::Int(3)]), s("a\u{1F600}"));
        assert_eq!(text(group::PureText::Right, &[s(wide), Value::Int(1)]), s("b"));
        assert_eq!(text(group::PureText::Mid, &[s(wide), Value::Int(3), Value::Int(1)]), s("b"));
        assert_eq!(text(group::PureText::InStr, &[s(wide), s("b")]), Value::Int(3));
        assert_eq!(text(group::PureText::Left, &[s("ab\0cd"), Value::Int(4)]), s("ab\0\0"));
        assert_eq!(text(group::PureText::Mid, &[s("ab\0cd"), Value::Int(1), Value::Int(3)]), s("b\0\0"));
        assert_eq!(text(group::PureText::Right, &[s("ab\0cd"), Value::Int(4)]), s("b"));
        assert_eq!(text(group::PureText::InStr, &[s("ab\0cd"), s("c")]), Value::Int(-1));
        assert_eq!(text(group::PureText::InStr, &[s("abc"), s("c\0x")]), Value::Int(2));
        assert_eq!(text(group::PureText::InStr, &[s(""), s("")]), Value::Int(0));
        assert_eq!(text(group::PureText::Caps, &[s("ab\0cd")]), s("AB"));
        assert_eq!(text(group::PureText::Asc, &[s("\u{1F600}")]), Value::Int(0xD83D));
    }

    #[test]
    fn search_matches_utf16_windows_until_the_first_nul() {
        let cases = ["", "a", "ab", "aba", "a\0b", "\0", "\u{e9}", "e\u{301}", "\u{1f9ed}", "a\u{1f9ed}a\u{e9}\0b"];
        for source in cases {
            let haystack: Vec<_> = units(source).collect();
            for pattern in cases {
                let needle: Vec<_> = units(pattern).collect();
                let expected = if needle.is_empty() { 0 } else {
                    haystack.windows(needle.len()).position(|part| part == needle).map_or(-1, |at| at as i32)
                };
                assert_eq!(pure_text(group::PureText::InStr, &[s(source), s(pattern)]), Value::Int(expected), "{source:?} {pattern:?}");
            }
        }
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

    fn load(packages: &[PackageBuilder], dir: &str) -> Vm<Arc<p2_package::Loader>> {
        let dirs: Vec<_> = packages.iter().map(|package| package.write_to_temp(dir).unwrap()).collect();
        let mut loader = p2_package::Loader::new(&dirs[0], &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        Vm::new(Arc::new(loader))
    }

    #[test]
    fn a_script_made_object_has_no_state_frame_until_initialize() {
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Interaction", None);
        package.probe(class, 8);
        let state = package.state(class, "Open");
        let begin = package.name("Begin");
        package.script(state, Script::new().token(p2_test_package::token::Token::Stop).label_table(&[(begin, 0)]));
        let mut vm = load(&[package], "state-frame");
        let class = vm.find_class("Fixture", "Interaction").unwrap();
        let object = vm.new_object(class, None);
        let (open, touch, timer) = (vm.intern("Open"), vm.intern("Touch"), vm.intern("Timer"));
        let call = |vm: &mut Vm<_>, native: group::State, args: &[Value]| state_native(vm, native, Some(object), args, None).unwrap();
        call(&mut vm, group::State::GotoState, &[Value::Name(open), Value::Name(NameId::NONE)]);
        assert_eq!(vm.state_name(object), NameId::NONE);
        assert_eq!(call(&mut vm, group::State::GetStateName, &[]), Some(Value::Name(NameId::NONE)));
        call(&mut vm, group::State::Disable, &[Value::Name(touch)]);
        assert_eq!(vm.script.states.probes_disabled(object), 0);
        assert!(vm.is_probing(object, 13));

        call(&mut vm, group::State::Initialize, &[]);
        for name in [touch, timer] {
            call(&mut vm, group::State::Disable, &[Value::Name(name)]);
            call(&mut vm, group::State::Enable, &[Value::Name(name)]);
        }
        assert_eq!([13, 8, 36].map(|bit| vm.is_probing(object, bit)), [false, true, true]);
        call(&mut vm, group::State::GotoState, &[Value::Name(open), Value::Name(NameId::NONE)]);
        assert_eq!(call(&mut vm, group::State::GetStateName, &[]), Some(Value::Name(open)));
        call(&mut vm, group::State::Disable, &[Value::Name(touch)]);
        assert_ne!(vm.script.states.probes_disabled(object), 0);
        call(&mut vm, group::State::Initialize, &[]);
        assert_eq!(vm.state_name(object), NameId::NONE);
        assert_eq!(vm.script.states.probes_disabled(object), 0);
    }

    #[test]
    fn set_property_text_imports_as_retail_and_lists_export_quoted() {
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Thing", None);
        package.int_property(class, "Count", 0);
        package.property(class, "Speed", PropertyType::Float, 0);
        package.property(class, "bOn", PropertyType::Bool, 0);
        package.property(class, "Tag", PropertyType::Name, 0);
        package.array_property(class, "Items", PropertyType::Int, 0);
        package.property(class, "Other", PropertyType::Object, 0);
        let mut vm = load(&[package], "property-text");
        let class = vm.find_class("Fixture", "Thing").unwrap();
        let thing = vm.new_object(class, None);
        let set = |vm: &mut Vm<_>, name: &str, text: &str| {
            reflect_native(vm, group::Reflect::SetPropertyText, Some(thing), &[s(name), s(text)]).unwrap();
            vm.store.get(thing, name)
        };
        assert_eq!(set(&mut vm, "Count", "12abc"), Some(Value::Int(12)));
        assert_eq!(set(&mut vm, "Count", " 5"), Some(Value::Int(12)));
        assert_eq!(set(&mut vm, "Count", "-3"), Some(Value::Int(-3)));
        assert_eq!(set(&mut vm, "Speed", "1.5x"), Some(Value::Float(1.5)));
        assert_eq!(set(&mut vm, "Speed", "junk"), Some(Value::Float(0.0)));
        assert_eq!(set(&mut vm, "bOn", "True"), Some(Value::Bool(true)));
        assert_eq!(set(&mut vm, "bOn", "yes"), Some(Value::Bool(true)));
        assert_eq!(set(&mut vm, "bOn", "0"), Some(Value::Bool(false)));
        let foo = vm.intern("Foo");
        assert_eq!(set(&mut vm, "Tag", "Foo Bar"), Some(Value::Name(foo)));
        assert_eq!(set(&mut vm, "Tag", ""), Some(Value::Name(NameId::NONE)));
        let found = set(&mut vm, "Other", "Class'Fixture.Thing'");
        assert!(matches!(found, Some(Value::Object(Some(_)))));
        assert_eq!(set(&mut vm, "Other", "Nowhere'Fixture.Thing'"), found);
        assert_eq!(set(&mut vm, "Other", "None"), Some(Value::Object(None)));
        assert_eq!(set(&mut vm, "Items", "(1, 2)"), Some(Value::Array(vec![Value::Int(1), Value::Int(0)])));
        assert_eq!(set(&mut vm, "Items", "(4,5)"), Some(Value::Array(vec![Value::Int(4), Value::Int(5)])));
        assert_eq!(reflect_native(&mut vm, group::Reflect::GetPropertyText, Some(thing), &[s("Items")]).unwrap(), Some(s("(4,5)")));
    }

    #[test]
    fn find_object_observes_changed_paths_classes_and_config_values() {
        let package = "Lookup";
        let parent = "Parent";
        let child = "Child";
        let mut p = PackageBuilder::new(package);
        let base = p.class(parent, None);
        p.class(child, Some(base));
        let mut vm = load(&[p], "find-object-key");
        let base = vm.find_class(package, parent).unwrap();
        let sub = vm.find_class(package, child).unwrap();
        let a = vm.new_object(sub, Some("LongerName"));
        let b = vm.new_object(base, Some("B"));
        let [base, sub] = [base, sub].map(|class| Value::Object(Some(vm.class_object(class))));
        let find = |vm: &mut Vm<_>, path: &str, class: &Value| {
            reflect_native(vm, group::Reflect::FindObject, None, &[s(path), class.clone()]).unwrap()
        };
        let path_a = vm.store.object(a).path.to_ascii_uppercase();
        let path_b = vm.store.object(b).path.to_ascii_lowercase();
        assert_eq!(find(&mut vm, &path_a, &base), Some(Value::Object(Some(a))));
        assert_eq!(find(&mut vm, &path_b, &sub), Some(Value::Object(None)));
        assert_eq!(find(&mut vm, &path_b, &Value::Object(None)), Some(Value::Object(Some(b))));
        for (path, expected) in [(path_a, a), (path_b, b)] {
            let mut user = p2_package::Ini::default();
            user.set("Options", "Chosen", &path);
            vm.add_config("User", user);
            assert_eq!(find(&mut vm, "USR:Options.Chosen", &base), Some(Value::Object(Some(expected))));
        }
    }

    #[test]
    fn may_fail_only_silences_a_missing_load_target() {
        let mut vm = Vm::new(Arc::new(p2_package::Loader::default()));
        let class = vm.stub("Core.Class", "Class");
        for (requested, quiet, warned) in [(Some(class), true, false), (Some(class), false, true), (None, true, true)] {
            let before = vm.diagnostics.log.len();
            let mut args = [s("MissingPackage.Absent"), Value::Object(requested), Value::Bool(quiet)];
            assert_eq!(vm.call_native("DynamicLoadObject", None, &mut args).unwrap(), Some(Value::Object(None)));
            assert_eq!(vm.diagnostics.log.len() - before, usize::from(warned));
        }
    }

    #[test]
    fn find_and_load_give_none_for_another_class_or_no_package() {
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Thing", None);
        package.int_property(class, "Count", 0);
        let mut vm = load(&[package], "find-and-load");
        let thing = vm.find_class("Fixture", "Thing").unwrap();
        let [thing_class, class_class] = [Value::Object(Some(vm.class_object(thing))), Value::Object(Some(vm.stub("Core.Class", "Class")))];
        let call = |vm: &mut Vm<_>, native: group::Reflect, args: &[Value]| reflect_native(vm, native, None, args).unwrap();
        let none = Some(Value::Object(None));
        assert_eq!(call(&mut vm, group::Reflect::FindObject, &[s("Fixture.Thing.Count"), thing_class.clone()]), none);
        assert_eq!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("Fixture.Thing.Count"), thing_class.clone()]), none);
        assert_eq!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("Nowhere.Thing"), thing_class]), none);
        assert_eq!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("Thing"), class_class.clone()]), none);
        assert!(matches!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("Fixture.Thing"), class_class.clone()]), Some(Value::Object(Some(_)))));
        let mut user = p2_package::Ini::default();
        user.set("Menu", "Root", "Fixture.Thing");
        vm.add_config("User", user);
        assert!(matches!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("usr:Menu.Root"), class_class.clone()]), Some(Value::Object(Some(_)))));
        assert_eq!(call(&mut vm, group::Reflect::DynamicLoadObject, &[s("usr:Menu.Missing"), class_class]), none);
    }

    #[test]
    fn get_enum_checks_the_argument_type_before_reading_the_export() {
        let mut package = PackageBuilder::new("Reflection");
        for name in ["Mode", "Other"] {
            package.enumeration(name, &["Idle", "Busy"]);
        }
        let mut vm = load(&[package], "enum-query");
        let mode = vm.stub("Reflection.Mode", "Enum");
        let other = vm.stub("Reflection.Other", "Object");
        let busy = vm.intern("Busy");
        for (object, index, expected) in [
            (Some(mode), 1, busy),
            (Some(mode), -1, NameId::NONE),
            (Some(mode), 2, NameId::NONE),
            (Some(other), 1, NameId::NONE),
            (None, 0, NameId::NONE),
        ] {
            let result = vm.call_native("GetEnum", None, &mut [Value::Object(object), Value::Int(index)]).unwrap();
            assert_eq!(result, Some(Value::Name(expected)));
        }
    }

    #[test]
    fn class_is_child_of_compares_classes_not_names() {
        let packages = ["Alpha", "Beta"].map(|name| {
            let mut package = PackageBuilder::new(name);
            let base = package.class("Base", None);
            package.class("Child", Some(base));
            package
        });
        let mut vm = load(&packages, "class-is-child-of");
        let [child, base, other] = [("Alpha", "Child"), ("Alpha", "Base"), ("Beta", "Base")].map(|(package, name)| {
            let class = vm.find_class(package, name).unwrap();
            Value::Object(Some(vm.class_object(class)))
        });
        let is_child = |vm: &mut Vm<_>, test: &Value, parent: &Value| reflect_native(vm, group::Reflect::ClassIsChildOf, None, &[test.clone(), parent.clone()]).unwrap();
        assert_eq!(is_child(&mut vm, &child, &base), Some(Value::Bool(true)));
        assert_eq!(is_child(&mut vm, &child, &child), Some(Value::Bool(true)));
        let none = Value::Object(None);
        for (test, parent) in [(&child, &other), (&none, &base), (&child, &none)] {
            assert_eq!(is_child(&mut vm, test, parent), Some(Value::Bool(false)));
        }
    }
}
