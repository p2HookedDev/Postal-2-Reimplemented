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
#[path = "../../../p2-tests/unit/p2-unreal/natives/script.rs"]
mod tests;
