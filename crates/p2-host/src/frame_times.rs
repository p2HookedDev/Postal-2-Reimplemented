use std::time::{Duration, Instant};

use bevy::ecs::prelude::{ResMut, Resource};
use rustc_hash::FxHashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VmProfile {
    #[default]
    Off,
    Sampled,
    TickByClass,
    Work,
}

#[derive(Resource, Default)]
pub struct FrameTimes {
    pub totals: std::collections::BTreeMap<&'static str, Duration>,
    pub vm_totals: std::collections::BTreeMap<&'static str, Duration>,
    pub vm_profile: VmProfile,
    pub vm_parts: FxHashMap<String, Duration>,
    pub vm_reports: u64,
    pub vm_frames: u32,
    pub vm_steps: u32,
    pub vm_dropped: Duration,
    pub profiled_ticks: u32,
    pub(super) current: FrameParts,
    pub(super) slowest: Option<FrameParts>,
}

#[derive(Default, Clone, Debug)]
pub struct FrameParts {
    pub(super) started: Option<Instant>,
    pub length: Duration,
    pub main: Vec<(&'static str, Duration)>,
    pub vm: Vec<(&'static str, Duration)>,
    pub profile: Vec<(String, Duration)>,
}

pub(super) fn add_part(parts: &mut Vec<(&'static str, Duration)>, name: &'static str, time: Duration) {
    match parts.iter_mut().find(|(n, _)| *n == name) {
        Some((_, total)) => *total += time,
        None => parts.push((name, time)),
    }
}

impl FrameTimes {
    pub fn add(&mut self, name: &'static str, start: Instant) {
        self.add_between(name, start, Instant::now());
    }

    pub fn add_between(&mut self, name: &'static str, start: Instant, end: Instant) {
        let time = end - start;
        crate::trace_sink::record_span(crate::trace_sink::Lane::Work, name, start, end);
        *self.totals.entry(name).or_default() += time;
        add_part(&mut self.current.main, name, time);
    }

    pub fn span(&mut self, name: &'static str) -> Span<'_> {
        Span { times: self, name, start: Instant::now() }
    }

    pub fn add_vm(&mut self, parts: &mut Vec<(&'static str, Duration)>, profile: &mut FxHashMap<String, Duration>) {
        self.vm_reports = self.vm_reports.wrapping_add(1);
        self.vm_frames += 1;
        for (name, time) in parts.drain(..) {
            *self.vm_totals.entry(name).or_default() += time;
            add_part(&mut self.current.vm, name, time);
        }
        self.profiled_ticks += u32::from(!profile.is_empty());
        let mut sorted: Vec<(String, Duration)> = profile.drain().collect();
        for (part, time) in &sorted {
            match self.vm_parts.get_mut(part) {
                Some(total) => *total += *time,
                None => {
                    self.vm_parts.insert(part.clone(), *time);
                }
            }
        }
        sorted.sort_by(|(a, a_time), (b, b_time)| b_time.cmp(a_time).then_with(|| a.cmp(b)));
        self.current.profile = sorted;
    }

    pub fn end_frame(&mut self) {
        let now = Instant::now();
        let started = self.current.started.replace(now);
        let length = started.map(|started| now - started);
        if let Some(started) = started {
            crate::trace_sink::record_frame(started, now);
        }
        if let Some(length) = length
            && self.slowest.as_ref().is_none_or(|slowest| length > slowest.length)
        {
            let done = std::mem::replace(&mut self.current, FrameParts { started: Some(now), ..Default::default() });
            self.slowest = Some(FrameParts { started, length, ..done });
        } else {
            self.current.main.clear();
            self.current.vm.clear();
            self.current.profile.clear();
        }
    }

    pub fn take_slowest(&mut self) -> Option<FrameParts> {
        self.slowest.take()
    }
}

pub struct Span<'a> {
    times: &'a mut FrameTimes,
    name: &'static str,
    start: Instant,
}

impl Drop for Span<'_> {
    fn drop(&mut self) {
        self.times.add(self.name, self.start);
    }
}

pub fn end_frame(mut times: ResMut<FrameTimes>) {
    times.end_frame();
}

#[derive(Clone, Copy)]
pub enum MeshWrite {
    Strip,
    Beam,
    SpriteGrid,
    Fluid,
    ActorLight,
    TerrainLight,
    AirLiquid,
}

impl MeshWrite {
    pub const ALL: [Self; 7] = [Self::Strip, Self::Beam, Self::SpriteGrid, Self::Fluid, Self::ActorLight, Self::TerrainLight, Self::AirLiquid];

    pub fn label(self) -> &'static str {
        match self {
            Self::Strip => "strips",
            Self::Beam => "beams",
            Self::SpriteGrid => "sprite grids",
            Self::Fluid => "fluids",
            Self::ActorLight => "actor vertex light",
            Self::TerrainLight => "terrain light",
            Self::AirLiquid => "liquids in the air",
        }
    }
}

pub static MESH_WRITES: [std::sync::atomic::AtomicU32; MeshWrite::ALL.len()] = [const { std::sync::atomic::AtomicU32::new(0) }; MeshWrite::ALL.len()];

pub fn mesh_written(by: MeshWrite) {
    MESH_WRITES[by as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}
