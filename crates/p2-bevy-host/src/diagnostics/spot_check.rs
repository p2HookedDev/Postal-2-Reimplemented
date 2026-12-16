use std::path::PathBuf;

use bevy::app::AppExit;
use bevy::ecs::prelude::{MessageWriter, Res, ResMut, Resource};
use bevy::time::{Real, Time};
use p2_math::{RETAIL_UNITS_PER_TURN, Vector};
use p2_render::gpu::compiling::CompilingPipelines;
use p2_render::lighting::lamps::LampSolo;
use p2_unreal::{Value, WindowRequest, classes};

use super::dump::Dump;
use super::{StateKind, state_kind};
use crate::map::Session;
use crate::play::Play;

const SPOT_CHECK_ARG: &str = "-spotcheck=";
const SPOT_CHECK_SIZE_ARG: &str = "-spotchecksize=";
const SPOT_CHECK_SIZE: [u32; 2] = [1920, 1080];
const SETTLE_SECONDS: f32 = 5.0;
/// A changed shader rebuilds every material pipeline, and a mesh whose pipeline is not ready is not drawn.
const MOST_COMPILE_WAIT_SECONDS: f32 = 60.0;
const MEASURE_SECONDS: f32 = 10.0;
const TURN_SECONDS: f32 = 6.0;
const RESULTS_FILE: &str = "spot_check.txt";
const SET_LOCATION: &str = "SetLocation";

/// Replays camera spots (unreal location and forward, one spot a line) for timings standing still, an F10 dump and
/// timings through one turn in place at each, then quits.
#[derive(Resource)]
pub(super) struct SpotCheck {
    spots: Vec<Spot>,
    next: usize,
    phase: Phase,
    lines: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Spot {
    location: Vector,
    forward: Vector,
    alone: Option<i32>,
}

enum Phase {
    Loading,
    Settling(f32, f32),
    Measuring { left: f32, frames: Vec<f32> },
    Dumping,
    /// One full turn in place: a moving view asks for new shadow pages, which a still one never does.
    Turning { left: f32, frames: Vec<f32> },
    Done,
}

pub fn spot_check_window(mut args: impl Iterator<Item = String>) -> WindowRequest {
    let size = args.find_map(|arg| {
        let (width, height) = arg.strip_prefix(SPOT_CHECK_SIZE_ARG)?.split_once('x')?;
        Some([width.parse().ok()?, height.parse().ok()?])
    });
    WindowRequest { size: Some(size.unwrap_or(SPOT_CHECK_SIZE)), fullscreen: false, borderless: false }
}

pub fn spot_check_asked() -> bool {
    std::env::args().any(|arg| arg.starts_with(SPOT_CHECK_ARG))
}

impl SpotCheck {
    pub(super) fn from_args(mut args: impl Iterator<Item = String>) -> Option<Self> {
        let path = args.find_map(|arg| arg.strip_prefix(SPOT_CHECK_ARG).map(PathBuf::from))?;
        let text = std::fs::read_to_string(&path).inspect_err(|error| bevy::log::warn!("spot check {}: {error}", path.display())).ok()?;
        Some(Self { spots: text.lines().filter_map(parse_spot).collect(), next: 0, phase: Phase::Loading, lines: Vec::new() })
    }
}

fn parse_spot(line: &str) -> Option<Spot> {
    let numbers: Vec<f32> = line.split_whitespace().map(str::parse).collect::<Result<_, _>>().ok()?;
    let (place, alone) = match numbers.split_at_checked(6)? {
        (place, []) => (place, None),
        (place, &[light]) => (place, Some(light as i32)),
        _ => return None,
    };
    let &[x, y, z, fx, fy, fz] = place else { return None };
    Some(Spot { location: Vector::new(x, y, z), forward: Vector::new(fx, fy, fz), alone })
}

pub(super) fn run_spot_check(
    mut check: ResMut<SpotCheck>,
    mut dump: ResMut<Dump>,
    (mut play, mut solo): (ResMut<Play>, ResMut<LampSolo>),
    session: Option<Res<Session>>,
    time: Res<Time<Real>>,
    mut exit: MessageWriter<AppExit>,
    compiling: Option<Res<CompilingPipelines>>,
) {
    let delta = time.delta_secs();
    let check = &mut *check;
    match &mut check.phase {
        Phase::Loading => {
            if session.is_some_and(|session| state_kind(&session, &play) == StateKind::Playing) {
                check.phase = next_spot(check, (&mut play, &mut solo), &mut exit);
            }
        }
        Phase::Settling(left, waited) => {
            *left -= delta;
            let building = compiling.is_some_and(|compiling| compiling.count() > 0);
            if *left <= 0.0 && building {
                *waited += delta;
            }
            if *left <= 0.0 && (!building || *waited > MOST_COMPILE_WAIT_SECONDS) {
                bevy::log::info!(target: "diagnostics", "spot check: measuring spot {}", check.next);
                check.phase = Phase::Measuring { left: MEASURE_SECONDS, frames: Vec::new() };
            }
        }
        Phase::Measuring { left, frames } => {
            frames.push(delta * 1000.0);
            *left -= delta;
            if *left <= 0.0 {
                let line = format!("spot {}: {}", check.next, frame_stats(frames));
                bevy::log::info!(target: "diagnostics", "spot check: {line}");
                check.lines.push(line);
                dump.requested = true;
                check.phase = Phase::Dumping;
            }
        }
        Phase::Dumping => {
            if !dump.requested && dump.run.is_none() {
                bevy::log::info!(target: "diagnostics", "spot check: turning at spot {}", check.next);
                check.phase = Phase::Turning { left: TURN_SECONDS, frames: Vec::new() };
            }
        }
        Phase::Turning { left, frames } => {
            frames.push(delta * 1000.0);
            *left -= delta;
            if let Some(&spot) = check.spots.get(check.next.wrapping_sub(1)) {
                turn_player(&mut play, spot, 1.0 - (*left / TURN_SECONDS).max(0.0));
            }
            if *left <= 0.0 {
                let line = format!("spot {} turning: {}", check.next, frame_stats(frames));
                bevy::log::info!(target: "diagnostics", "spot check: {line}");
                check.lines.push(line);
                check.phase = next_spot(check, (&mut play, &mut solo), &mut exit);
            }
        }
        Phase::Done => {}
    }
}

fn next_spot(check: &mut SpotCheck, (play, solo): (&mut Play, &mut LampSolo), exit: &mut MessageWriter<AppExit>) -> Phase {
    let Some(&spot) = check.spots.get(check.next) else {
        finish(&check.lines);
        exit.write(AppExit::Success);
        return Phase::Done;
    };
    check.next += 1;
    solo.0 = spot.alone;
    if !place_player(play, spot) {
        bevy::log::warn!("spot check: could not place the player at spot {}", check.next);
    }
    Phase::Settling(SETTLE_SECONDS, 0.0)
}

/// The spot is the eye, so the pawn goes one eye height below it.
fn place_player(play: &mut Play, spot: Spot) -> bool {
    let placed = play.world_mut().and_then(|world| {
        world.with_vm(|vm| {
            let player = vm.player()?;
            vm.store.set(player, classes::Actor::Rotation, Value::Rotator(spot.forward.rotation()));
            let pawn = vm.store.read_or(player, classes::Controller::Pawn, None)?;
            let eye = vm.store.read_or(pawn, classes::Pawn::BaseEyeHeight, 0.0);
            vm.call_native(SET_LOCATION, Some(pawn), &mut [Value::Vector(spot.location - Vector::new(0.0, 0.0, eye))]).ok()
        })
    });
    matches!(placed, Some(Some(Some(Value::Bool(true)))))
}

fn turn_player(play: &mut Play, spot: Spot, turned: f32) {
    let mut rotation = spot.forward.rotation();
    rotation.yaw += (turned * RETAIL_UNITS_PER_TURN) as i32;
    play.world_mut().and_then(|world| world.with_vm(|vm| vm.player().map(|player| vm.store.set(player, classes::Actor::Rotation, Value::Rotator(rotation)))));
}

fn frame_stats(frames: &mut [f32]) -> String {
    frames.sort_by(f32::total_cmp);
    let at = |share: f32| frames.get(((frames.len() as f32 * share) as usize).min(frames.len().saturating_sub(1))).copied().unwrap_or_default();
    let mean = frames.iter().sum::<f32>() / frames.len().max(1) as f32;
    let median = at(0.5);
    let spikes = frames.iter().filter(|&&ms| ms > 2.0 * median).count();
    format!(
        "frames {}, mean {mean:.2} ms, p50 {median:.2}, p95 {:.2}, p99 {:.2}, max {:.2}, over twice the median {spikes}",
        frames.len(),
        at(0.95),
        at(0.99),
        at(1.0)
    )
}

fn finish(lines: &[String]) {
    let Some(folder) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(std::path::Path::to_path_buf)) else { return };
    let path = folder.join(RESULTS_FILE);
    if let Err(error) = std::fs::write(&path, lines.join("\n") + "\n") {
        bevy::log::warn!("spot check {}: {error}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spot_lines_need_six_numbers() {
        assert_eq!(parse_spot("1 2 3 0 1 0"), Some(Spot { location: Vector::new(1.0, 2.0, 3.0), forward: Vector::new(0.0, 1.0, 0.0), alone: None }));
        assert_eq!(parse_spot("1 2 3 0 1 0 76").map(|spot| spot.alone), Some(Some(76)));
        assert_eq!(parse_spot("1 2 3 0 1 0 76 9"), None);
        assert_eq!(parse_spot("1 2 3"), None);
        assert_eq!(parse_spot("a 2 3 0 1 0"), None);
    }

    #[test]
    fn the_window_is_1080p_unless_a_size_is_given() {
        let size = |args: &[&str]| spot_check_window(args.iter().map(|arg| (*arg).to_owned())).size;
        assert_eq!(size(&["game", "-spotcheck=spots.txt"]), Some([1920, 1080]));
        assert_eq!(size(&["game", "-spotchecksize=2560x1440"]), Some([2560, 1440]));
        assert_eq!(size(&["game", "-spotchecksize=wide"]), Some([1920, 1080]));
    }

    #[test]
    fn frame_stats_count_spikes_over_twice_the_median() {
        let mut frames = [5.0, 5.0, 5.0, 6.0, 20.0];
        assert_eq!(frame_stats(&mut frames), "frames 5, mean 8.20 ms, p50 5.00, p95 20.00, p99 20.00, max 20.00, over twice the median 1");
    }
}
