use crate::native_id::{Native, NativeGroup, group};
use crate::{Error, LoaderRef, ObjectId, Value, Vm, natives};
use super::{Flow, Frame, Function, Iteration, ListWalk, StepResult, compile, statement_at};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn exec_statement(&mut self, frame: &mut Frame, compiled: &compile::Code<L>, pc: usize) -> Result<StepResult, Error> {
        let flow = compiled.run(self, frame, pc)?;
        Ok(match flow {
            Flow::Next => StepResult::Next,
            Flow::Goto(index) => StepResult::Goto(index),
            Flow::Jump(offset) => StepResult::Goto(statement_at(&frame.function.statements, offset)?),
            Flow::Return(_) => StepResult::End,
        })
    }

    pub(super) fn iterate_items(&mut self, function: &Function, target: Option<ObjectId>, values: &[Value]) -> Result<Vec<Value>, Error> {
        let iterated = match function.native_id {
            Some(native) => match native.group() {
                NativeGroup::Iterator(native) => Ok(natives::iterate(self, native, target, values)),
                _ => Err(Error::unknown_native(native)),
            },
            None => Err(Error::UnknownNative(function.object_name.clone())),
        };
        match iterated {
            Ok(items) => Ok(items),
            Err(Error::UnknownNative(name)) => {
                self.diagnostics.missing_native(&name);
                Ok(Vec::new())
            }
            Err(e) => Err(e),
        }
    }

    pub(super) fn list_walk(&self, native: Option<Native>, target: Option<ObjectId>, mut values: Vec<Value>, first_new: u32) -> Option<ListWalk> {
        let NativeGroup::Iterator(native) = native?.group() else { return None };
        if !natives::walks_actor_list(native) {
            return None;
        }
        if matches!(native, group::Iterator::RadiusActors | group::Iterator::VisibleActors)
            && !values.get(2).is_some_and(natives::is_struct_value)
            && let Some(target) = target
        {
            values.truncate(2);
            values.push(Value::Vector(self.store.vector(target, classes::Actor::Location)));
        }
        Some(ListWalk { native, target, args: values, first_new })
    }

    fn walk_spawned(&mut self, iteration: &mut Iteration) -> bool {
        let Some(walk) = &mut iteration.walk else { return false };
        let (first_new, made) = (walk.first_new, self.store.objects.len() as u32);
        if made == first_new {
            return false;
        }
        walk.first_new = made;
        let items = natives::iterate(self, walk.native, walk.target, &walk.args);
        iteration.items.extend(items.into_iter().filter(|item| matches!(item, &Value::Object(Some(o)) if o.0 >= first_new)));
        iteration.next < iteration.items.len()
    }

    pub(super) fn advance(&mut self, code: &compile::Code<L>, frame: &mut Frame, iteration: &mut Iteration, more: Flow, done: Flow) -> Result<Flow, Error> {
        let item = loop {
            let Some(item) = iteration.items.get(iteration.next).cloned() else {
                if self.walk_spawned(iteration) {
                    continue;
                }
                return Ok(done);
            };
            iteration.next += 1;
            if !matches!(item, Value::Object(Some(object)) if self.store.is_deleted(object)) {
                break item;
            }
        };
        if matches!(item, Value::Map) {
            return Ok(more);
        }
        let target = |position: usize| iteration.targets.get(position).copied().flatten();
        match item {
            Value::Struct(parts) if !iteration.outs.is_empty() => {
                let targets = std::iter::once(1).chain(iteration.outs.iter().copied()).filter_map(target);
                for (out, value) in targets.zip(parts) {
                    code.write(out, self, frame, value)?;
                }
            }
            item => {
                if let Some(out) = target(1) {
                    code.write(out, self, frame, item)?;
                }
            }
        }
        Ok(more)
    }
}
