use std::sync::Arc;
use p2_script::Callee;
use crate::{ClassId, Error, LoaderRef, NameId, ObjectId, Value, Vm};
use super::compile::SiteArgs;
use super::{Caller, Frame, Function, Place, SITE_FUNCTION_MASK, Target, linked, set_link, site_key};

impl<L: LoaderRef> Vm<L> {
    pub(super) fn call_on_stub(&mut self, frame: &Frame, callee: Callee, context: Option<ObjectId>) -> bool {
        if let (Callee::Virtual(name), Some(target)) = (callee, context)
            && self.store.object(target).class.is_none()
            && self.store.object(target).class_name != self.script.lookups.class_names.class
            && {
                self.load_stub(target);
                self.store.object(target).class.is_none()
            }
        {
            let key = (self.store.object(target).class_name, frame.function.package, name);
            let text = &*self.script.lookups.stub_calls.entry(key).or_insert_with(|| {
                format!("call on stub: {}.{}", self.store.name(key.0), self.loader.package(key.1).package.name(name))
            });
            if !self.diagnostics.missing_natives.contains_key(text) {
                self.diagnostics.log.push(text.to_owned());
            }
            self.diagnostics.missing_native(text);
            return true;
        }
        false
    }

    fn arg_value(&mut self, frame: &mut Frame, args: &SiteArgs<L>, position: usize, out: bool) -> Result<Option<(Value, Option<Place>)>, Error> {
        if out && let Some(target) = args.target(self, frame, position)? {
            return Ok(Some(self.out_arg(frame, target)));
        }
        Ok(args.value(self, frame, position)?.map(|value| (value, None)))
    }

    pub(super) fn call_with(
        &mut self,
        frame: &mut Frame,
        function: &Arc<Function>,
        args: &SiteArgs<L>,
        context: Option<ObjectId>,
        class: ClassId,
    ) -> Result<Option<Value>, Error> {
        let count = args.len();
        if let Some(op) = function.fast
            && count == function.params.len()
            && count <= 3
            && self.in_place_ok()
        {
            let mut values = [Value::Map, Value::Map, Value::Map];
            let mut out = None;
            for (position, value) in values[..count].iter_mut().enumerate() {
                let first_out = position == 0 && function.is_out(function.params[0]);
                if let Some((arg, place)) = self.arg_value(frame, args, position, first_out)? {
                    (*value, out) = (arg, out.or(place));
                }
            }
            let value = self.operate(op, &mut values[..count]).unwrap_or(Value::Int(0));
            if let Some(place) = out {
                self.write_place(frame, &place, std::mem::replace(&mut values[0], Value::Map));
            }
            return Ok(Some(value));
        }
        if !function.is_native() {
            return self.call_script(frame, function, context, class, args);
        }
        let mut values = self.take_args();
        let mut outs = self.script.out_pool.pop().unwrap_or_default();
        for (position, &param) in function.params.iter().take(count).enumerate() {
            let (value, place) = self.arg_value(frame, args, position, function.is_out(param))?.unwrap_or((Value::Map, None));
            if let Some(place) = place {
                outs.push((position, place));
            }
            values.push(value);
        }
        let statements = &frame.function.statements;
        let offset = statements.get(frame.pc + 1).or_else(|| statements.get(frame.pc)).map_or(0, |statement| statement.offset);
        let caller = Caller { this: frame.this, package: frame.function.package, export: frame.function.export, offset };
        let outer = self.script_caller.replace(caller);
        let result = self.run(function, context, class, values);
        self.script_caller = outer;
        let (value, mut params) = result?;
        for &(position, place) in outs.iter().rev() {
            if let Some(value) = params.get_mut(position) {
                self.write_place(frame, &place, std::mem::replace(value, Value::Map));
            }
        }
        self.give_args(params);
        self.give_outs(outs);
        Ok(value)
    }

    fn call_script(
        &mut self,
        frame: &mut Frame,
        function: &Arc<Function>,
        context: Option<ObjectId>,
        class: ClassId,
        args: &SiteArgs<L>,
    ) -> Result<Option<Value>, Error> {
        let mut locals = self.take_locals(function.mem);
        let mut outs = self.script.out_pool.pop().unwrap_or_default();
        for (position, &param) in function.params.iter().take(args.len()).enumerate() {
            let Some((value, place)) = self.arg_value(frame, args, position, function.is_out(param))? else { continue };
            if let Some(place) = place {
                outs.push((param, place));
            }
            let field = self.store.memory.get(function.mem).fields[param];
            self.store.memory.write_field(&field, &mut locals, value);
        }
        let probing = match (function.probe, context) {
            (Some(bit), Some(object)) => self.is_probing(object, bit)?,
            _ => true,
        };
        let (value, locals) = if probing { self.run_locals(function, context, class, locals)? } else { (function.zero_return(), locals) };
        for &(param, place) in outs.iter().rev() {
            let field = self.store.memory.get(function.mem).fields[param];
            let final_value = self.store.memory.read_field(&field, &locals);
            self.write_place(frame, &place, final_value);
        }
        self.give_outs(outs);
        self.give_locals(locals);
        Ok(value)
    }

    pub(super) fn out_arg(&self, frame: &Frame, target: Target) -> (Value, Option<Place>) {
        match target {
            Target::Place(place) => (self.read_place(frame, &place), self.readable(frame, &place).then_some(place)),
            Target::Constant(value) => (value, None),
            Target::Nowhere => (Value::Int(0), None),
        }
    }

    pub(super) fn delegate_target(
        &mut self,
        frame: &mut Frame,
        context: Option<ObjectId>,
        property: i32,
        name: usize,
    ) -> Result<(ObjectId, Arc<Function>), Error> {
        let owner = context.ok_or_else(|| Error::Unsupported("delegate without an object".to_owned()))?;
        let Target::Place(place) = self.place(frame, &p2_script::Expr::InstanceVariable(property), context)? else {
            return Err(Error::Unsupported("invalid delegate property".to_owned()));
        };
        let Value::Delegate { object, function } = self.read_place(frame, &place) else {
            return Err(Error::Unsupported("expected a delegate".to_owned()));
        };
        let (receiver, name) = match object {
            Some(target) if !self.store.is_deleted(target) => (target, function),
            _ => {
                if object.is_some() {
                    self.write_place(frame, &place, Value::Delegate { object: None, function: NameId::NONE });
                }
                (owner, self.package_name(frame.function.package, name))
            }
        };
        let function = self.find_object_function_id(receiver, name)?
            .ok_or_else(|| Error::Unsupported(format!("no delegate function {}", self.store.name(name))))?;
        Ok((receiver, function))
    }

    pub(super) fn call_target(
        &mut self,
        frame: &Frame,
        callee: Callee,
        context: Option<ObjectId>,
        class: ClassId,
        link: Option<u32>,
    ) -> Result<Arc<Function>, Error> {
        let package = frame.function.package;
        match callee {
            Callee::Native(index) => {
                if let Some(function) = linked(frame, link).and_then(|index| self.table_function(index)) {
                    return Ok(function);
                }
                let (package, export) = self.native_function(index).ok_or_else(|| Error::UnknownNative(format!("index {index}")))?;
                let function = self.load_function(package, export)?;
                set_link(frame, link, u64::from(function.index));
                Ok(function)
            }
            Callee::Virtual(name) | Callee::Global(name) => {
                let (receiver, key) = self.dispatch_key(callee, context, class);
                if let Some(key) = key
                    && let Some(value) = linked(frame, link)
                    && value & !SITE_FUNCTION_MASK == key
                    && let Some(function) = self.table_function(value & SITE_FUNCTION_MASK)
                {
                    return Ok(function);
                }
                let name = self.package_name(package, name);
                let found = match receiver {
                    Some(target) => self.find_object_function_id(target, name)?,
                    None => self.find_function_id(class, name)?,
                };
                let function = found.ok_or_else(|| Error::Unsupported(format!("no function {}", self.store.name(name))))?;
                if let Some(key) = key
                    && u64::from(function.index) < SITE_FUNCTION_MASK
                {
                    set_link(frame, link, key | u64::from(function.index));
                }
                Ok(function)
            }
            Callee::Final(reference) => {
                if let Some(function) = linked(frame, link).and_then(|index| self.table_function(index)) {
                    return Ok(function);
                }
                let (package, export) = self
                    .loader
                    .loaded_export(package, reference)
                    .ok_or_else(|| Error::Unsupported(format!("function reference {reference}")))?;
                let function = self.load_function(package, export)?;
                set_link(frame, link, u64::from(function.index));
                Ok(function)
            }
            Callee::Delegate { .. } => Err(Error::Unsupported("delegate as iterator".to_owned())),
        }
    }

    pub(super) fn dispatch_key(&self, callee: Callee, context: Option<ObjectId>, class: ClassId) -> (Option<ObjectId>, Option<u64>) {
        let receiver = match (callee, context) {
            (Callee::Virtual(_), Some(target)) if self.store.object(target).class.is_some() => Some(target),
            _ => None,
        };
        let state = receiver.map_or(0, |target| self.object_state_key(target));
        (receiver, site_key(class, state))
    }

    fn table_function(&self, index: u64) -> Option<Arc<Function>> {
        self.script.lookups.function_table.get(usize::try_from(index).ok()?).cloned()
    }
}
