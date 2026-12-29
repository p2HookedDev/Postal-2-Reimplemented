use std::sync::Arc;
use p2_script::Type;
use crate::memory::{LayoutId, Mem, StructKind};
use crate::script_hooks::ScriptHook;
use crate::{ClassId, Error, ObjectId, LoaderRef, Value, Vm, natives};
use p2_script::flags::{FUNC_LATENT, FUNC_SINGULAR};
use super::{
    ARG_POOL, FRAME_POOL, Flow, Frame, Function, MAX_SCRIPT_DEPTH, Place,
    RECURSION_CHAIN, RUNAWAY, statement_at,
};

#[derive(Clone, Copy)]
enum Slot {
    Any,
    Number,
    Object,
    Vector,
}

impl Slot {
    fn fits(self, ty: &Type) -> bool {
        match self {
            Self::Any => true,
            Self::Number => matches!(ty, Type::Byte | Type::Int | Type::Float),
            Self::Object => matches!(ty, Type::Object | Type::Class),
            Self::Vector => matches!(ty, Type::Struct(layout) if matches!(StructKind::of(layout), StructKind::Vector)),
        }
    }
}

const TAKE_DAMAGE: [Slot; 5] = [Slot::Number, Slot::Object, Slot::Vector, Slot::Vector, Slot::Object];
const TRACE_HIT: [Slot; 4] = [Slot::Object, Slot::Object, Slot::Vector, Slot::Vector];
const FLUID_HIT: [Slot; 6] = [Slot::Any, Slot::Any, Slot::Any, Slot::Vector, Slot::Vector, Slot::Number];
const BODY_LOCATION: [Slot; 6] = [Slot::Any, Slot::Any, Slot::Vector, Slot::Any, Slot::Any, Slot::Any];
const GROUND_SPEED: [Slot; 1] = [Slot::Number];

fn hook_params<const N: usize>(function: &Function, hook: ScriptHook, slots: [Slot; N]) -> Option<[usize; N]> {
    if function.hook != Some(hook) {
        return None;
    }
    let params: [usize; N] = function.params.get(..N)?.try_into().ok()?;
    let layout = &function.layout.properties;
    params.iter().zip(slots).all(|(&index, slot)| layout.get(index).is_some_and(|field| slot.fits(&field.ty))).then_some(params)
}

impl<L: LoaderRef> Vm<L> {
    pub(super) fn report_missing_native(&mut self, function: &Function, name: &str) {
        self.diagnostics.missing_native(name);
        if self.diagnostics.reported_native_gaps.insert((function.package, function.export)) {
            let package = &self.loader.package(function.package).name;
            let label = crate::script_trace::function_label(&self.loader, function.package, function.export);
            let text = self.frame_text(&format!("unresolved native {package}.{label} (index {})", function.native));
            self.diagnostics.log.push(text);
        }
    }

    pub fn call(
        &mut self,
        function: &Arc<Function>,
        this: Option<ObjectId>,
        class: ClassId,
        args: impl IntoIterator<Item = Value>,
    ) -> Result<Option<Value>, Error> {
        if function.is_native() {
            let mut values = self.take_args();
            values.extend(args);
            let (value, params) = self.run(function, this, class, values, crate::interp::NativeOutputs::default())?;
            self.give_args(params);
            return Ok(value);
        }
        let mut locals = self.take_locals(function.mem);
        for (&index, value) in function.params.iter().zip(args) {
            let field = self.store.memory.get(function.mem).fields[index];
            self.store.memory.write_field(&field, &mut locals, value);
        }
        let (value, locals) = self.run_locals(function, this, class, locals)?;
        self.give_locals(locals);
        Ok(value)
    }

    pub(crate) fn run(
        &mut self,
        function: &Arc<Function>,
        this: Option<ObjectId>,
        class: ClassId,
        args: Vec<Value>,
        outputs: super::NativeOutputs<'_>,
    ) -> Result<(Option<Value>, Vec<Value>), Error> {
        self.run_with(
            function, this, class, args,
            |_, values, k, _| values.get(k).cloned().unwrap_or(Value::Object(None)),
            |vm, function, this, class, args| vm.run_values(function, this, class, args, outputs),
        )
    }

    pub(super) fn take_locals(&mut self, layout: LayoutId) -> Mem {
        let mut mem = self.script.frame_pool.pop().unwrap_or_else(|| {
            self.count(crate::profiling::Work::FrameAlloc);
            Mem::default()
        });
        self.store.memory.reset(layout, &mut mem);
        mem
    }

    pub(crate) fn give_locals(&mut self, mem: Mem) {
        if self.script.frame_pool.len() < FRAME_POOL {
            self.script.frame_pool.push(mem);
        }
    }

    pub(crate) fn take_args(&mut self) -> Vec<Value> {
        self.script.arg_pool.pop().unwrap_or_else(|| {
            self.count(crate::profiling::Work::ArgVector);
            Vec::new()
        })
    }

    pub(crate) fn give_args(&mut self, mut args: Vec<Value>) {
        if self.script.arg_pool.len() < ARG_POOL {
            args.clear();
            self.script.arg_pool.push(args);
        }
    }

    pub(super) fn give_outs(&mut self, mut outs: Vec<(usize, Place)>) {
        if outs.capacity() > 0 && self.script.out_pool.len() < ARG_POOL {
            outs.clear();
            self.script.out_pool.push(outs);
        }
    }

    pub(super) fn run_locals(&mut self, function: &Arc<Function>, this: Option<ObjectId>, class: ClassId, locals: Mem) -> Result<(Option<Value>, Mem), Error> {
        self.run_with(
            function,
            this,
            class,
            locals,
            |vm, locals, _, index| vm.store.memory.read_field(&vm.store.memory.get(function.mem).fields[index], locals),
            |vm, function, this, class, locals| {
                vm.count(crate::profiling::Work::ScriptCall);
                vm.interpret(function, this, class, locals)
            },
        )
    }

    fn run_with<A>(
        &mut self,
        function: &Arc<Function>,
        this: Option<ObjectId>,
        class: ClassId,
        args: A,
        hit_arg: impl Fn(&Self, &A, usize, usize) -> Value,
        run: impl FnOnce(&mut Self, &Arc<Function>, Option<ObjectId>, ClassId, A) -> Result<(Option<Value>, A), Error>,
    ) -> Result<(Option<Value>, A), Error> {
        if self.script.script_depth >= MAX_SCRIPT_DEPTH {
            return Err(Error::Recursion { calls: MAX_SCRIPT_DEPTH, chain: vec![function.object_name.clone()] });
        }
        let singular = function.flags & FUNC_SINGULAR != 0 && this.is_some() && !function.is_native();
        if singular && let Some(object) = this
            && !self.script.in_singular.insert(object)
        {
            return Ok((function.zero_return(), args));
        }
        let bolton = match function.hook {
            Some(ScriptHook::Bolton(hook)) => this.map(|object| (hook, object)),
            _ => None,
        };
        if let Some((hook, object)) = bolton {
            let momentum = function.params.get(1).map(|&index| hit_arg(&*self, &args, 1, index));
            self.bolton_before(hook, object, momentum)?;
        }
        let flash = match (function.hook, this) {
            (Some(ScriptHook::WeaponFlash), Some(weapon)) if function.params.is_empty() => self.player_flash_count(weapon).map(|before| (weapon, before)),
            _ => None,
        };
        let mut struck = None;
        if let Some(victim) = this
            && let Some(params) = hook_params(function, ScriptHook::TakeDamage, TAKE_DAMAGE)
        {
            let values: [Value; 5] = std::array::from_fn(|k| hit_arg(&*self, &args, k, params[k]));
            if !self.injuries.struck.contains(&victim) {
                self.hit_seen(victim, &values);
                self.bolton_struck(victim, &values)?;
            }
            self.injuries.struck.push(victim);
            struck = Some((victim, values));
        }
        if let Some(params) = hook_params(function, ScriptHook::ProcessTraceHit, TRACE_HIT) {
            let hit = std::array::from_fn(|k| hit_arg(&*self, &args, k, params[k]));
            self.bullet_hole(function, hit)?;
        }
        if let Some(feeder) = this
            && let Some(params) = hook_params(function, ScriptHook::FluidHit, FLUID_HIT)
        {
            let hit: [Value; 6] = std::array::from_fn(|k| hit_arg(&*self, &args, k, params[k]));
            self.fluid_hit_seen(feeder, &hit);
        }
        let body_at = hook_params(function, ScriptHook::BodyLocation, BODY_LOCATION).map(|params| (hit_arg(&*self, &args, 2, params[2]), params[5]));
        let surface = hook_params(function, ScriptHook::GroundSpeed, GROUND_SPEED).map(|[param]| hit_arg(&*self, &args, 0, param));
        let traced = self.trace_enter(function, this, |vm, k, index| hit_arg(vm, &args, k, index));
        self.script.script_depth += 1;
        let started = self.function_enter();
        let mut result = run(self, function, this, class, args);
        self.function_exit(function, started);
        self.trace_exit(traced);
        self.script.script_depth -= 1;
        if let Some((weapon, before)) = flash
            && result.is_ok() && !self.store.is_deleted(weapon)
            && self.store.read_or(weapon, crate::classes::Weapon::FlashCount, 0) != before
        {
            self.actor_fx.player_flash = Some(weapon);
        }
        if let (Some((at, headshot)), Some(victim), Ok((_, after))) = (&body_at, this, &result)
            && crate::interp::truthy(&hit_arg(&*self, after, 5, *headshot))
        {
            self.headshot_seen(victim, natives::vec3(Some(at)));
        }
        if singular && let Some(object) = this {
            self.script.in_singular.remove(&object);
        }
        if let Some((hook, object)) = bolton
            && let Err(e) = self.bolton_after(hook, object)
            && result.is_ok()
        {
            result = Err(e);
        }
        if let Some((victim, values)) = struck {
            self.injuries.struck.pop();
            if result.is_ok()
                && !self.injuries.struck.contains(&victim)
                && let Err(e) = self.injury_after_hit(victim, &values)
            {
                result = Err(e);
            }
        }
        if let (Some(surface), Some(pawn)) = (&surface, this)
            && result.is_ok()
            && let Err(e) = self.ground_grip(pawn, surface)
        {
            result = Err(e);
        }
        if let Err(Error::Recursion { chain, .. }) = &mut result
            && chain.len() <= RECURSION_CHAIN
        {
            chain.push(format!("{}.{}", self.store.name(self.store.class(class).name), function.object_name));
        }
        result
    }

    fn run_values(&mut self, function: &Arc<Function>, this: Option<ObjectId>, class: ClassId, mut args: Vec<Value>, outputs: super::NativeOutputs<'_>) -> Result<(Option<Value>, Vec<Value>), Error> {
        if let Some(op) = function.fast {
            return Ok((Some(self.operate(op, &mut args).unwrap_or(Value::Int(0))), args));
        }
        if function.is_native() {
            self.count(crate::profiling::Work::NativeCall);
            let value = match natives::call(self, natives::Source::Declared(function, outputs), this, &mut args) {
                Ok(value) => value,
                Err(Error::UnknownNative(name)) => {
                    self.report_missing_native(function, &name);
                    if function.flags & FUNC_LATENT != 0 && let Some(receiver) = this {
                        self.start_sleep(receiver, 0.0);
                    }
                    function.zero_return()
                }
                Err(e) => return Err(e),
            };
            return Ok((value, args));
        }
        self.count(crate::profiling::Work::ScriptCall);
        let mut locals = self.take_locals(function.mem);
        let fields = &self.store.memory.get(function.mem).fields;
        for (&index, value) in function.params.iter().zip(args.drain(..)) {
            self.store.memory.write_field(&fields[index], &mut locals, value);
        }
        let (value, locals) = self.interpret(function, this, class, locals)?;
        let fields = &self.store.memory.get(function.mem).fields;
        args.extend(function.params.iter().map(|&index| {
            if function.is_out(index) { self.store.memory.read_field(&fields[index], &locals) } else { Value::Map }
        }));
        self.give_locals(locals);
        Ok((value, args))
    }

    fn interpret(
        &mut self,
        function: &Arc<Function>,
        this: Option<ObjectId>,
        class: ClassId,
        locals: Mem,
    ) -> Result<(Option<Value>, Mem), Error> {
        let mut frame =
            Frame { function: Arc::clone(function), this, class, locals, switch: None, iterators: Vec::new(), pc: 0 };
        let (mut pc, mut steps) = (0, 0);
        let compiled = self.compiled(function);
        while pc < function.statements.len() {
            steps += 1;
            if steps > RUNAWAY {
                return Err(Error::Unsupported(format!("runaway loop in {}", frame.function.object_name)));
            }
            let flow = compiled.run(self, &mut frame, pc)?;
            match flow {
                Flow::Next => pc += 1,
                Flow::Goto(index) => pc = index,
                Flow::Jump(offset) => pc = statement_at(&frame.function.statements, offset)?,
                Flow::Return(value) => {
                    let value = value.or_else(|| self.return_slot(&frame));
                    return Ok((value, frame.locals));
                }
            }
        }
        Ok((self.return_slot(&frame), frame.locals))
    }

    fn return_slot(&self, frame: &Frame) -> Option<Value> {
        let index = frame.function.return_value?;
        let field = self.store.memory.get(frame.function.mem).fields.get(index)?;
        Some(self.store.memory.read_field(field, &frame.locals))
    }

    pub(crate) fn state_frame(&mut self, code: &Arc<Function>, object: ObjectId) -> Result<Frame, Error> {
        let class = self.store.object(object).class.ok_or_else(|| Error::Unsupported("state code of a stub".to_owned()))?;
        let locals = self.take_locals(code.mem);
        Ok(Frame { function: Arc::clone(code), this: Some(object), class, locals, switch: None, iterators: Vec::new(), pc: 0 })
    }
}

#[cfg(test)]
mod tests {
    use p2_script::flags::{CPF_OUT_PARM, CPF_PARM, CPF_RETURN_PARM, FUNC_NATIVE, FUNC_SINGULAR};
    use p2_test_package::{PackageBuilder, PropertyType};
    use crate::{Value, Vm};

    #[test]
    fn missing_native_reports_each_declaration_once_and_counts_every_call() {
        let mut package = PackageBuilder::new("Fixture");
        for name in ["First", "Second"] {
            let class = package.class(name, None);
            package.function(class, "Missing", FUNC_NATIVE);
        }
        let dir = package.write_to_temp("missing-native").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        for name in ["First", "Second"] {
            let class = vm.find_class("Fixture", name).unwrap();
            let function = vm.find_function(class, "Missing").unwrap().unwrap();
            let object = vm.new_object(class, None);
            for _ in 0..2 {
                assert_eq!(vm.call(&function, Some(object), class, []).unwrap(), None);
            }
            let expected = format!("unresolved native Fixture.{name}.Missing");
            assert_eq!(vm.diagnostics.log.iter().filter(|line| line.contains(&expected)).count(), 1);
        }
        assert_eq!(vm.diagnostics.missing_natives["Missing"], 4);
    }

    #[test]
    fn singular_never_blocks_a_native() {
        let mut package = PackageBuilder::new("Fixture");
        let thing = package.class("Thing", None);
        let min = package.function(thing, "Min", FUNC_NATIVE | FUNC_SINGULAR);
        for name in ["A", "B"] {
            package.property(min, name, PropertyType::Int, CPF_PARM);
        }
        package.property(min, "ReturnValue", PropertyType::Int, CPF_PARM | CPF_OUT_PARM | CPF_RETURN_PARM);
        let dir = package.write_to_temp("singular-native").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", "Thing").unwrap();
        let object = vm.new_object(class, None);
        let min = vm.find_function(class, "Min").unwrap().unwrap();
        vm.script.in_singular.insert(object);
        assert_eq!(vm.call(&min, Some(object), class, [Value::Int(3), Value::Int(5)]).unwrap(), Some(Value::Int(3)));
    }
}
