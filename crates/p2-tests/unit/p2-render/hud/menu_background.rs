use p2_host::settings::{MODERN_GRAPHICS, MSAA};

use super::*;

const WORLD: u64 = 3;
const CAPTURE: MenuBackground = MenuBackground::Capture { world: WORLD };
const HOLD: MenuBackground = MenuBackground::Hold { world: WORLD };

fn span() -> HoldSpan {
    HoldSpan { world: WORLD, since: Instant::now(), quiet: 0 }
}

#[test]
fn the_background_goes_live_when_the_menu_closes_or_the_world_changes() {
    for state in [CAPTURE, HOLD] {
        assert_eq!(state.follow(Some(WORLD)), state);
        assert_eq!(state.follow(None), MenuBackground::Live);
        assert_eq!(state.follow(Some(WORLD + 1)), MenuBackground::Live);
    }
    for state in [MenuBackground::Live, MenuBackground::Preparing] {
        assert_eq!(state.follow(Some(WORLD)), MenuBackground::Live);
        assert_eq!(state.follow(None), MenuBackground::Live);
    }
}

#[test]
fn a_hold_ends_after_a_quiet_streak_and_late_work_restarts_it() {
    let mut hold = span();
    let now = hold.since;
    for _ in 1..QUIET_FRAMES {
        assert!(hold.lasts(HOLD, now, Work::Done));
    }
    assert!(hold.lasts(HOLD, now, Work::Pending));
    for _ in 1..QUIET_FRAMES {
        assert!(hold.lasts(HOLD, now, Work::Done));
    }
    assert!(!hold.lasts(HOLD, now, Work::Done));
}

#[test]
fn a_hold_ends_at_once_for_another_world_or_a_closed_menu() {
    let now = Instant::now();
    assert!(!span().lasts(MenuBackground::Live, now, Work::Pending));
    assert!(!span().lasts(MenuBackground::Preparing, now, Work::Pending));
    assert!(!span().lasts(MenuBackground::Hold { world: WORLD + 1 }, now, Work::Pending));
    assert!(!span().lasts(MenuBackground::Capture { world: WORLD + 1 }, now, Work::Pending));
}

#[test]
fn rapid_switches_restart_the_quiet_streak_but_not_the_time_limit() {
    let mut hold = span();
    let start = hold.since;
    for _ in 1..QUIET_FRAMES {
        assert!(hold.lasts(HOLD, start, Work::Done));
    }
    assert!(hold.lasts(CAPTURE, start, Work::Done));
    assert!(hold.lasts(HOLD, start, Work::Done));
    let just_before = start + LONGEST_HOLD - Duration::from_millis(1);
    assert!(hold.lasts(CAPTURE, just_before, Work::Pending));
    assert!(!hold.lasts(CAPTURE, start + LONGEST_HOLD, Work::Pending));
    assert!(!hold.lasts(HOLD, start + LONGEST_HOLD, Work::Pending));
}

#[test]
fn classic_multisampling_is_known_while_modern_is_on() {
    for (modern, msaa, expected) in [("True", "4", 4), ("False", "4", 4), ("True", "", 1), ("True", "8", 8), ("True", "3", 1)] {
        let settings = Settings::read(|query| match query {
            MODERN_GRAPHICS => modern.to_owned(),
            MSAA => msaa.to_owned(),
            _ => String::new(),
        });
        assert_eq!(ClassicSamples::extract_resource(&settings).0, expected, "modern {modern}, MSAA {msaa}");
    }
}

const HUD: TextureFormat = TextureFormat::Rgba8UnormSrgb;

const MASK: (Moment, usize, TextureFormat) = (Moment::Quiet, 7, HUD);
const COLOUR: (Moment, usize, TextureFormat) = (Moment::Requested, 8, HUD);

fn started(jobs: &[(Moment, usize, TextureFormat)]) -> OptionalHudWork {
    let mut optional = OptionalHudWork::default();
    for &(moment, id, format) in jobs {
        optional.start(moment, CachedRenderPipelineId::new(id), format);
    }
    optional
}

#[test]
fn a_new_request_cannot_replace_a_tracked_job() {
    let optional = started(&[(Moment::Busy, 1, HUD), MASK, COLOUR, (Moment::Quiet, 4, HUD), (Moment::Requested, 5, HUD)]);
    assert_eq!(optional.harmless(HUD), [Some(7), Some(8)]);
}

#[test]
fn a_capture_ignores_only_the_known_job_and_a_release_ignores_nothing() {
    let optional = started(&[MASK]);
    let compiling = CompilingPipelines::default();
    let left = |waiting: &[usize], ignored| work_left(waiting.iter().copied(), Some(&compiling), ignored);
    let known = optional.harmless(HUD);
    assert_eq!(known, [Some(7), None]);
    for waiting in [&[][..], &[7]] {
        assert!(left(waiting, known) == Work::Done, "{waiting:?}");
    }
    for waiting in [&[8][..], &[7, 8], &[8, 7]] {
        assert!(left(waiting, known) == Work::Pending, "{waiting:?}");
    }
    assert!(left(&[7], [None; 2]) == Work::Pending);
    compiling.set_world_pending(1);
    assert!(left(&[7], known) == Work::Pending);
}

#[test]
fn a_job_counts_as_ordinary_work_in_the_other_mode() {
    let optional = started(&[MASK]);
    assert_eq!(optional.harmless(TextureFormat::Rgba16Float), [None; 2]);
    assert_eq!(optional.harmless(HUD), [Some(7), None]);
}

#[test]
fn a_capture_ignores_both_known_jobs_and_nothing_beside_them() {
    let compiling = CompilingPipelines::default();
    let known = started(&[MASK, COLOUR]).harmless(HUD);
    let left = |waiting: &[usize], ignored| work_left(waiting.iter().copied(), Some(&compiling), ignored);
    for waiting in [&[7][..], &[8], &[8, 7]] {
        assert!(left(waiting, known) == Work::Done, "{waiting:?}");
        assert!(left(waiting, [None; 2]) == Work::Pending, "{waiting:?}");
    }
    assert!(left(&[7, 9, 8], known) == Work::Pending);
    compiling.set_world_pending(1);
    assert!(left(&[7, 8], known) == Work::Pending);
}

#[test]
fn a_capture_ignores_only_the_jobs_of_its_own_format() {
    let old = TextureFormat::Rgba16Float;
    let compiling = CompilingPipelines::default();
    for (jobs, own, other) in [
        ([(Moment::Quiet, 7, old), COLOUR], 8, 7),
        ([MASK, (Moment::Requested, 8, old)], 7, 8),
    ] {
        let known = started(&jobs).harmless(HUD);
        assert!(work_left([own].into_iter(), Some(&compiling), known) == Work::Done, "{jobs:?}");
        assert!(work_left([own, other].into_iter(), Some(&compiling), known) == Work::Pending, "{jobs:?}");
    }
}

#[test]
fn a_job_is_forgotten_when_it_finishes_or_takes_too_long() {
    let now = Instant::now();
    let mut optional = started(&[MASK]);
    optional.follow(now, |id| {
        assert_eq!(id.id(), 7);
        Work::Pending
    });
    assert_eq!(optional.harmless(HUD), [Some(7), None]);
    optional.follow(now, |_| Work::Done);
    assert!(optional.idle());

    let mut stuck = started(&[MASK]);
    stuck.follow(Instant::now() + LONGEST_JOB, |_| Work::Pending);
    assert!(stuck.idle());
}

#[test]
fn each_job_is_forgotten_on_its_own() {
    let now = Instant::now();
    for (finished, left) in [(7, [None, Some(8)]), (8, [Some(7), None])] {
        let mut optional = started(&[MASK, COLOUR]);
        optional.follow(now, |id| if id.id() == finished { Work::Done } else { Work::Pending });
        assert_eq!(optional.harmless(HUD), left);
    }

    let job = |id, since| Some(Job { id: CachedRenderPipelineId::new(id), hud_format: HUD, since });
    let mut optional = OptionalHudWork { speculative: job(7, now), demanded: job(8, now + Duration::from_secs(1)) };
    optional.follow(now + LONGEST_JOB, |_| Work::Pending);
    assert_eq!(optional.harmless(HUD), [None, Some(8)]);
}

#[test]
fn optional_work_starts_only_in_a_shown_live_frame_without_another_job() {
    let compiling = CompilingPipelines::default();
    let idle = OptionalHudWork::default();
    let working = started(&[MASK]);
    let live = |optional| Moment::now(&compiling, MenuBackground::Live, LoadingBackdrop::Live, optional);
    assert_eq!(live(Some(&idle)), Moment::Busy);
    compiling.set_shown(true);
    assert_eq!([live(Some(&idle)), live(None), live(Some(&working))], [Moment::Quiet, Moment::Quiet, Moment::Busy]);
    for background in [CAPTURE, HOLD] {
        assert_eq!(Moment::now(&compiling, background, LoadingBackdrop::Live, None), Moment::Busy);
    }
    for backdrop in [LoadingBackdrop::Black, LoadingBackdrop::Travel] {
        assert_eq!(Moment::now(&compiling, MenuBackground::Live, backdrop, None), Moment::Busy);
    }
}

#[test]
fn a_requested_colour_waits_for_a_shown_live_frame_and_an_earlier_request() {
    let compiling = CompilingPipelines::default();
    let idle = OptionalHudWork::default();
    let speculating = started(&[MASK]);
    let requests = [started(&[COLOUR]), started(&[MASK, COLOUR])];
    let preparing = |backdrop, optional| Moment::now(&compiling, MenuBackground::Preparing, backdrop, optional);
    assert_eq!(preparing(LoadingBackdrop::Live, Some(&idle)), Moment::Busy);
    compiling.set_shown(true);
    assert_eq!(preparing(LoadingBackdrop::Live, Some(&idle)), Moment::Requested);
    assert_eq!(preparing(LoadingBackdrop::Live, Some(&speculating)), Moment::Requested);
    for requested in &requests {
        assert_eq!(preparing(LoadingBackdrop::Live, Some(requested)), Moment::Busy);
    }
    for backdrop in [LoadingBackdrop::Black, LoadingBackdrop::Travel] {
        assert_eq!(preparing(backdrop, Some(&idle)), Moment::Busy);
    }
}

#[test]
fn a_cancelled_request_keeps_later_speculation_waiting_for_both_jobs() {
    let compiling = CompilingPipelines::default();
    compiling.set_shown(true);
    let now = Instant::now();
    let live = |optional: &OptionalHudWork| Moment::now(&compiling, MenuBackground::Live, LoadingBackdrop::Live, Some(optional));
    for order in [[7, 8], [8, 7]] {
        let mut optional = started(&[MASK, COLOUR]);
        for finished in order {
            assert_eq!(live(&optional), Moment::Busy, "{order:?}");
            optional.follow(now, |id| if id.id() == finished { Work::Done } else { Work::Pending });
        }
        assert_eq!(live(&optional), Moment::Quiet, "{order:?}");
    }
}
