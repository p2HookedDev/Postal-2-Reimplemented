use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bevy::ecs::error::Result;
use bevy::ecs::prelude::{Res, ResMut, Resource};
use bevy_egui::{EguiContexts, egui};
use p2_host::trace_sink::{self, LIVE_WINDOW};

use super::report::{Source, TraceReport};
use super::session_map;
use super::viewer::{self, SLOW_MS, ViewerState};
use crate::map::Session;

const REFRESH: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq)]
enum Flow {
    Running,
    Paused,
    /// Stopped by itself at a frame this many milliseconds long.
    Frozen(f32),
}

#[derive(Resource)]
pub(in crate::diagnostics) struct LiveView {
    pub(in crate::diagnostics) open: bool,
    flow: Flow,
    freeze_at_hitch: bool,
    newest: Option<Instant>,
    asked: Option<Instant>,
    building: bool,
    done: Arc<Mutex<Option<TraceReport>>>,
    report: Option<TraceReport>,
    viewer: ViewerState,
}

impl Default for LiveView {
    fn default() -> Self {
        Self {
            open: false,
            flow: Flow::Running,
            freeze_at_hitch: true,
            newest: None,
            asked: None,
            building: false,
            done: Arc::default(),
            report: None,
            viewer: ViewerState::default(),
        }
    }
}

/// Builds a report of the last moments a few times a second, off the main thread, unless paused.
pub(super) fn follow_live(mut live: ResMut<LiveView>, session: Option<Res<Session>>) {
    trace_sink::set_live(live.open);
    let live = &mut *live;
    if !live.open {
        (live.report, live.newest, live.flow) = (None, None, Flow::Running);
        return;
    }
    let finished = live.done.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(report) = finished {
        live.building = false;
        if live.flow == Flow::Running {
            let hitch = report.slowest_after(live.newest).filter(|&frame| live.freeze_at_hitch && report.frame_ms[frame] > SLOW_MS);
            if let Some(frame) = hitch {
                live.flow = Flow::Frozen(report.frame_ms[frame]);
                live.viewer.show_frame(frame);
            }
            live.newest = report.ended();
            live.report = Some(report);
            live.viewer.forget_lines();
        }
    }
    if live.flow != Flow::Running || live.building || live.asked.is_some_and(|asked| asked.elapsed() < REFRESH) {
        return;
    }
    live.asked = Some(Instant::now());
    let done = live.done.clone();
    let title = format!("Live, map {}", session_map(session.as_deref()));
    let spawned = std::thread::Builder::new().name("live view".into()).spawn(move || {
        let report = TraceReport::build(trace_sink::live_snapshot(), Source::Live, title);
        *done.lock().unwrap_or_else(PoisonError::into_inner) = Some(report);
    });
    live.building = spawned.is_ok();
}

pub(super) fn live_window(mut contexts: EguiContexts, mut live: ResMut<LiveView>) -> Result {
    if !live.open {
        return Ok(());
    }
    let live = &mut *live;
    let mut open = true;
    egui::Window::new("Live").default_size([960.0, 640.0]).open(&mut open).show(contexts.ctx_mut()?, |ui| {
        ui.horizontal(|ui| {
            let running = live.flow == Flow::Running;
            if ui.button(if running { "Pause" } else { "Resume" }).clicked() {
                live.flow = if running { Flow::Paused } else { Flow::Running };
            }
            ui.checkbox(&mut live.freeze_at_hitch, format!("Freeze at a hitch (a frame over {SLOW_MS:.0} ms)"));
            ui.label(match live.flow {
                Flow::Frozen(ms) => format!("Frozen at a {ms:.0} ms frame"),
                Flow::Paused => "Paused".to_owned(),
                Flow::Running => format!("The last {} s, refreshed every {} ms", LIVE_WINDOW.as_secs(), REFRESH.as_millis()),
            });
        });
        match &live.report {
            Some(report) => {
                if viewer::report_view(ui, report, &mut live.viewer) && live.flow == Flow::Running {
                    live.flow = Flow::Paused;
                }
            }
            None => {
                ui.label("Collecting the first frames...");
            }
        }
    });
    live.open &= open;
    Ok(())
}
