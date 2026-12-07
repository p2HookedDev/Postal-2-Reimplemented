use std::sync::Arc;
use std::time::{Duration, Instant};

use p2_package::{Loader, PackageId};
use p2_script::flags::FUNC_EVENT;
use rustc_hash::FxHashMap;

use crate::interp::Function;
use crate::{LoaderRef, ObjectId, Value, Vm};

const SLOW: Duration = Duration::from_micros(50);
const CALLERS: usize = 4;
const SLICE_CAP: usize = 100_000;
const CALL_CAP: usize = 20_000;
/// A logged function is counted, no longer logged, once it has run more than this many times a frame on average.
const STEADY_PER_FRAME: u32 = 2;
const STEADY_START: u32 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptTracing {
    Off,
    On,
}

#[derive(Debug, Clone)]
pub struct Slice {
    pub name: Arc<str>,
    pub start: Instant,
    pub end: Instant,
}

#[derive(Debug, Clone)]
pub struct LoggedCall {
    pub at: Instant,
    pub took: Duration,
    pub depth: u32,
    pub function: Arc<str>,
    pub object: String,
    pub args: String,
    pub callers: String,
}

#[derive(Debug, Default)]
pub struct ScriptFrame {
    pub slices: Vec<Slice>,
    pub calls: Vec<LoggedCall>,
    pub unlogged: Vec<(Arc<str>, u32)>,
}

struct Open {
    name: Arc<str>,
    start: Instant,
    logged: Option<usize>,
}

#[derive(Default)]
pub(crate) struct ScriptTrace {
    names: FxHashMap<(PackageId, usize), Arc<str>>,
    counts: FxHashMap<(PackageId, usize), u32>,
    frames: u32,
    stack: Vec<Open>,
    frame: ScriptFrame,
    unlogged: FxHashMap<Arc<str>, u32>,
}

fn steady(calls: u32, frames: u32) -> bool {
    calls > STEADY_START + STEADY_PER_FRAME * frames
}

pub(crate) fn function_label(loader: &Loader, package: PackageId, export: usize) -> String {
    let pkg = &loader.package(package).package;
    let entry = &pkg.exports[export];
    let outer = pkg.object_name(entry.package_index).unwrap_or_default();
    format!("{outer}.{}", pkg.name(entry.object_name))
}

impl<L: LoaderRef> Vm<L> {
    pub fn trace_scripts(&mut self, tracing: ScriptTracing) {
        match (tracing, self.diagnostics.script_trace.is_some()) {
            (ScriptTracing::On, false) => self.diagnostics.script_trace = Some(ScriptTrace::default()),
            (ScriptTracing::Off, true) => self.diagnostics.script_trace = None,
            _ => {}
        }
    }

    pub fn take_script_frame(&mut self) -> Option<ScriptFrame> {
        let trace = self.diagnostics.script_trace.as_mut()?;
        trace.frames += 1;
        trace.stack.clear();
        let mut frame = std::mem::take(&mut trace.frame);
        frame.unlogged = trace.unlogged.drain().collect();
        Some(frame)
    }

    /// Returns whether the call was pushed, to be closed by `trace_exit`.
    pub(crate) fn trace_enter(&mut self, function: &Function, this: Option<ObjectId>, arg: impl Fn(&Self, usize, usize) -> Value) -> bool {
        let depth = self.script.script_depth;
        let Some(trace) = self.diagnostics.script_trace.as_mut() else { return false };
        let key = (function.package, function.export);
        let name = trace.names.entry(key).or_insert_with(|| function_label(&self.loader, key.0, key.1).into()).clone();
        let wanted = function.flags & FUNC_EVENT != 0 || depth == 0;
        let mut log = false;
        if wanted {
            let count = trace.counts.entry(key).or_default();
            *count += 1;
            log = !steady(*count, trace.frames) && trace.frame.calls.len() < CALL_CAP;
            if !log {
                *trace.unlogged.entry(name.clone()).or_default() += 1;
            }
        }
        let callers = if log { trace.stack.iter().rev().take(CALLERS).map(|open| &*open.name).collect::<Vec<_>>().join(" < ") } else { String::new() };
        let call = log.then(|| LoggedCall {
            at: Instant::now(),
            took: Duration::ZERO,
            depth,
            function: name.clone(),
            object: this.map_or_else(String::new, |object| self.store.object(object).path.clone()),
            args: self.args_text(function, &arg),
            callers,
        });
        let Some(trace) = self.diagnostics.script_trace.as_mut() else { return false };
        let logged = call.map(|call| {
            trace.frame.calls.push(call);
            trace.frame.calls.len() - 1
        });
        trace.stack.push(Open { name, start: Instant::now(), logged });
        true
    }

    pub(crate) fn trace_exit(&mut self, pushed: bool) {
        let Some(trace) = self.diagnostics.script_trace.as_mut().filter(|_| pushed) else { return };
        let Some(open) = trace.stack.pop() else { return };
        let end = Instant::now();
        let took = end - open.start;
        if let Some(call) = open.logged.and_then(|index| trace.frame.calls.get_mut(index)) {
            call.took = took;
        }
        if took >= SLOW && trace.frame.slices.len() < SLICE_CAP {
            trace.frame.slices.push(Slice { name: open.name, start: open.start, end });
        }
    }

    pub(crate) fn trace_phase(&mut self, name: &str, start: Instant) {
        if let Some(trace) = self.diagnostics.script_trace.as_mut() {
            trace.frame.slices.push(Slice { name: name.into(), start, end: Instant::now() });
        }
    }

    fn args_text(&self, function: &Function, arg: &impl Fn(&Self, usize, usize) -> Value) -> String {
        let properties = &function.layout.properties;
        function
            .params
            .iter()
            .enumerate()
            .map(|(k, &index)| format!("{}={}", properties.get(index).map_or("?", |field| &*field.name), self.trace_value(&arg(self, k, index))))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn trace_value(&self, value: &Value) -> String {
        match value {
            Value::Float(value) => format!("{value}"),
            Value::Vector(v) => format!("({:.1}, {:.1}, {:.1})", v.x, v.y, v.z),
            Value::Rotator(r) => format!("({}, {}, {})", r.pitch, r.yaw, r.roll),
            Value::Struct(members) => format!("({})", members.iter().map(|member| self.trace_value(member)).collect::<Vec<_>>().join(", ")),
            Value::Array(items) => format!("[{} items]", items.len()),
            Value::Delegate { object, function } => format!("{}.{}", self.trace_value(&Value::Object(*object)), self.store.name(*function)),
            Value::Str(text) => format!("\"{text}\""),
            _ => self.value_text(value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_function_run_more_than_twice_a_frame_turns_steady() {
        assert!(!steady(60, 0));
        assert!(steady(61, 0));
        assert!(!steady(80, 10));
        assert!(steady(2 * 1000 + 61, 1000));
    }

    #[test]
    fn tick_phases_reach_the_frame_only_while_tracing() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.trace_phase("phase", Instant::now());
        assert!(vm.take_script_frame().is_none());
        vm.trace_scripts(ScriptTracing::On);
        vm.trace_phase("phase", Instant::now());
        let frame = vm.take_script_frame().unwrap();
        assert_eq!(frame.slices.iter().map(|slice| &*slice.name).collect::<Vec<_>>(), ["phase"]);
        assert!(vm.take_script_frame().unwrap().slices.is_empty());
        vm.trace_scripts(ScriptTracing::Off);
        assert!(vm.take_script_frame().is_none());
    }
}
