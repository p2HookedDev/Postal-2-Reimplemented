use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use bevy::app::{App, AppExit, First, Last, Plugin, PostUpdate, Update};
use bevy::camera::Camera;
use bevy::camera::visibility::{InheritedVisibility, NoCpuCulling, ViewVisibility};
use bevy::core_pipeline::core_3d::{AlphaMask3d, Opaque3d, Transparent3d};
use bevy::core_pipeline::prepass::{AlphaMask3dPrepass, Opaque3dPrepass};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
#[cfg(any(feature = "gpu-timers", debug_assertions))]
use bevy::diagnostic::DiagnosticsStore;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::schedule::common_conditions::resource_exists;
use bevy::mesh::Mesh3d;
use bevy::pbr::Shadow;
#[cfg(any(feature = "gpu-timers", debug_assertions))]
use bevy::render::diagnostic::RenderDiagnosticsPlugin;
use bevy::render::render_phase::{BinnedPhaseItem, ViewBinnedRenderPhases, ViewSortedRenderPhases};
use bevy::render::renderer::{RenderGraph, RenderGraphSystems, RenderInstance};
use bevy::render::view::ExtractedView;
use bevy::window::Window;
use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
use bevy::ecs::error::Result;
use bevy::ecs::prelude::{Has, Local, MessageReader, Query, Res, ResMut, Resource, With, Without};
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::log::BoxedLayer;
use bevy::log::tracing::field::{Field, Visit};
use bevy::log::tracing::{Event, Level, Subscriber};
use bevy::log::tracing_subscriber::Layer;
use bevy::log::tracing_subscriber::layer::Context;
use bevy::time::{Real, Time};
use bevy::transform::components::Transform;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use rustc_hash::FxHashMap;

use p2_host::settings::{MODERN_RELIEF, MODERN_SPECULAR, ModernLevel, Settings};
use crate::map::{Particles, Session};
use p2_host::frame_times::{FrameTimes, VmProfile};
use p2_render::lighting::lamps::PoolCounts;
use p2_render::world::components::{FollowActor, FollowBone, StaticActor};
use p2_render::world::view::SceneView;
use crate::play::Play;

mod dump;
mod spot_check;
mod system_spans;
mod stage_timing;
mod trace;

use dump::Dump;
use p2_render::post::debug_view::DebugView;
use system_spans::{SpanTiming, SystemSpans, WGPU};
use stage_timing::a_second_passed;
pub use spot_check::{spot_check_asked, spot_check_window};
use spot_check::SpotCheck;
pub use stage_timing::{FrameWindow, StageTimingPlugin, log_frame_times};

const MAX_LINES: usize = 500;
const NEAR: f32 = 1500.0;
const NEAREST: usize = 10;
const RECENT: usize = 20;

#[derive(Default)]
struct Lines {
    lines: Vec<(String, u32)>,
    index: FxHashMap<String, usize>,
    dropped: u32,
    pending: Vec<String>,
}

#[derive(Resource, Clone, Default)]
pub struct DiagnosticsLog {
    lines: Arc<Mutex<Lines>>,
}

impl DiagnosticsLog {
    fn record(&self, level: Level, target: &str, message: &str) {
        let line = file_line(level, target, message);
        if let Ok(mut log) = self.lines.lock() {
            log.pending.push(line);
        }
    }

    fn take_pending(&self) -> String {
        let mut text = String::new();
        let mut log = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        for line in log.pending.drain(..) {
            let _ = writeln!(text, "{line}");
        }
        text
    }

    fn flush(&self) {
        append_text(&self.take_pending());
    }

    fn push(&self, line: String) {
        let Ok(mut guard) = self.lines.lock() else { return };
        let log = &mut *guard;
        match log.index.get(&line) {
            Some(&at) => {
                if let Some(entry) = log.lines.get_mut(at) {
                    entry.1 += 1;
                }
            }
            None if log.lines.len() < MAX_LINES => {
                log.index.insert(line.clone(), log.lines.len());
                log.lines.push((line, 1));
            }
            None => log.dropped += 1,
        }
    }
}

fn file_line(level: Level, target: &str, message: &str) -> String {
    let message = message.trim_start().replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "");
    format!("{:.3}\t{level}\t{target}\t{message}", STARTED.get_or_init(Instant::now).elapsed().as_secs_f64())
}

fn file_path() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("diagnostics.txt")))
}

static RUNNING: OnceLock<DiagnosticsLog> = OnceLock::new();

static STARTED: OnceLock<Instant> = OnceLock::new();

static BUILD: OnceLock<String> = OnceLock::new();

fn build_name() -> &'static str {
    BUILD.get().map_or("unknown build", String::as_str)
}

pub fn append_now(target: &str, message: &str) {
    append_text(&format!("{}\n", file_line(Level::ERROR, target, message)));
}

fn append_text(text: &str) {
    let Some(path) = file_path() else { return };
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut file| std::io::Write::write_all(&mut file, text.as_bytes()));
}

pub fn start_diagnostics(build: &str) {
    STARTED.get_or_init(Instant::now);
    BUILD.get_or_init(|| build.to_owned());
    if let Some(path) = file_path() {
        let _ = std::fs::rename(&path, path.with_file_name("diagnostics-previous.txt"));
    }
    let started = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    append_text(&format!("{}\n", file_line(Level::INFO, "diagnostics", &format!("{build}, started {started}"))));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(log) = RUNNING.get() {
            log.flush();
        }
        append_now("panic", &format!("{info}\nbacktrace:\n{}", std::backtrace::Backtrace::force_capture()));
        previous(info);
    }));
}

fn shown((line, count): &(String, u32)) -> String {
    if *count > 1 { format!("{line} (x{count})") } else { line.clone() }
}

pub const OVERLAY_KEY: KeyCode = KeyCode::F10;

pub fn log_plugin() -> bevy::log::LogPlugin {
    let log = bevy::log::LogPlugin { custom_layer: capture_layer, fmt_layer: console_layer, ..Default::default() };
    #[cfg(feature = "profile")]
    let log = bevy::log::LogPlugin { filter: format!("{}wgpu_core=info", bevy::log::DEFAULT_FILTER), ..log };
    log
}

pub struct P2DiagnosticsPlugins;

impl bevy::app::PluginGroup for P2DiagnosticsPlugins {
    fn build(self) -> bevy::app::PluginGroupBuilder {
        bevy::app::PluginGroupBuilder::start::<Self>().add(DiagnosticsPlugin).add(StageTimingPlugin).add(trace::TracePlugin).add(p2_render::asset_churn::AssetChurnPlugin)
    }
}

pub fn capture_layer(app: &mut App) -> Option<BoxedLayer> {
    let log = DiagnosticsLog::default();
    let spans = SystemSpans::default();
    app.insert_resource(log.clone());
    app.insert_resource(spans.clone());
    let _ = RUNNING.set(log.clone());
    Some(Box::new(Capture(log).and_then(SpanTiming(spans))))
}

pub fn console_layer(_: &mut App) -> Option<bevy::log::BoxedFmtLayer> {
    use bevy::log::tracing_subscriber::{filter::LevelFilter, fmt};
    Some(Box::new(fmt::Layer::default().with_writer(std::io::stderr).with_filter(LevelFilter::WARN)))
}

struct Capture(DiagnosticsLog);

impl<S: Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let target = fields.target.as_deref().unwrap_or(meta.target());
        self.0.record(*meta.level(), target, &fields.text);
        // Bevy quits on a render error after this frame's flush has passed, and a quit must not lose its reason.
        if *meta.level() == Level::ERROR {
            self.0.flush();
        }
        if *meta.level() <= Level::WARN {
            self.0.push(format!("{} {target}:{}", meta.level(), fields.text));
        }
    }
}

#[derive(Default)]
struct Fields {
    text: String,
    target: Option<String>,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "log.target" {
            self.target = Some(value.to_owned());
        } else {
            self.record_debug(field, &value);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = match field.name() {
            "message" => write!(self.text, " {value:?}"),
            name if name.starts_with("log.") => Ok(()),
            name => write!(self.text, " {name}={value:?}"),
        };
    }
}

pub struct DiagnosticsPlugin;

impl Plugin for DiagnosticsPlugin {
    fn build(&self, app: &mut App) {
        if let Some(check) = SpotCheck::from_args(std::env::args()) {
            app.insert_resource(check);
        }
        app.init_resource::<DiagnosticsLog>()
            .init_resource::<OverlayPanel>()
            .init_resource::<Dump>()
            .add_systems(Update, (log_state, write_file, dump::advance_dump, spot_check::run_spot_check.run_if(resource_exists::<SpotCheck>)))
            .add_systems(Last, flush_on_exit)
            .add_systems(EguiPrimaryContextPass, overlay);
    }
}

#[derive(Resource, Default)]
struct OverlayPanel {
    open: bool,
    summary: String,
}

fn log_state(session: Option<Res<Session>>, play: Res<Play>, mut last: Local<(Option<StateKind>, String)>) {
    let Some(session) = session else { return };
    let map = session.map().unwrap_or("none");
    let kind = state_kind(&session, &play);
    if last.0 != Some(kind) || last.1 != map {
        let state = if kind == StateKind::Loading { format!("{kind} (leaving map {map})") } else { format!("{kind}, map {map}") };
        bevy::log::info!(target: "diagnostics", "state {state}");
        *last = (Some(kind), map.to_owned());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StateKind {
    Loading,
    NotPlaying,
    Menu,
    Playing,
}

impl std::fmt::Display for StateKind {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::Loading => "loading",
            Self::NotPlaying => "not playing",
            Self::Menu => "menu",
            Self::Playing => "playing",
        })
    }
}

fn state_kind(session: &Session, play: &Play) -> StateKind {
    if session.loading().is_some() {
        return StateKind::Loading;
    }
    match play.world() {
        None => StateKind::NotPlaying,
        Some(world) if world.shows_mouse() => StateKind::Menu,
        Some(_) => StateKind::Playing,
    }
}

fn flush_on_exit(mut exits: MessageReader<AppExit>, log: Res<DiagnosticsLog>) {
    if exits.read().next().is_some() {
        log.flush();
    }
}

fn write_file(
    time: Res<Time<Real>>,
    log: Res<DiagnosticsLog>,
    particles: Option<Res<Particles>>,
    pool: Option<Res<PoolCounts>>,
    mut overlay: ResMut<OverlayPanel>,
    mut since: Local<Option<(f32, u32)>>,
    mut file: Local<Option<std::fs::File>>,
) {
    let first = since.is_none();
    let (seconds, frames) = since.get_or_insert((0.0, 0));
    *frames += 1;
    if !a_second_passed(seconds, time.delta_secs()) && !first {
        return;
    }
    let ms = *seconds * 1000.0 / *frames as f32;
    (*seconds, *frames) = (0.0, 0);
    let (actors, live) = particles.map_or((0, 0), |particles| particles.particle_counts());
    overlay.summary = format!("frame {ms:.1} ms ({:.0} fps) | particle actors {actors}, live particles {live}", 1000.0 / ms.max(0.001));
    if let Some(tally) = pool.map(|pool| pool.take()).filter(|tally| tally.lists > 0 || tally.overlays > 0) {
        let line = format!(
            "lamp pages in the last second: {} request lists; most in one: asked {} (and {} blend-band pages) of {} marked, with floor and wait pages {}, new {}, left waiting {}; drawn {}, redrawn {}, evicted {}; resident {} of {} slots; pinned owners {} of {}; mover overlays up to {} of {}; screen run words up to {}, inline tiles up to {}; lamp screen pixels walked {} listed lamps, {} lighting them, {} shadow lookups (the frame with the most); readback up to {} ms",
            tally.lists,
            tally.asked,
            tally.band,
            tally.marked,
            tally.wanted,
            tally.fresh,
            tally.waiting,
            tally.drawn,
            tally.redrawn,
            tally.evicted,
            tally.resident,
            tally.slots,
            tally.pinned,
            tally.owners,
            tally.overlays,
            tally.overlay_room,
            tally.run_words,
            tally.inline_tiles,
            tally.walked[0],
            tally.walked[1],
            tally.walked[2],
            tally.oldest.as_millis()
        ) + &tally.top.iter().filter(|&&(_, pages, _)| pages > 0).map(|&(lamp, pages, radius)| format!("; lamp {lamp} (radius {radius:.0}) {pages} pages")).collect::<String>();
        let _ = write!(overlay.summary, "\n{line}");
    }
    log.record(Level::INFO, "diagnostics", &format!("summary frame_ms={ms:.1} particle_actors={actors} live_particles={live}"));
    let text = log.take_pending();
    let Some(path) = file_path() else { return };
    if file.is_none() {
        match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            Ok(opened) => *file = Some(opened),
            Err(error) => bevy::log::warn_once!("opening {}: {error}", path.display()),
        }
    }
    if let Some(file) = file.as_mut()
        && let Err(error) = std::io::Write::write_all(file, text.as_bytes())
    {
        bevy::log::warn_once!("writing {}: {error}", path.display());
    }
}

fn overlay(
    mut contexts: EguiContexts,
    keys: Res<ButtonInput<KeyCode>>,
    mut overlay: ResMut<OverlayPanel>,
    (log, particles): (Res<DiagnosticsLog>, Option<Res<Particles>>),
    (play, mut times): (Res<Play>, ResMut<FrameTimes>),
    cameras: Query<&Transform, With<SceneView>>,
    (mut dump, debug_view, mut tracer, session, live): (ResMut<Dump>, Option<ResMut<DebugView>>, Option<ResMut<trace::Tracer>>, Option<Res<Session>>, Option<ResMut<trace::LiveView>>),
) -> Result {
    if keys.just_pressed(OVERLAY_KEY) && dump.run.is_none() {
        overlay.open = !overlay.open;
    }
    dump.requested |= keys.just_pressed(KeyCode::F11);
    if !overlay.open {
        return Ok(());
    }
    let near = match (particles, play.world(), cameras.iter().next()) {
        (Some(particles), Some(world), Some(camera)) => particles.particles_in_view(world, camera, NEAR, NEAREST),
        _ => Vec::new(),
    };
    let recent: Vec<String> = log.lines.lock().map(|log| log.lines.iter().skip(log.lines.len().saturating_sub(RECENT)).map(shown).collect()).unwrap_or_default();
    let flag = |on: bool, name: &'static str| if on { name } else { "" };
    let mut profile = times.vm_profile;
    let mut chosen = debug_view.as_deref().copied();
    let mut dump_asked = false;
    egui::Window::new("Diagnostics (F10)").default_pos([8.0, 40.0]).default_width(600.0).show(contexts.ctx_mut()?, |ui| {
        ui.label(overlay.summary.as_str());
        ui.horizontal(|ui| {
            ui.label("VM profile in the log (costs VM time):");
            ui.radio_value(&mut profile, VmProfile::Off, "off");
            ui.radio_value(&mut profile, VmProfile::TickByClass, "tick by class");
            ui.radio_value(&mut profile, VmProfile::Work, "work and functions");
        });
        ui.horizontal(|ui| {
            if let Some(chosen) = chosen.as_mut() {
                egui::ComboBox::from_label("Debug view (needs modern graphics)").selected_text(chosen.name()).show_ui(ui, |ui| {
                    for view in DebugView::ALL {
                        ui.selectable_value(chosen, view, view.name());
                    }
                });
            }
            dump_asked = ui.button("Dump").on_hover_text("A screenshot of every debug view and a report, in a dumps folder beside the game; F11 starts it in play").clicked();
            if let Some(tracer) = tracer.as_deref_mut() {
                if ui.button(tracer.button_text()).on_hover_text(format!("Every frame's timings, script calls and draws, up to 30 s, in a traces folder beside the game; {:?} starts and stops it in play", trace::TRACE_KEY)).clicked() {
                    tracer.toggle(&trace::session_map(session.as_deref()));
                }
                ui.toggle_value(&mut tracer.open, "Trace window");
            }
            if let Some(mut live) = live {
                ui.toggle_value(&mut live.open, "Live window").on_hover_text("What runs now: the last 5 s of frames, refreshed 4 times a second, frozen at a hitch");
            }
        });
        ui.separator();
        ui.label(format!("Particle emitter actors within {NEAR} units, nearest the view direction first:"));
        egui::ScrollArea::vertical().id_salt("near").max_height(320.0).show(ui, |ui| {
            for report in &near {
                let slot = report.overlay.map(|slot| format!(", overlay {slot}")).unwrap_or_default();
                ui.monospace(format!(
                    "{} at {:.0}{}{}{}{slot}",
                    report.name,
                    report.distance,
                    flag(report.hidden, ", hidden"),
                    flag(report.unseen, ", not drawn"),
                    flag(report.zone_culled, ", zone-culled")
                ));
                for emitter in &report.emitters {
                    ui.monospace(format!("    {emitter}"));
                }
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().id_salt("log").max_height(240.0).show(ui, |ui| {
            for line in &recent {
                ui.monospace(line.as_str());
            }
        });
    });
    if times.vm_profile != profile {
        times.vm_profile = profile;
    }
    if let (Some(mut view), Some(chosen)) = (debug_view, chosen) {
        view.set_if_neq(chosen);
    }
    dump.requested |= dump_asked;
    Ok(())
}
