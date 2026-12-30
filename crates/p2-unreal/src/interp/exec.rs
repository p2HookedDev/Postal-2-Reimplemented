use crate::native_id::{Native, NativeGroup, group};
use crate::states::RunningState;
use crate::{Error, LoaderRef, ObjectId, Value, Vm, natives};
use super::{Flow, Frame, Function, Iteration, ListWalk, StepResult, compile, statement_at};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn exec_statement(&mut self, frame: &mut Frame, compiled: &compile::Code<L>, pc: usize, generation: u32) -> Result<StepResult, Error> {
        // A save can resume an executing state, but it cannot restore a live iterator.
        let running = frame.this.filter(|_| frame.iterators.is_empty()).map(|actor| RunningState {
            actor, generation, function: frame.function.index, pc, call_link: None,
        });
        let outer = std::mem::replace(&mut self.script.states.running, running);
        let flow = compiled.run(self, frame, pc);
        self.script.states.running = outer;
        let flow = flow?;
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
                NativeGroup::Iterator(native) => Ok(natives::iterate(self, native, target, values, ObjectId(0))),
                _ => Err(Error::unknown_native(native)),
            },
            None => Err(Error::UnknownNative(function.object_name.clone())),
        };
        match iterated {
            Ok(items) => Ok(items),
            Err(Error::UnknownNative(name)) => {
                self.report_missing_native(function, &name);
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
            // VisibleActors can omit both. The centre stays in slot two so a moving caller keeps its sight lines.
            values.resize(2, Value::Map);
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
        let items = natives::iterate(self, walk.native, walk.target, &walk.args, ObjectId(first_new));
        iteration.items.extend(items);
        iteration.next < iteration.items.len()
    }

    pub(super) fn advance(&mut self, frame: &mut Frame, mut iteration: Iteration) -> Flow {
        if iteration.clear_before_scan && let Some(place) = &iteration.targets[0] {
            self.write_place(frame, place, Value::Object(None));
        }
        let item = loop {
            if let Some(touching) = &mut iteration.touching {
                let Some(object) = touching.next(&self.store, &mut iteration.next) else { return self.end_iteration(frame, &iteration) };
                break Value::Object(Some(object));
            }
            let Some(item) = iteration.items.get(iteration.next).cloned() else {
                if self.walk_spawned(&mut iteration) {
                    continue;
                }
                return self.end_iteration(frame, &iteration);
            };
            iteration.next += 1;
            match item {
                Value::Object(Some(object)) if self.store.is_deleted(object) => {}
                Value::Object(Some(object)) if iteration.sight.is_some_and(|sight| !sight.sees(self, object)) => {}
                Value::Object(Some(object)) if iteration.walk.as_ref().is_some_and(|walk| !natives::walk_admits(self, walk.native, walk.target, &walk.args, object)) => {}
                item => break item,
            }
        };
        let gone = matches!(&item, Value::Struct(parts) if matches!(parts.first(), Some(&Value::Object(Some(actor))) if self.store.is_deleted(actor)));
        if !gone {
            match item {
                Value::Struct(parts) => {
                    for (place, value) in iteration.targets.iter().zip(parts) {
                        if let Some(place) = place {
                            self.write_place(frame, place, value);
                        }
                    }
                }
                Value::Map => {}
                item => {
                    if let Some(place) = &iteration.targets[0] {
                        self.write_place(frame, place, item);
                    }
                }
            }
        }
        let body = iteration.body;
        frame.iterators.push(iteration);
        Flow::Goto(body)
    }

    fn end_iteration(&mut self, frame: &mut Frame, iteration: &Iteration) -> Flow {
        if !iteration.clear_before_scan && let Some(place) = &iteration.targets[0] {
            self.write_place(frame, place, Value::Object(None));
        }
        Flow::Goto(iteration.end + 1)
    }
}
