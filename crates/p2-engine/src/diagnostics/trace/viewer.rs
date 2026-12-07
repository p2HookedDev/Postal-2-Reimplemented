use bevy::ecs::error::Result;
use bevy::ecs::prelude::{Res, ResMut};
use bevy_egui::{EguiContexts, egui};

use super::report::{Section, TraceReport};
use super::{LONGEST, TRACE_KEY, Tracer, session_map};
use crate::map::Session;

const BARS_HEIGHT: f32 = 90.0;
const SMOOTH_MS: f32 = 1000.0 / 60.0;
pub(super) const SLOW_MS: f32 = 2.0 * SMOOTH_MS;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Frame,
    Section(Section),
}

pub(super) struct ViewerState {
    shown: Shown,
    frame: usize,
    filter: String,
    cached: Option<(Shown, usize, String, Vec<String>)>,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self { shown: Shown::Section(Section::Summary), frame: 0, filter: String::new(), cached: None }
    }
}

impl ViewerState {
    pub(super) fn show_frame(&mut self, frame: usize) {
        (self.frame, self.shown) = (frame, Shown::Frame);
    }

    pub(super) fn forget_lines(&mut self) {
        self.cached = None;
    }

    fn lines(&mut self, report: &TraceReport) -> &[String] {
        let key = (self.shown, self.frame, self.filter.to_lowercase());
        if self.cached.as_ref().is_none_or(|(shown, frame, filter, _)| (*shown, *frame, filter) != (key.0, key.1, &key.2)) {
            let all = match key.0 {
                Shown::Frame => report.frame_detail(key.1),
                Shown::Section(section) => report.lines(section).to_vec(),
            };
            let kept = if key.2.is_empty() { all } else { all.into_iter().filter(|line| line.to_lowercase().contains(&key.2)).collect() };
            self.cached = Some((key.0, key.1, key.2, kept));
        }
        self.cached.as_ref().map_or(&[], |(.., lines)| lines)
    }
}

fn bar_color(ms: f32) -> egui::Color32 {
    match ms {
        ms if ms <= SMOOTH_MS => egui::Color32::from_rgb(90, 190, 110),
        ms if ms <= SLOW_MS => egui::Color32::from_rgb(220, 190, 70),
        _ => egui::Color32::from_rgb(220, 80, 70),
    }
}

/// One bar a frame, or the slowest of several frames when they outnumber the pixels; a click picks the frame.
fn frame_bars(ui: &mut egui::Ui, frame_ms: &[f32], picked: &mut Option<usize>, current: usize) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), BARS_HEIGHT), egui::Sense::click());
    if frame_ms.is_empty() {
        return;
    }
    let painter = ui.painter_at(rect);
    let tallest = frame_ms.iter().copied().fold(SLOW_MS, f32::max);
    let per = frame_ms.len().div_ceil(rect.width().max(1.0) as usize).max(1);
    let width = rect.width() / frame_ms.len().div_ceil(per) as f32;
    let slowest_in = |column: usize| (column * per..((column + 1) * per).min(frame_ms.len())).max_by(|&a, &b| frame_ms[a].total_cmp(&frame_ms[b]));
    for column in 0..frame_ms.len().div_ceil(per) {
        let Some(frame) = slowest_in(column) else { continue };
        let height = frame_ms[frame] / tallest * rect.height();
        let left = rect.left() + column as f32 * width;
        let bar = egui::Rect::from_min_max(egui::pos2(left, rect.bottom() - height), egui::pos2(left + (width - 1.0).max(1.0), rect.bottom()));
        let color = if current / per == column { egui::Color32::WHITE } else { bar_color(frame_ms[frame]) };
        painter.rect_filled(bar, 0.0, color);
    }
    let smooth = rect.bottom() - SMOOTH_MS / tallest * rect.height();
    painter.hline(rect.x_range(), smooth, egui::Stroke::new(1.0, egui::Color32::GRAY));
    if let Some(at) = response.interact_pointer_pos() {
        *picked = slowest_in(((at.x - rect.left()) / width).max(0.0) as usize);
    }
}

/// True when a frame was picked.
pub(super) fn report_view(ui: &mut egui::Ui, report: &TraceReport, viewer: &mut ViewerState) -> bool {
    let mut picked = None;
    frame_bars(ui, &report.frame_ms, &mut picked, viewer.frame);
    if let Some(frame) = picked {
        viewer.show_frame(frame);
    }
    ui.horizontal_wrapped(|ui| {
        let frame_ms = report.frame_ms.get(viewer.frame).copied().unwrap_or_default();
        ui.selectable_value(&mut viewer.shown, Shown::Frame, format!("Frame {} ({frame_ms:.2} ms)", viewer.frame));
        for section in Section::ALL {
            ui.selectable_value(&mut viewer.shown, Shown::Section(section), section.title());
        }
    });
    ui.horizontal(|ui| {
        ui.label("Filter:");
        ui.text_edit_singleline(&mut viewer.filter);
        if ui.button("Previous frame").clicked() {
            picked = Some(viewer.frame.saturating_sub(1));
        }
        if ui.button("Next frame").clicked() {
            picked = Some((viewer.frame + 1).min(report.frame_ms.len().saturating_sub(1)));
        }
    });
    if let Some(frame) = picked {
        viewer.show_frame(frame);
    }
    ui.separator();
    let lines = viewer.lines(report);
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::both().auto_shrink([false, false]).show_rows(ui, row, lines.len(), |ui, rows| {
        for line in &lines[rows] {
            ui.monospace(line.as_str());
        }
    });
    picked.is_some()
}

pub(super) fn trace_window(mut contexts: EguiContexts, mut tracer: ResMut<Tracer>, session: Option<Res<Session>>) -> Result {
    if !tracer.open {
        return Ok(());
    }
    let tracer = &mut *tracer;
    let mut open = true;
    let mut toggle = false;
    let status = match tracer.started {
        Some(started) => format!("Recording: {:.0} s of {} s ({TRACE_KEY:?} stops it)", started.elapsed().as_secs_f32(), LONGEST.as_secs()),
        None => tracer.status.clone(),
    };
    let (report, button) = (tracer.report.clone(), tracer.button_text());
    let viewer = &mut tracer.viewer;
    egui::Window::new("Trace").default_size([960.0, 640.0]).open(&mut open).show(contexts.ctx_mut()?, |ui| {
        ui.horizontal(|ui| {
            toggle = ui.button(button).clicked();
            ui.label(status);
        });
        match report {
            Some(report) => {
                report_view(ui, &report, viewer);
            }
            None => {
                ui.label(format!("No trace yet: press Record trace or {TRACE_KEY:?}, play the moment, then stop it the same way."));
            }
        }
    });
    if toggle {
        tracer.toggle(&session_map(session.as_deref()));
    }
    tracer.open &= open;
    Ok(())
}
