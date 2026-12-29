use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use p2_math::{Rotator, Vector};
use p2_script::{Callee, Expr, Statement};

use super::{
    Flow, Frame, Function, Iteration, PrimCast, SITE_FUNCTION_MASK, Target, UNLINKED, case_matches, cast, int, is_place,
    linked, member_of_link, statement_at, truthy, unlink,
};
use super::context::EmptyResult;
use crate::profiling::Work;
use crate::native_id::Native;
use crate::{ClassId, Error, LoaderRef, ObjectId, Value, Vm, natives};

type ExprFn<L> = Box<dyn Fn(&Code<L>, &mut Vm<L>, &mut Frame, Option<ObjectId>) -> Result<Option<Value>, Error> + Send + Sync>;
type PlaceFn<L> = Box<dyn Fn(&Code<L>, &mut Vm<L>, &mut Frame, Option<ObjectId>) -> Result<Target, Error> + Send + Sync>;
type StmtFn<L> = Box<dyn Fn(&Code<L>, &mut Vm<L>, &mut Frame) -> Result<Flow, Error> + Send + Sync>;

pub(crate) struct Code<L> {
    exprs: Vec<ExprFn<L>>,
    places: Vec<PlaceFn<L>>,
    statements: Vec<StmtFn<L>>,
    has_named_calls: bool,
}

fn expr_fn<L, F>(f: F) -> ExprFn<L>
where
    F: Fn(&Code<L>, &mut Vm<L>, &mut Frame, Option<ObjectId>) -> Result<Value, Error> + Send + Sync + 'static,
{
    Box::new(move |code, vm, frame, context| f(code, vm, frame, context).map(Some))
}

fn place_fn<L, F>(f: F) -> PlaceFn<L>
where
    F: Fn(&Code<L>, &mut Vm<L>, &mut Frame, Option<ObjectId>) -> Result<Target, Error> + Send + Sync + 'static,
{
    Box::new(f)
}

fn stmt_fn<L, F>(f: F) -> StmtFn<L>
where
    F: Fn(&Code<L>, &mut Vm<L>, &mut Frame) -> Result<Flow, Error> + Send + Sync + 'static,
{
    Box::new(f)
}

fn constant<L: LoaderRef>(value: Value) -> ExprFn<L> {
    expr_fn(move |_, _, _, _| Ok(value.clone()))
}

fn object_literal<L: LoaderRef>(reference: i32) -> ExprFn<L> {
    let held = AtomicU64::new(0);
    expr_fn(move |_, vm, frame, _| {
        let generation = u64::from(vm.script.lookups.object_const_generation);
        let found = held.load(Ordering::Relaxed);
        if found >> 32 == generation && found as u32 != 0 {
            return Ok(Value::Object(Some(ObjectId(found as u32 - 1))));
        }
        let value = vm.object_const(frame.function.package, reference);
        if let Value::Object(Some(object)) = value {
            held.store((generation << 32) | u64::from(object.0 + 1), Ordering::Relaxed);
        }
        Ok(value)
    })
}

fn unsupported<L: LoaderRef>(expr: &Expr) -> ExprFn<L> {
    let message: String = format!("{expr:?}").chars().take(60).collect();
    expr_fn(move |_, _, _, _| Err(Error::Unsupported(message.clone())))
}

fn place_fallback<L: LoaderRef>(whole: &Expr) -> PlaceFn<L> {
    let whole = whole.clone();
    place_fn(move |_, vm, frame, context| vm.place(frame, &whole, context))
}

struct Arg {
    value: Option<usize>,
    place: Option<usize>,
}

struct Site {
    args: Vec<Arg>,
    skip: bool,
}

const WAYS: usize = 4;

struct Ways {
    entries: [AtomicU64; WAYS],
    next: AtomicUsize,
}

impl Ways {
    fn new() -> Self {
        Self { entries: std::array::from_fn(|_| AtomicU64::new(UNLINKED)), next: AtomicUsize::new(0) }
    }

    fn get(&self, key: u64) -> Option<usize> {
        let held = self.entries.iter().map(|entry| entry.load(Ordering::Relaxed)).find(|held| held & !SITE_FUNCTION_MASK == key)?;
        usize::try_from(held & SITE_FUNCTION_MASK).ok()
    }

    fn put(&self, key: u64, function: &Function) {
        if u64::from(function.index) < SITE_FUNCTION_MASK {
            let way = self.next.fetch_add(1, Ordering::Relaxed) % WAYS;
            self.entries[way].store(key | u64::from(function.index), Ordering::Relaxed);
        }
    }
}

#[derive(Clone, Copy)]
struct JumpTo {
    offset: u16,
    index: Option<usize>,
}

impl JumpTo {
    fn new(statements: &[Statement], offset: u16) -> Self {
        Self { offset, index: statement_at(statements, offset).ok() }
    }

    fn flow(self) -> Flow {
        self.index.map_or(Flow::Jump(self.offset), Flow::Goto)
    }
}

fn plain<L: LoaderRef>(flow: fn() -> Flow) -> StmtFn<L> {
    stmt_fn(move |_, vm, _| {
        vm.count(Work::Statement);
        Ok(flow())
    })
}

fn failing<L: LoaderRef>(message: &'static str) -> StmtFn<L> {
    stmt_fn(move |_, vm, _| {
        vm.count(Work::Statement);
        Err(Error::Unsupported(message.to_owned()))
    })
}

#[derive(Clone, Copy)]
struct Receiver {
    object: usize,
    skip: u16,
    member_size: u32,
}

struct Each {
    object: Option<Receiver>,
    callee: Callee,
    link: Option<u32>,
    args: Vec<Arg>,
    end: JumpTo,
    body: usize,
}

impl<L: LoaderRef> Code<L> {
    fn of(statements: &[Statement]) -> Self {
        let mut code = Self { exprs: Vec::new(), places: Vec::new(), statements: Vec::new(), has_named_calls: false };
        let compiled: Vec<StmtFn<L>> = statements.iter().enumerate().map(|(pc, statement)| code.statement(&statement.expr, pc, statements)).collect();
        code.statements = compiled;
        code
    }

    pub(super) fn run(&self, vm: &mut Vm<L>, frame: &mut Frame, pc: usize) -> Result<Flow, Error> {
        frame.pc = pc;
        (self.statements[pc])(self, vm, frame)
    }

    fn result_at(&self, index: usize, vm: &mut Vm<L>, frame: &mut Frame, context: Option<ObjectId>) -> Result<Option<Value>, Error> {
        (self.exprs[index])(self, vm, frame, context)
    }

    fn eval(&self, index: usize, vm: &mut Vm<L>, frame: &mut Frame, context: Option<ObjectId>) -> Result<Value, Error> {
        Ok(self.result_at(index, vm, frame, context)?.unwrap_or(Value::Int(0)))
    }

    fn place_at(&self, index: usize, vm: &mut Vm<L>, frame: &mut Frame, context: Option<ObjectId>) -> Result<Target, Error> {
        (self.places[index])(self, vm, frame, context)
    }

    fn read_at(&self, index: usize, vm: &mut Vm<L>, frame: &mut Frame, context: Option<ObjectId>) -> Result<Value, Error> {
        Ok(match self.place_at(index, vm, frame, context)? {
            Target::Place(place) => vm.read_place(frame, &place),
            Target::Constant(value) => value,
            Target::Nowhere => Value::Int(0),
        })
    }

    fn receiver(&self, receiver: Receiver, vm: &mut Vm<L>, frame: &mut Frame, context: Option<ObjectId>) -> Result<Option<ObjectId>, Error> {
        let Receiver { object, skip, member_size } = receiver;
        match self.eval(object, vm, frame, context)? {
            Value::Object(Some(object)) if !vm.gone_for_script(object) => Ok(Some(object)),
            _ if u32::from(skip) != member_size => Err(Error::BadContextSkip { skip, member_size }),
            _ => Ok(None),
        }
    }

    fn statement(&mut self, expr: &Expr, pc: usize, statements: &[Statement]) -> StmtFn<L> {
        match expr {
            Expr::Let { target, value } | Expr::LetBool { target, value } | Expr::LetDelegate { target, value } => self.assignment(target, value, matches!(expr, Expr::Let { .. })),
            Expr::JumpIfNot { target, condition } => {
                let (target, condition) = (JumpTo::new(statements, *target), self.expr(condition));
                stmt_fn(move |code, vm, frame| {
                    vm.count(Work::Statement);
                    let this = frame.this;
                    Ok(if truthy(&code.eval(condition, vm, frame, this)?) { Flow::Next } else { target.flow() })
                })
            }
            Expr::Jump(target) => {
                let target = JumpTo::new(statements, *target);
                stmt_fn(move |_, vm, _| {
                    vm.count(Work::Statement);
                    Ok(target.flow())
                })
            }
            Expr::Return(value) if !matches!(**value, Expr::Nothing) => {
                let contextual = matches!(**value, Expr::Context { .. } | Expr::ClassContext { .. });
                let value = self.expr(value);
                stmt_fn(move |code, vm, frame| {
                    vm.count(Work::Statement);
                    let this = frame.this;
                    let result = code.eval(value, vm, frame, this)?;
                    let result = if contextual && matches!(result, Value::Int(0)) {
                        frame.function.zero_return().unwrap_or(result)
                    } else {
                        result
                    };
                    Ok(Flow::Return(Some(result)))
                })
            }
            Expr::Switch { size, value } => {
                let (size, value) = (*size, self.expr(value));
                stmt_fn(move |code, vm, frame| {
                    vm.count(Work::Statement);
                    let this = frame.this;
                    frame.switch = Some((size, code.eval(value, vm, frame, this)?));
                    Ok(Flow::Next)
                })
            }
            Expr::Case { next, value } => self.case(JumpTo::new(statements, *next), value.as_deref()),
            Expr::Iterator { iterator, end } => self.iterator(iterator, JumpTo::new(statements, *end), pc),
            Expr::IteratorNext => stmt_fn(|_, vm, frame| {
                vm.count(Work::Statement);
                let Some(iteration) = frame.iterators.pop() else { return Ok(Flow::Next) };
                Ok(vm.advance(frame, iteration))
            }),
            Expr::IteratorPop => stmt_fn(|_, vm, frame| {
                vm.count(Work::Statement);
                frame.iterators.pop();
                Ok(Flow::Next)
            }),
            Expr::GotoLabel(label) => {
                let label = self.expr(label);
                stmt_fn(move |code, vm, frame| {
                    vm.count(Work::Statement);
                    let this = frame.this;
                    let (Value::Name(label), Some(object)) = (code.eval(label, vm, frame, this)?, this) else { return Ok(Flow::Return(None)) };
                    let running = (frame.function.package, frame.function.export);
                    Ok(vm.goto_label(object, label, Some(running))?.map_or(Flow::Next, Flow::Goto))
                })
            }
            Expr::Assert { line, condition } => {
                let (line, condition) = (*line, self.expr(condition));
                stmt_fn(move |code, vm, frame| {
                    vm.count(Work::Statement);
                    let this = frame.this;
                    if !truthy(&code.eval(condition, vm, frame, this)?) {
                        return Err(Error::AssertFailed { function: frame.function.object_name.clone(), line });
                    }
                    Ok(Flow::Next)
                })
            }
            Expr::DynArrayInsert { array, index, count } | Expr::DynArrayRemove { array, index, count } => {
                let insert = matches!(expr, Expr::DynArrayInsert { .. });
                let (index, count, array) = (self.expr(index), self.expr(count), self.place(array));
                stmt_fn(move |code, vm, frame| {
                    vm.count(Work::Statement);
                    let this = frame.this;
                    let destination = code.place_at(array, vm, frame, this)?;
                    let at = int(&code.eval(index, vm, frame, this)?).max(0) as usize;
                    let count = int(&code.eval(count, vm, frame, this)?).max(0) as usize;
                    if count != 0 && let Target::Place(place) = destination
                        && let Some((memory, items, elem)) = vm.array_mut(frame, &place)
                    {
                        if insert {
                            memory.check_script_length(elem, items.len as usize + count)?;
                            memory.insert(elem, items, at, count);
                        } else {
                            memory.remove(elem, items, at, count);
                        }
                    }
                    Ok(Flow::Next)
                })
            }
            Expr::Return(_) | Expr::Stop => plain(|| Flow::Return(None)),
            Expr::Nothing | Expr::DebugInfo { .. } | Expr::LabelTable(_) => plain(|| Flow::Next),
            _ => {
                let value = self.expr(expr);
                stmt_fn(move |code, vm, frame| {
                    vm.count(Work::Statement);
                    let this = frame.this;
                    code.eval(value, vm, frame, this)?;
                    Ok(Flow::Next)
                })
            }
        }
    }

    fn iterator(&mut self, iterator: &Expr, end: JumpTo, pc: usize) -> StmtFn<L> {
        let (call, object) = match iterator {
            Expr::Context { object, member, skip, member_size, .. } => {
                let receiver = Receiver { object: self.expr(object), skip: *skip, member_size: *member_size };
                (&**member, Some(receiver))
            }
            call => (call, None),
        };
        let (call, link) = unlink(call);
        let Expr::Call { callee, args } = call else { return failing("iterator that is not a call") };
        if !matches!(callee, Callee::Native(_) | Callee::Final(_)) {
            return failing("iterator called by name");
        }
        let (args, _) = self.arguments(args);
        let each = Each { object, callee: *callee, link, args, end, body: pc + 1 };
        stmt_fn(move |code, vm, frame| {
            vm.count(Work::Statement);
            code.run_each(&each, vm, frame)
        })
    }

    fn run_each(&self, each: &Each, vm: &mut Vm<L>, frame: &mut Frame) -> Result<Flow, Error> {
        let end = each.end.index.ok_or(Error::BadJump(each.end.offset))?;
        if end < each.body || !matches!(frame.function.statements[end].expr, Expr::IteratorPop) {
            return Err(Error::BadJump(each.end.offset));
        }
        let this = frame.this;
        let target = match each.object {
            Some(receiver) => match self.receiver(receiver, vm, frame, this)? {
                Some(object) => Some(object),
                None => return Ok(Flow::Goto(end + 1)),
            },
            None => this,
        };
        let function = vm.call_target(frame, each.callee, None, frame.class, each.link)?;
        if each.args.len() < 2 {
            return Err(Error::Unsupported("iterator without a variable".to_owned()));
        }
        let outs = natives::iterator_outs(function.native_id);
        let mut targets = [None; 3];
        let mut values = Vec::with_capacity(each.args.len() - 1);
        for (position, arg) in each.args.iter().enumerate() {
            let slot = outs.iter().position(|&i| i == position);
            let value = if let Some(slot) = slot {
                if let Some(place) = arg.place {
                    if let Target::Place(place) = self.place_at(place, vm, frame, this)?
                        && vm.readable(frame, &place)
                    {
                        targets[slot] = Some(place);
                    }
                } else if let Some(value) = arg.value {
                    self.eval(value, vm, frame, this)?;
                }
                Value::Map
            } else if let Some(value) = arg.value {
                self.eval(value, vm, frame, this)?
            } else {
                Value::Map
            };
            if position != 1 {
                values.push(value);
            }
        }
        let first_new = vm.store.objects.len() as u32;
        let items = vm.iterate_items(&function, target, &values)?;
        let sight = natives::ItemSight::of(vm, function.native_id, target, &values);
        let touching = natives::TouchingWalk::of(vm, function.native_id, target, &values);
        let walk = vm.list_walk(function.native_id, target, values, first_new);
        // TraceActors preserves the previous result when a hit fails its class test.
        let clear_before_scan = function.native_id != Some(Native::TraceActors)
            && targets[0].as_ref().is_some_and(|place| matches!(place.root, super::Root::Instance(_)));
        let iteration = Iteration { items, next: 0, targets, clear_before_scan, end, body: each.body, walk, sight, touching };
        Ok(vm.advance(frame, iteration))
    }

    fn case(&mut self, next: JumpTo, value: Option<&Expr>) -> StmtFn<L> {
        let value = value.map(|value| self.expr(value));
        stmt_fn(move |code, vm, frame| {
            vm.count(Work::Statement);
            let switch = frame.switch.take();
            if let Some(value) = value {
                let this = frame.this;
                let candidate = code.eval(value, vm, frame, this)?;
                if let Some((size, switch)) = switch && !case_matches(size, &switch, &candidate) {
                    let index = next.index.ok_or(Error::BadJump(next.offset))?;
                    if index <= frame.pc || !matches!(frame.function.statements[index].expr, Expr::Case { .. }) {
                        return Err(Error::BadJump(next.offset));
                    }
                    frame.switch = Some((size, switch));
                    return Ok(Flow::Goto(index));
                }
            }
            Ok(Flow::Next)
        })
    }

    fn assignment(&mut self, target: &Expr, value: &Expr, direct: bool) -> StmtFn<L> {
        let (target, length) = match target {
            Expr::DynArrayLength(array) => (self.place(array), true),
            target => (self.place(target), false),
        };
        // Ordinary Let passes the destination itself to the right side. A zero-byte clear leaves it intact.
        let (guard, value) = match value {
            Expr::Context { object, member, skip, member_size, size: 0 }
            | Expr::ClassContext { object, member, skip, member_size, size: 0 } if direct && !length => {
                let receiver = Receiver { object: self.expr(object), skip: *skip, member_size: *member_size };
                (Some(receiver), self.expr(member))
            }
            _ => (None, self.expr(value)),
        };
        stmt_fn(move |code, vm, frame| {
            vm.count(Work::Statement);
            let this = frame.this;
            let destination = match code.place_at(target, vm, frame, this)? {
                Target::Place(place) => vm.assignment_place(frame, place)?,
                _ => None,
            };
            let context = match guard {
                Some(receiver) => match code.receiver(receiver, vm, frame, this)? {
                    Some(object) => Some(object),
                    None => return Ok(Flow::Next),
                },
                None => this,
            };
            let value = match code.result_at(value, vm, frame, context)? {
                Some(value) => value,
                None if direct && !length => return Ok(Flow::Next),
                None => Value::Int(0),
            };
            if let Some(place) = destination {
                if !length {
                    vm.write_place(frame, &place, value);
                } else if let Some((memory, items, elem)) = vm.array_mut(frame, &place) {
                    let len = int(&value).max(0) as usize;
                    memory.check_script_length(elem, len)?;
                    memory.resize(elem, items, len);
                }
            }
            Ok(Flow::Next)
        })
    }

    fn expr(&mut self, whole: &Expr) -> usize {
        let (expr, link) = unlink(whole);
        let compiled: ExprFn<L> = match expr {
            Expr::IntConst(v) => constant(Value::Int(*v)),
            Expr::FloatConst(v) => constant(Value::Float(*v)),
            Expr::ByteConst(v) => constant(Value::Byte(*v)),
            Expr::IntConstByte(v) => constant(Value::Int(i32::from(*v))),
            Expr::IntZero => constant(Value::Int(0)),
            Expr::IntOne => constant(Value::Int(1)),
            Expr::True => constant(Value::Bool(true)),
            Expr::False => constant(Value::Bool(false)),
            Expr::StringConst(v) | Expr::UnicodeStringConst(v) => constant(Value::Str(v.as_str().into())),
            Expr::VectorConst(v) => constant(Value::Vector(Vector::new(v[0], v[1], v[2]))),
            Expr::RotationConst(v) => constant(Value::Rotator(Rotator::new(v[0], v[1], v[2]))),
            Expr::NoObject => constant(Value::Object(None)),
            Expr::SelfObject => expr_fn(|_, _, frame, _| Ok(Value::Object(frame.this))),
            Expr::DelegateProperty(name) => {
                let name = *name;
                expr_fn(move |_, vm, frame, context| {
                    let function = vm.package_name(frame.function.package, name);
                    let object = context.filter(|_| function != crate::NameId::NONE);
                    Ok(Value::Delegate { object, function })
                })
            }
            Expr::BoolVariable(inner) | Expr::Skip { value: inner, .. } | Expr::EatString(inner) => return self.expr(inner),
            Expr::StructMember { member, value } if !is_place(value) => {
                let (member, value) = (*member, self.expr(value));
                expr_fn(move |code, vm, frame, context| {
                    let index = vm.linked_member_index(frame, link, member)?;
                    Ok(match code.eval(value, vm, frame, context)? {
                        Value::Struct(members) => members.get(index).cloned().unwrap_or(Value::Int(0)),
                        Value::Vector(v) => <[f32; 3]>::from(v).get(index).map_or(Value::Int(0), |&c| Value::Float(c)),
                        Value::Rotator(r) => <[i32; 3]>::from(r).get(index).map_or(Value::Int(0), |&c| Value::Int(c)),
                        _ => Value::Int(0),
                    })
                })
            }
            Expr::NameConst(name) => {
                let name = *name;
                expr_fn(move |_, vm, frame, _| Ok(Value::Name(vm.name_const(frame, link, name))))
            }
            Expr::ObjectConst(reference) => object_literal(*reference),
            Expr::LocalVariable(_) => {
                let place = self.place(whole);
                expr_fn(move |code, vm, frame, context| match linked(frame, link) {
                    Some(index) => Ok(vm.for_script(vm.read_local(frame, index as usize))),
                    None => {
                        let value = code.read_at(place, vm, frame, context)?;
                        Ok(vm.for_script(value))
                    }
                })
            }
            Expr::InstanceVariable(_) => {
                let place = self.place(whole);
                expr_fn(move |code, vm, frame, context| {
                    if let Some(object) = context
                        && let Some(class) = vm.store.object(object).class
                        && let Some(Some(index)) = linked(frame, link).and_then(|value| member_of_link(value, class))
                    {
                        return Ok(vm.for_script(vm.read_instance(object, class, index)));
                    }
                    let value = code.read_at(place, vm, frame, context)?;
                    Ok(vm.for_script(value))
                })
            }
            Expr::DefaultVariable(_) | Expr::ArrayElement { .. } | Expr::DynArrayElement { .. } | Expr::StructMember { .. } => {
                let place = self.place(whole);
                expr_fn(move |code, vm, frame, context| code.read_at(place, vm, frame, context))
            }
            Expr::DynArrayLength(array) if is_place(array) => {
                let array = self.place(array);
                expr_fn(move |code, vm, frame, context| {
                    Ok(match code.place_at(array, vm, frame, context)? {
                        Target::Place(place) => Value::Int(vm.array_len(frame, &place) as i32),
                        Target::Constant(Value::Array(elements)) => Value::Int(elements.len() as i32),
                        _ => Value::Int(0),
                    })
                })
            }
            Expr::DynArrayLength(array) => {
                let array = self.expr(array);
                expr_fn(move |code, vm, frame, context| {
                    Ok(match code.eval(array, vm, frame, context)? {
                        Value::Array(elements) => Value::Int(elements.len() as i32),
                        _ => Value::Int(0),
                    })
                })
            }
            Expr::New { outer, name, flags, class } => {
                let given = |code: &mut Self, expr: &Expr| (!matches!(expr, Expr::Nothing)).then(|| code.expr(expr));
                let (outer, name, flags, class) = (given(self, outer), given(self, name), given(self, flags), self.expr(class));
                expr_fn(move |code, vm, frame, context| {
                    let outer = outer.map(|outer| code.eval(outer, vm, frame, context)).transpose()?;
                    let name = name.map(|name| code.eval(name, vm, frame, context)).transpose()?;
                    let flags = flags.map(|flags| code.eval(flags, vm, frame, context)).transpose()?.as_ref().map_or(0, int);
                    let class = code.eval(class, vm, frame, context)?;
                    vm.new_from(outer, name, flags, class)
                })
            }
            Expr::StructCmpEq { left, right, .. } | Expr::StructCmpNe { left, right, .. } => {
                let (left, right, equal) = (self.expr(left), self.expr(right), matches!(expr, Expr::StructCmpEq { .. }));
                expr_fn(move |code, vm, frame, context| {
                    Ok(Value::Bool(super::same_value(&code.eval(left, vm, frame, context)?, &code.eval(right, vm, frame, context)?) == equal))
                })
            }
            Expr::Context { object, member, skip, member_size, .. } | Expr::ClassContext { object, member, skip, member_size, .. } => {
                let receiver = Receiver { object: self.expr(object), skip: *skip, member_size: *member_size };
                let empty = EmptyResult::of(member);
                let member = self.expr(member);
                Box::new(move |code, vm, frame, context| match code.receiver(receiver, vm, frame, context)? {
                    Some(object) => code.result_at(member, vm, frame, Some(object)),
                    None => Ok(Some(empty.value(vm, frame.function.package))),
                })
            }
            Expr::PrimitiveCast { .. } | Expr::MetaCast { .. } | Expr::DynamicCast { .. } => self.cast_expr(whole),
            Expr::Call { callee, args } => self.call(*callee, args, link),
            _ => unsupported(expr),
        };
        self.exprs.push(compiled);
        self.exprs.len() - 1
    }

    fn cast_expr(&mut self, whole: &Expr) -> ExprFn<L> {
        let (expr, link) = unlink(whole);
        match expr {
            Expr::PrimitiveCast { kind, value } => {
                let (to, value) = (PrimCast::of(*kind), self.expr(value));
                expr_fn(move |code, vm, frame, context| {
                    let value = code.eval(value, vm, frame, context)?;
                    cast(vm, to, value)
                })
            }
            Expr::MetaCast { class, value } => {
                let (class, value) = (*class, self.expr(value));
                expr_fn(move |code, vm, frame, context| {
                    let value = code.eval(value, vm, frame, context)?;
                    vm.meta_cast(frame, link, class, value)
                })
            }
            Expr::DynamicCast { class, value } => {
                let (class, value) = (*class, self.expr(value));
                expr_fn(move |code, vm, frame, context| {
                    let value = code.eval(value, vm, frame, context)?;
                    Ok(vm.dynamic_cast(frame, link, class, value))
                })
            }
            _ => unsupported(expr),
        }
    }

    fn place(&mut self, whole: &Expr) -> usize {
        let (expr, link) = unlink(whole);
        let compiled = match expr {
            Expr::BoolVariable(inner) => return self.place(inner),
            Expr::LocalVariable(_) => {
                let whole = whole.clone();
                place_fn(move |_, vm, frame, context| match linked(frame, link) {
                    Some(index) => Ok(vm.local_target(frame, index as usize)),
                    None => vm.place(frame, &whole, context),
                })
            }
            Expr::InstanceVariable(_) => {
                let whole = whole.clone();
                place_fn(move |_, vm, frame, context| {
                    if let Some(object) = context
                        && let Some(class) = vm.store.object(object).class
                        && let Some(Some(index)) = linked(frame, link).and_then(|value| member_of_link(value, class))
                    {
                        return Ok(vm.instance_target(object, class, index));
                    }
                    vm.place(frame, &whole, context)
                })
            }
            Expr::ArrayElement { index, array } | Expr::DynArrayElement { index, array } => {
                let (index, array) = (self.expr(index), self.place(array));
                place_fn(move |code, vm, frame, context| {
                    let this = frame.this;
                    let element = int(&code.eval(index, vm, frame, this)?);
                    Ok(match code.place_at(array, vm, frame, context)? {
                        Target::Place(place) => vm.element(place, element),
                        _ => Target::Nowhere,
                    })
                })
            }
            Expr::StructMember { member, value } => {
                let (member, value) = (*member, self.place(value));
                place_fn(move |code, vm, frame, context| {
                    let index = vm.linked_member_index(frame, link, member)?;
                    let target = code.place_at(value, vm, frame, context)?;
                    Ok(vm.struct_member_target(target, index))
                })
            }
            Expr::Context { object, member, skip, member_size, .. } | Expr::ClassContext { object, member, skip, member_size, .. } => {
                let receiver = Receiver { object: self.expr(object), skip: *skip, member_size: *member_size };
                let member = self.place(member);
                place_fn(move |code, vm, frame, context| match code.receiver(receiver, vm, frame, context)? {
                    Some(object) => code.place_at(member, vm, frame, Some(object)),
                    None => Ok(Target::Nowhere),
                })
            }
            _ => place_fallback(whole),
        };
        self.places.push(compiled);
        self.places.len() - 1
    }

    fn arguments(&mut self, args: &[Expr]) -> (Vec<Arg>, bool) {
        let skip = matches!(args, [_, Expr::Skip { .. }]);
        let args = args.iter().map(|arg| Arg {
            value: (skip || !matches!(arg, Expr::Nothing)).then(|| self.expr(arg)),
            place: (!skip && is_place(arg)).then(|| self.place(arg)),
        }).collect();
        (args, skip)
    }

    fn call(&mut self, callee: Callee, args: &[Expr], link: Option<u32>) -> ExprFn<L> {
        let (args, skip) = self.arguments(args);
        let site = Site { args, skip };
        match callee {
            Callee::Delegate { property, name } => Box::new(move |code, vm, frame, context| {
                let (receiver, function) = vm.delegate_target(frame, context, property, name)?;
                let class = vm.context_class(Some(receiver))?.unwrap_or(frame.class);
                code.invoke(&site, &function, vm, frame, Some(receiver), class)
            }),
            Callee::Native(_) | Callee::Final(_) => {
                let resolved = OnceLock::new();
                Box::new(move |code, vm, frame, context| {
                    let class = vm.context_class(context)?.unwrap_or(frame.class);
                    let function = match resolved.get() {
                        Some(function) => function,
                        None => {
                            let function = vm.call_target(frame, callee, None, class, link)?;
                            resolved.get_or_init(|| function)
                        }
                    };
                    code.invoke(&site, function, vm, frame, context, class)
                })
            }
            Callee::Virtual(_) | Callee::Global(_) => {
                self.has_named_calls = true;
                let ways = Ways::new();
                Box::new(move |code, vm, frame, context| {
                    if vm.call_on_stub(frame, callee, context) {
                        return Ok(Some(Value::Int(0)));
                    }
                    let class = vm.context_class(context)?.unwrap_or(frame.class);
                    let (receiver, key) = vm.dispatch_key(callee, context, class);
                    let cached = key.and_then(|key| vm.script.lookups.function_table.get(ways.get(key)?));
                    let function = match cached {
                        Some(function) => Arc::clone(function),
                        None => {
                            let function = vm.call_target(frame, callee, receiver, class, link)?;
                            if let Some(key) = key {
                                ways.put(key, &function);
                            }
                            function
                        }
                    };
                    code.invoke(&site, &function, vm, frame, context, class)
                })
            }
        }
    }

    fn invoke(
        &self,
        site: &Site,
        function: &Arc<Function>,
        vm: &mut Vm<L>,
        frame: &mut Frame,
        context: Option<ObjectId>,
        class: ClassId,
    ) -> Result<Option<Value>, Error> {
        if site.skip {
            return self.run_skip(site, function, vm, frame, context, class).map(Some);
        }
        let result = vm.call_with(frame, function, &SiteArgs { code: self, site }, context, class)?;
        Ok(if function.is_native() { result } else { result.or(Some(Value::Int(0))) })
    }

    fn run_skip(
        &self,
        site: &Site,
        function: &Arc<Function>,
        vm: &mut Vm<L>,
        frame: &mut Frame,
        context: Option<ObjectId>,
        class: ClassId,
    ) -> Result<Value, Error> {
        let this = frame.this;
        let [Arg { value: Some(first), .. }, Arg { value: Some(second), .. }] = site.args[..] else { return Ok(Value::Int(0)) };
        let first = truthy(&self.eval(first, vm, frame, this)?);
        match function.native_id {
            Some(Native::AndAnd_BoolBool) if !first => return Ok(Value::Bool(false)),
            Some(Native::OrOr_BoolBool) if first => return Ok(Value::Bool(true)),
            _ => {}
        }
        let second = self.eval(second, vm, frame, this)?;
        if function.is_logical() && vm.in_place_ok() {
            return Ok(Value::Bool(truthy(&second)));
        }
        Ok(vm.call(function, context, class, [Value::Bool(first), second])?.unwrap_or(Value::Int(0)))
    }
}

pub(super) struct SiteArgs<'a, L> {
    code: &'a Code<L>,
    site: &'a Site,
}

impl<L: LoaderRef> SiteArgs<'_, L> {
    pub(super) fn len(&self) -> usize {
        self.site.args.len()
    }

    pub(super) fn value(&self, vm: &mut Vm<L>, frame: &mut Frame, position: usize) -> Result<Option<Value>, Error> {
        let this = frame.this;
        self.site.args[position].value.map(|value| self.code.eval(value, vm, frame, this)).transpose()
    }

    pub(super) fn target(&self, vm: &mut Vm<L>, frame: &mut Frame, position: usize) -> Result<Option<Target>, Error> {
        let this = frame.this;
        self.site.args[position].place.map(|place| self.code.place_at(place, vm, frame, this)).transpose()
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn invalidate_named_calls(&mut self) {
        self.script.lookups.functions.clear();
        for slot in &mut self.compiled {
            if slot.as_ref().is_some_and(|code| code.has_named_calls) {
                *slot = None;
            }
        }
    }

    pub(crate) fn compiled(&mut self, function: &Function) -> Arc<Code<L>> {
        let index = function.index as usize;
        if self.compiled.len() <= index {
            self.compiled.resize_with(index + 1, || None);
        }
        Arc::clone(self.compiled[index].get_or_insert_with(|| Arc::new(Code::of(&function.statements))))
    }

    fn read_local(&self, frame: &Frame, index: usize) -> Value {
        let memory = &self.store.memory;
        memory.get(frame.function.mem).fields.get(index).map_or(Value::Int(0), |field| memory.read_field(field, &frame.locals))
    }

    fn read_instance(&self, object: ObjectId, class: ClassId, index: usize) -> Value {
        let memory = &self.store.memory;
        memory.get(self.store.class(class).mem).fields.get(index).map_or(Value::Int(0), |field| memory.read_field(field, self.store.object(object).mem()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statement(expr: Expr) -> Statement {
        Statement { offset: 0, expr }
    }

    #[test]
    fn one_closure_per_statement_and_shared_tables() {
        let statements = [
            statement(Expr::Let { target: Box::new(Expr::LocalVariable(1)), value: Box::new(Expr::IntOne) }),
            statement(Expr::JumpIfNot { target: 0, condition: Box::new(Expr::True) }),
            statement(Expr::Switch { size: 4, value: Box::new(Expr::IntZero) }),
            statement(Expr::Return(Box::new(Expr::Nothing))),
        ];
        let code = Code::<&crate::Loader>::of(&statements);
        assert_eq!(code.statements.len(), statements.len());
        assert_eq!(code.exprs.len(), 3);
        assert_eq!(code.places.len(), 1);
    }

    #[test]
    fn case_compiles_its_value_and_default_none() {
        let statements = [
            statement(Expr::Case { next: 8, value: Some(Box::new(Expr::IntOne)) }),
            statement(Expr::Case { next: 0xFFFF, value: None }),
        ];
        let code = Code::<&crate::Loader>::of(&statements);
        assert_eq!(code.statements.len(), 2);
        assert_eq!(code.exprs.len(), 1);
    }

    #[test]
    fn casts_compile_their_value() {
        let mut code = Code::<&crate::Loader>::of(&[]);
        code.expr(&Expr::DynamicCast { class: 3, value: Box::new(Expr::SelfObject) });
        code.expr(&Expr::Linked { link: 0, expr: Box::new(Expr::MetaCast { class: 3, value: Box::new(Expr::NoObject) }) });
        code.expr(&Expr::PrimitiveCast { kind: 0x39, value: Box::new(Expr::IntOne) });
        assert_eq!(code.exprs.len(), 6, "three casts and their three values");
    }

    #[test]
    fn script_calls_compile_values_and_variable_places() {
        let call = Expr::Call {
            callee: Callee::Virtual(5),
            args: vec![Expr::LocalVariable(0), Expr::Nothing, Expr::IntOne],
        };
        let mut code = Code::<&crate::Loader>::of(&[]);
        code.expr(&Expr::Linked { link: 0, expr: Box::new(call) });
        assert_eq!(code.exprs.len(), 3);
        assert_eq!(code.places.len(), 2);
    }

    #[test]
    fn logical_operators_and_delegates_compile_their_operands() {
        let and = Expr::Call {
            callee: Callee::Final(7),
            args: vec![Expr::True, Expr::Skip { size: 1, value: Box::new(Expr::False) }],
        };
        let delegate = Expr::Call { callee: Callee::Delegate { property: 1, name: 2 }, args: vec![Expr::IntOne] };
        let mut code = Code::<&crate::Loader>::of(&[]);
        code.expr(&Expr::Linked { link: 0, expr: Box::new(and) });
        code.expr(&delegate);
        assert_eq!(code.exprs.len(), 5);
        assert!(code.places.is_empty());
    }

    #[test]
    fn wrappers_compile_to_their_inner_node() {
        let mut code = Code::<&crate::Loader>::of(&[]);
        let inner = code.expr(&Expr::BoolVariable(Box::new(Expr::IntOne)));
        assert_eq!(inner, 0);
        assert_eq!(code.exprs.len(), 1);
    }

    #[test]
    fn delegate_bytecode_binds_rebinds_and_clears_a_deleted_listener() {
        use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Thing", None);
        package.property(class, "bDeleteMe", PropertyType::Bool, 0);
        let fallback = package.function(class, "OnPick", 0);
        package.script(fallback, Script::new().token(Token::Return).token(Token::IntZero));
        let callback = package.function(class, "Pick", 0);
        let value = package.int_property(class, "Number", 0);
        package.script(callback, Script::new().token(Token::Return).token(Token::InstanceVariable).object(value));
        let delegate = package.delegate_property(class, "Listener", fallback);
        let invoke = package.function(class, "Invoke", 0);
        let name = package.name("OnPick") as i32;
        package.script(invoke, Script::new().token(Token::Return).token(Token::DelegateFunction).object(delegate).object(name).token(Token::EndFunctionParms));
        let bind = package.function(class, "Bind", 0);
        let pick = package.name("Pick") as i32;
        package.script(bind, Script::new().token(Token::LetDelegate).token(Token::InstanceVariable).object(delegate).token(Token::DelegateProperty).object(pick));
        let dir = package.write_to_temp("delegate-dispatch").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Thing").unwrap();
        let owner = vm.new_object(class, None);
        let listener = vm.new_object(class, None);
        let bind = vm.find_function(class, "Bind").unwrap().unwrap();
        let invoke = vm.find_function(class, "Invoke").unwrap().unwrap();
        assert!(vm.store.set(owner, "Number", Value::Int(7)));
        assert!(vm.store.set(listener, "Number", Value::Int(42)));
        assert_eq!(vm.call(&invoke, Some(owner), class, []).unwrap(), Some(Value::Int(0)));
        vm.call(&bind, Some(owner), class, []).unwrap();
        assert_eq!(vm.call(&invoke, Some(owner), class, []).unwrap(), Some(Value::Int(7)));
        let function = vm.intern("Pick");
        assert!(vm.store.set(owner, "Listener", Value::Delegate { object: Some(listener), function }));
        assert_eq!(vm.call(&invoke, Some(owner), class, []).unwrap(), Some(Value::Int(42)));
        assert!(vm.store.set(listener, "bDeleteMe", Value::Bool(true)));
        assert_eq!(vm.call(&invoke, Some(owner), class, []).unwrap(), Some(Value::Int(0)));
        assert_eq!(vm.store.get(owner, "Listener"), Some(Value::Delegate { object: None, function: crate::NameId::NONE }));
    }

    #[test]
    fn an_object_literal_answers_as_the_constant_map_and_asks_it_again_after_travel() {
        use p2_test_package::{PackageBuilder, Script, token::Token};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Thing", None);
        let pick = package.function(class, "Pick", 0);
        package.script(pick, Script::new().token(Token::Return).token(Token::ObjectConst).object(class));
        let dir = package.write_to_temp("object-literal").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Thing").unwrap();
        let thing = vm.new_object(class, None);
        let function = vm.find_function(class, "Pick").unwrap().unwrap();
        let first = vm.call(&function, Some(thing), class, []).unwrap();
        let key = *vm.script.lookups.object_consts.keys().next().unwrap();
        assert_eq!(first, Some(Value::Object(Some(vm.script.lookups.object_consts[&key]))));
        assert_eq!(vm.call(&function, Some(thing), class, []).unwrap(), first);

        vm.script.lookups.object_consts.clear();
        vm.script.lookups.object_const_generation += 1;
        vm.script.lookups.object_consts.insert(key, thing);
        assert_eq!(vm.call(&function, Some(thing), class, []).unwrap(), Some(Value::Object(Some(thing))));
    }

    #[test]
    fn native_calls_compile_their_operands_linked_or_not() {
        let call = Expr::Call { callee: Callee::Native(0x90), args: vec![Expr::IntOne, Expr::IntZero] };
        let mut code = Code::<&crate::Loader>::of(&[]);
        code.expr(&call);
        assert_eq!(code.exprs.len(), 3);
        code.expr(&Expr::Linked { link: 0, expr: Box::new(call) });
        assert_eq!(code.exprs.len(), 6);
    }
}
