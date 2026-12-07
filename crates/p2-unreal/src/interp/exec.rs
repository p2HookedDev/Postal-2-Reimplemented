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
            if let Some(touching) = &mut iteration.touching {
                let Some(object) = touching.next(&self.store, &mut iteration.next) else { return self.end_iteration(code, frame, iteration, done) };
                break Value::Object(Some(object));
            }
            let Some(item) = iteration.items.get(iteration.next).cloned() else {
                if self.walk_spawned(iteration) {
                    continue;
                }
                return self.end_iteration(code, frame, iteration, done);
            };
            iteration.next += 1;
            match item {
                Value::Object(Some(object)) if self.store.is_deleted(object) => {}
                Value::Object(Some(object)) if iteration.sight.is_some_and(|sight| !sight.sees(self, object)) => {}
                Value::Object(Some(object)) if iteration.walk.as_ref().is_some_and(|walk| !natives::walk_admits(self, walk.native, walk.target, &walk.args, object)) => {}
                item => break item,
            }
        };
        // A hit actor destroyed by an earlier pass still runs the body, leaving the outs as they were.
        let gone = matches!(&item, Value::Struct(parts) if matches!(parts.first(), Some(&Value::Object(Some(actor))) if self.store.is_deleted(actor)));
        if gone || matches!(item, Value::Map) {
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

    /// Retail clears the loop variable before each step, so a loop that runs out leaves it at None.
    fn end_iteration(&mut self, code: &compile::Code<L>, frame: &mut Frame, iteration: &Iteration, done: Flow) -> Result<Flow, Error> {
        if let Some(out) = iteration.targets.get(1).copied().flatten() {
            code.write(out, self, frame, Value::Object(None))?;
        }
        Ok(done)
    }
}
