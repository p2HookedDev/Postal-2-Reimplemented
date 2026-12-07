use std::sync::Arc;
use std::time::{Duration, Instant};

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

#[derive(Debug, Default, Clone, Copy)]
pub struct FunctionTime {
    pub calls: u64,
    pub total: Duration,
    pub own: Duration,
    pub native: bool,
}
