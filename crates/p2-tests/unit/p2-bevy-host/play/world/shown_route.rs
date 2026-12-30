use bevy::app::TaskPoolPlugin;
use bevy::math::Mat4;

use super::*;
use crate::animation::{Animated, AnimatedMesh, AnimationPlugin, AnimationSystems};

#[path = "shown_channels.rs"]
mod shown_channels;
#[path = "shown_walk.rs"]
mod shown_walk;

const FRAME_RATES: [u64; 4] = [30, 60, 144, 267];
const SECOND: u64 = 1_000_000_000;
const LENGTH: Duration = Duration::from_secs(4);
const WARM_UP: f32 = 1.0;
const STALL: Duration = Duration::from_millis(80);
const STALL_AT: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(500);
const VM_COST: Duration = Duration::from_millis(6);
const TURN: [f32; 2] = [1.5, 3.0];
const SWITCH_AT: f32 = 2.04;

const SPEED: f32 = 400.0;
const TURN_RATE: f32 = 16384.0;
const EYE: Vector = Vector::new(-40.0, 0.0, 72.0);
const BODY: Vector = Vector::new(30.0, 10.0, 20.0);
const HAT_ON_BONE: Vector = Vector::new(0.0, 0.0, 8.0);
const SLIDE: Vector = Vector::new(100.0, 0.0, 0.0);
const UNIT: Vector = Vector::new(1.0, 1.0, 1.0);

const ROUNDING: f32 = 0.01;
const ARC_CUT: f32 = 0.2;
const RIFLE: &str = "Rifle";
const RIFLE_TIME: f32 = 1000.0;
const KEYS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";

#[derive(Clone, Copy, Debug)]
enum Ticks {
    PerFrame,
    Fixed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stall {
    None,
    Frame,
    Vm,
}

struct Route {
    mover: ObjectId,
    corpse: ObjectId,
    hat: ObjectId,
    hands: ObjectId,
    marker: ObjectId,
    animation: Arc<PlayedAnimation>,
}

impl Route {
    fn new() -> Self {
        let [mover, corpse, hat, hands, marker] = [1, 2, 3, 4, 5].map(ObjectId::from_index);
        let animation = Arc::new(MeshAnimation { version: 0, bones: vec![], sequences: vec![] });
        Self { mover, corpse, hat, hands, marker, animation: Arc::new(PlayedAnimation { path: "Moves.Hand".into(), animation, bone_names: vec![], sequences: HashMap::new() }) }
    }

    fn fill(&self, frame: &mut VmFrame, at: f32, taps_heard: usize) {
        let location = Vector::new(SPEED * at, 0.0, 0.0);
        let turned = TURN_RATE * (at.clamp(TURN[0], TURN[1]) - TURN[0]);
        let rotation = Rotator::new(0, (65000 + turned as i32) & 0xffff, 0);
        frame.view = Some(p2_unreal::PlayerView { actor: None, location: location + rotation.rotate(EYE), rotation, behind: false, interpolating: false, cutscene: false, bob_time: 0.0 });
        let slid = SLIDE * at;
        let mut hat = ActorSnapshot::kept_at([0.0; 3], Some(self.corpse));
        let on_body = hat.attachment.as_mut().unwrap();
        on_body.bone = Arc::from("b0");
        on_body.relative_location = HAT_ON_BONE;
        frame.actor_changes.extend([
            (self.mover, ActorSnapshot { rotation, ..ActorSnapshot::kept_at(location.into(), None) }),
            (self.corpse, ActorSnapshot::kept_at((location + slid).into(), None)),
            (self.hat, hat),
            (self.marker, ActorSnapshot::kept_at([taps_heard as f32, 0.0, 0.0], None)),
        ]);
        frame.ragdolls.insert(self.corpse, vec![Frame { origin: (BODY - slid).into(), ..Frame::IDENTITY }]);
        let (path, time) = if at < SWITCH_AT { ("Pistol", at) } else { (RIFLE, RIFLE_TIME + at) };
        let base = Some(ChannelPose { animation: Arc::clone(&self.animation), sequence: 0, time, looping: false, tween: None });
        let pose = ActorPose { base, blends: vec![], scales: vec![], controls: vec![], directions: vec![], root_pin: None, vertex: None };
        let draw = CanvasDraw {
            root: None,
            children: vec![],
            place: p2_render::lighting::actor_light::ActorPlace { location: Vector::ZERO, rotation: Rotator::ZERO, glow: 0 },
            model: Some(Arc::new(CanvasMesh { path: path.into(), skins: vec![], static_mesh: false, unlit: false })),
            effect: None,
            pre_pivot: Vector::ZERO,
            pose: Some(Box::new(pose)),
            ragdoll: None,
        };
        frame.hud.draws = Arc::new(FxHashMap::from_iter([((self.hands, 0), draw)]));
    }
}

#[derive(Clone, Copy)]
struct Moment {
    now: Duration,
    delta: Duration,
    report_cost: Option<Duration>,
}

trait Journey {
    fn stage(&mut self, input: &mut PlayerInput, now: Duration);
    fn show(&mut self, app: &App, entities: [Entity; 2], moment: Moment);
    fn answer(&mut self, job: &Job, report: &mut VmFrame, now: Duration);
}

struct Sample {
    now: f32,
    delta: f32,
    mover: f32,
    newest: f32,
    camera: f32,
    yaw: i32,
    camera_drift: f32,
    body_drift: f32,
    rifle: bool,
    weapon_time: f32,
}

fn host(ticks: Ticks, worker: Worker, route: &Route) -> (App, [Entity; 2]) {
    let mut world = PlayWorld::with_actors([]);
    world.worker = Some(worker);
    world.presented = true;
    let mut play = Play { fixed: matches!(ticks, Ticks::Fixed).then(SimulationClock::default), ..Play::default() };
    play.set(Some(world));
    let mut app = App::new();
    app.add_plugins((TaskPoolPlugin::default(), AnimationPlugin))
        .init_resource::<Time>()
        .init_resource::<FrameTimes>()
        .init_resource::<MoversSeen>()
        .init_resource::<ShadowOnly>()
        .init_resource::<sound::SoundSources>()
        .init_resource::<OverlayLook>()
        .init_resource::<Assets<Mesh>>()
        .insert_resource(PlayerInput { playing: true, ..PlayerInput::default() })
        .insert_resource(play)
        .add_systems(Update, (gather_input, hand_off, look_ahead).chain().before(AnimationSystems::Pose));
    let mut body = AnimatedMesh::two_bones();
    body.actor = Some(route.corpse);
    app.world_mut().resource_mut::<Animated>().0.push(body);
    let hat = FollowBone {
        actor: route.hat,
        base: route.corpse,
        bone: 0,
        tag: Mat4::IDENTITY,
        body: Mat4::IDENTITY,
        base_follow: FollowActor { actor: route.corpse, scale: UNIT, pre_pivot: Vector::ZERO, skeletal: Some((UNIT, Vector::ZERO, Rotator::ZERO)) },
        relative_location: HAT_ON_BONE,
        relative_rotation: Rotator::ZERO,
        scale: UNIT,
        pre_pivot: Vector::ZERO,
        mesh_scale: UNIT,
        origin: Vector::ZERO,
        rot_origin: Rotator::ZERO,
    };
    let camera = app.world_mut().spawn(SceneView::default()).id();
    let hat = app.world_mut().spawn((hat, Transform::default(), Visibility::default())).id();
    (app, [camera, hat])
}

fn sample(app: &App, route: &Route, [camera, hat]: [Entity; 2], moment: Moment) -> Sample {
    let world = app.world().resource::<Play>().world().expect("the route plays");
    let (location, heading) = world.place(route.mover).expect("the mover is placed");
    let camera = app.world().get::<SceneView>(camera).expect("the camera stays");
    let eye = SceneView::look_from(location + heading.rotate(EYE), heading, Vec3::ZERO);
    assert_eq!(camera.rotation, eye.rotation, "the camera and the mover turn together");
    let hat = app.world().get::<Transform>(hat).expect("the hat stays").translation;
    let draw = world.canvas_draw((route.hands, 0)).expect("the weapon is drawn");
    let channel = draw.pose.as_ref().and_then(|pose| pose.base.as_ref()).expect("the weapon is posed");
    Sample {
        now: moment.now.as_secs_f32(),
        delta: moment.delta.as_secs_f32(),
        mover: location.x,
        newest: world.tick_place(route.mover).expect("the mover is placed").0.x,
        camera: camera.position.x,
        yaw: heading.yaw,
        camera_drift: camera.position.distance(eye.position),
        body_drift: hat.distance(Vec3::from(to_bevy(location + BODY + HAT_ON_BONE))),
        rifle: draw.model.as_ref().expect("the weapon has a mesh").path == RIFLE,
        weapon_time: world.shown.canvas_time((route.hands, 0), 0, channel),
    }
}

struct Away {
    sent_at: Duration,
    sent_frame: u64,
    cost: Duration,
    sim: Box<Simulation>,
    report: VmFrame,
}

#[derive(Default)]
struct Taps {
    sampled: Vec<Duration>,
    submitted: Vec<Duration>,
    returned: Vec<Duration>,
    seen: Vec<Duration>,
    reports: Vec<usize>,
}

fn key(tap: usize) -> &'static str {
    let at = tap % KEYS.len();
    &KEYS[at..=at]
}

fn reach(stage: &mut Vec<Duration>, taps: usize, now: Duration) {
    assert!(taps >= stage.len(), "a tap is taken back at {now:?}");
    stage.resize(taps, now);
}

impl Taps {
    fn stage(&mut self, input: &mut PlayerInput, now: Duration) {
        let key = key(self.sampled.len());
        input.key_events.extend([(key, true), (key, false)]);
        self.sampled.push(now);
    }

    fn hear(&mut self, events: &[QueuedKey], now: Duration) -> usize {
        let heard: Vec<_> = events.iter().map(|event| (event.key, event.change)).collect();
        let waiting: Vec<_> = (self.submitted.len()..self.sampled.len()).flat_map(|tap| [(key(tap), KeyChange::Press), (key(tap), KeyChange::Release)]).collect();
        assert_eq!(heard, waiting, "a job takes every waiting key event once and in order, at {now:?}");
        let taps = self.submitted.len() + heard.iter().filter(|(_, change)| *change == KeyChange::Press).count();
        reach(&mut self.submitted, taps, now);
        self.reports.push(taps);
        taps
    }

    fn show(&mut self, world: &PlayWorld, marker: ObjectId, now: Duration) {
        let [(newest, _), (drawn, _)] = [world.tick_place(marker), world.place(marker)].map(|place| place.expect("the marker is placed"));
        if world.fresh_tick() {
            assert_eq!(newest.x, self.submitted.len() as f32, "the report carries all submitted taps at {now:?}");
        }
        assert!(drawn.x <= newest.x + ROUNDING, "the marker leads the latest report at {now:?}");
        let shown = self.reports.partition_point(|&taps| (taps as f32) < drawn.x - ROUNDING);
        reach(&mut self.returned, newest.x as usize, now);
        reach(&mut self.seen, self.reports[shown], now);
    }
}

struct Ride<'a> {
    route: &'a Route,
    simulated: f32,
    samples: Vec<Sample>,
    taps: Taps,
}

impl Journey for Ride<'_> {
    fn stage(&mut self, input: &mut PlayerInput, now: Duration) {
        self.taps.stage(input, now);
    }

    fn show(&mut self, app: &App, entities: [Entity; 2], moment: Moment) {
        let (now, fresh) = (moment.now, moment.report_cost.is_some());
        let shown = sample(app, self.route, entities, moment);
        assert!(!fresh || shown.newest == SPEED * self.simulated, "the report that arrived is the one shown, at {now:?}");
        self.samples.push(shown);
        self.taps.show(app.world().resource::<Play>().world().expect("the route plays"), self.route.marker, now);
        assert!(!fresh || self.taps.returned.len() == self.taps.submitted.len(), "a report answers every tap its job took, at {now:?}");
    }

    fn answer(&mut self, job: &Job, report: &mut VmFrame, now: Duration) {
        self.simulated += report.step;
        let taps_heard = self.taps.hear(&job.key_events, now);
        self.route.fill(report, self.simulated, taps_heard);
    }
}

fn play_journey(fps: u64, ticks: Ticks, stall: Stall, route: &Route, journey: &mut impl Journey, run: &str) -> Duration {
    let (jobs, inbox) = std::sync::mpsc::channel();
    let (outbox, done) = std::sync::mpsc::channel();
    let (mut app, entities) = host(ticks, Worker { jobs, done: Mutex::new(done) }, route);
    let (mut now, mut stalled) = (Duration::ZERO, false);
    let mut running: Option<Away> = None;
    let mut moments: Vec<Moment> = Vec::new();
    let since_start = |frame: u64| Duration::from_nanos(frame * SECOND / fps);
    let frames_away = (VM_COST.as_nanos() as u64 * fps).div_ceil(SECOND);
    for frame in 0.. {
        if now >= LENGTH {
            break;
        }
        let stall_frame = stall == Stall::Frame && !stalled && now >= STALL_AT;
        stalled |= stall_frame;
        let delta = if stall_frame { STALL } else { since_start(frame + 1) - since_start(frame) };
        now += delta;
        let report_cost = running.take_if(|away| away.sent_at + away.cost <= now).map(|away| {
            assert!(stall != Stall::None || frame - away.sent_frame == frames_away, "a {VM_COST:?} job stays away {frames_away} frames at {fps} FPS");
            outbox.send((away.sim, away.report)).expect("the world waits for its report");
            away.cost
        });
        app.world_mut().resource_mut::<Time>().advance_by(delta);
        journey.stage(&mut app.world_mut().resource_mut::<PlayerInput>(), now);
        app.world_mut().run_schedule(Update);
        let fresh = app.world().resource::<Play>().world().is_some_and(PlayWorld::fresh_tick);
        assert_eq!(fresh, report_cost.is_some(), "a report is shown in the frame it arrives and no other, at {now:?}");
        if fresh || !moments.is_empty() {
            let moment = Moment { now, delta, report_cost };
            journey.show(&app, entities, moment);
            moments.push(moment);
        }
        if let Ok((sim, mut job)) = inbox.try_recv() {
            let stall_job = stall == Stall::Vm && !stalled && now >= STALL_AT;
            stalled |= stall_job;
            let mut report = std::mem::take(&mut job.frame).recycle(job.batch.step * job.batch.count as f32);
            report.steps = job.batch.count;
            journey.answer(&job, &mut report, now);
            running = Some(Away { sent_at: now, sent_frame: frame, cost: if stall_job { STALL } else { VM_COST }, sim, report });
        }
    }
    check_coverage(&moments, stall, run)
}

fn check_taps(taps: &Taps, stall: Stall, run: &str) -> Duration {
    let first = taps.sampled.partition_point(|at| at.as_secs_f32() <= WARM_UP);
    let last = taps.sampled.partition_point(|&at| at < LENGTH - SETTLE);
    assert!(first < last && taps.seen.len() >= last, "{run}: {} of {last} taps are seen", taps.seen.len());
    assert!((first..last).all(|tap| taps.returned[tap] <= taps.seen[tap]), "{run}: a tap is seen before its report returns");
    let [submit, back, seen] = [&taps.submitted, &taps.returned, &taps.seen].map(|stage| {
        let waits: Vec<Duration> = (first..last).map(|tap| stage[tap] - taps.sampled[tap]).collect();
        let worst = waits.iter().max().copied().unwrap_or_default();
        (waits.iter().sum::<Duration>() / waits.len() as u32, worst)
    });
    let most = taps.reports.iter().zip(std::iter::once(&0).chain(&taps.reports)).map(|(end, start)| end - start).max().unwrap_or_default();
    assert_eq!(back.1 >= STALL, stall != Stall::None, "{run}: the slowest report comes back {:?} after its tap", back.1);
    assert!(stall != Stall::Vm || submit.1 >= STALL / 2, "{run}: no tap waits behind the stalled job, the longest wait is {:?}", submit.1);
    eprintln!(
        "{run}: {} taps, wait mean/worst from sampling to submit {:.1?}/{:.1?}, to return {:.1?}/{:.1?}, to first shown {:.1?}/{:.1?}; most taps in one job {most}",
        last - first, submit.0, submit.1, back.0, back.1, seen.0, seen.1,
    );
    seen.1
}

fn delay(sample: &Sample) -> f32 {
    sample.now - sample.mover / SPEED
}

fn check_coverage(moments: &[Moment], stall: Stall, run: &str) -> Duration {
    let (first, last) = (moments[0].now, moments[moments.len() - 1].now);
    assert!(first.as_secs_f32() < WARM_UP && last >= LENGTH, "{run}: sampled only {first:?}..{last:?}");
    let frame_stalls = moments.iter().filter(|moment| moment.delta >= STALL).count();
    let vm_stalls = moments.iter().filter(|moment| moment.report_cost == Some(STALL)).count();
    let expected = (usize::from(stall == Stall::Frame), usize::from(stall == Stall::Vm));
    assert_eq!((frame_stalls, vm_stalls), expected, "{run}: stalled frames and stalled reports shown");
    let reports: Vec<Duration> = moments.iter().filter(|moment| moment.report_cost.is_some()).map(|moment| moment.now).collect();
    let longest_gap = reports.windows(2).map(|pair| pair[1] - pair[0]).max().unwrap_or_default();
    assert!(stall != Stall::Vm || longest_gap >= STALL, "{run}: reports are never more than {longest_gap:?} apart");
    longest_gap
}

fn settling() -> std::ops::Range<f32> {
    STALL_AT.as_secs_f32()..(STALL_AT + SETTLE).as_secs_f32()
}

struct Motion {
    longest_hold: f32,
    furthest: f32,
    pace: [f32; 2],
}

fn check_motion(path: &[[f32; 3]], stall: Stall, run: &str) -> Motion {
    let (mut held, mut longest_hold, mut furthest) = (0.0f32, 0.0f32, 0.0f32);
    let mut pace = [f32::MAX, 0.0];
    for pair in path.windows(2) {
        let [[.., before], [at, delta, after]] = *pair else { unreachable!() };
        let moved = after - before;
        assert!(moved >= -ROUNDING, "{run}: the motion steps back {moved} at {at}");
        if at <= WARM_UP {
            continue;
        }
        held = if moved <= ROUNDING { held + delta } else { 0.0 };
        longest_hold = longest_hold.max(held);
        furthest = furthest.max(moved);
        let of_real = moved / (SPEED * delta);
        pace = [pace[0].min(of_real), pace[1].max(of_real)];
        if stall == Stall::None || !settling().contains(&at) {
            assert!((0.8..1.25).contains(&of_real), "{run}: {of_real} of real speed at {at}");
        }
    }
    let stalled = STALL.as_secs_f32();
    assert!(longest_hold <= stalled && furthest <= SPEED * (stalled + 1.0 / 60.0), "{run}: held {longest_hold} s, then moved {furthest}");
    Motion { longest_hold, furthest, pace }
}

fn check(samples: &[Sample], stall: Stall, longest_gap: Duration, run: &str) -> f32 {
    let path: Vec<_> = samples.iter().map(|sample| [sample.now, sample.delta, sample.mover]).collect();
    let Motion { longest_hold, furthest, pace } = check_motion(&path, stall, run);
    for pair in samples.windows(2) {
        let [before, after] = pair else { unreachable!() };
        let at = after.now;
        assert!(after.camera - before.camera >= -ROUNDING, "{run}: the camera steps back at {at}");
        assert!(shortest_turn(before.yaw, after.yaw) >= 0, "{run}: the turn steps back at {at}");
        assert!(after.rifle || !before.rifle, "{run}: the old weapon returns at {at}");
        assert!(before.rifle != after.rifle || after.weapon_time >= before.weapon_time, "{run}: the weapon's animation steps back at {at}");
    }

    let worst = |of: fn(&Sample) -> f32| samples.iter().map(of).fold(0.0, f32::max);
    let (camera_drift, body_drift) = (worst(|sample| sample.camera_drift), worst(|sample| sample.body_drift));
    assert!(camera_drift < ARC_CUT, "{run}: the camera leaves its seat by {camera_drift}");
    assert!(body_drift < ROUNDING, "{run}: the hat on the ragdoll leaves the mover by {body_drift}");

    let switch = samples.iter().position(|sample| sample.rifle).expect("the route switches weapons");
    let (pistol, rifle) = samples.split_at(switch);
    assert!(pistol.iter().all(|sample| sample.weapon_time < RIFLE_TIME), "{run}: the pistol takes the rifle's time");
    assert!(rifle.iter().all(|sample| sample.weapon_time >= RIFLE_TIME + SWITCH_AT), "{run}: the rifle blends from the pistol");
    let first = &rifle[0];
    assert!(settling().contains(&first.now), "{run}: the switch shows at {}, away from the stall", first.now);
    let moves = rifle.iter().find(|sample| sample.weapon_time > first.weapon_time).expect("the rifle animates");

    let steady: Vec<f32> = samples.iter().filter(|sample| sample.now > WARM_UP).map(delay).collect();
    let recovered: Vec<f32> = samples.iter().filter(|sample| sample.now > LENGTH.as_secs_f32() - 0.5).map(delay).collect();
    let mean = |delays: &[f32]| delays.iter().sum::<f32>() / delays.len() as f32;
    let recovered = mean(&recovered);
    eprintln!(
        "{run}: presentation delay ms mean {:.1} worst {:.1} end {:.1}; longest report gap {:.1} ms; longest hold {:.1} ms; pace {:.2}..{:.2}; furthest frame {furthest:.2} uu; drift uu camera {camera_drift:.4} hat {body_drift:.4}; rifle {:.1} ms ahead of the mover, first pose held {:.1} ms",
        mean(&steady) * 1e3,
        steady.iter().copied().fold(0.0, f32::max) * 1e3,
        recovered * 1e3,
        longest_gap.as_secs_f32() * 1e3,
        longest_hold * 1e3,
        pace[0],
        pace[1],
        (first.newest - first.mover) / SPEED * 1e3,
        (moves.now - first.now) * 1e3,
    );
    recovered
}

#[test]
fn a_ride_stays_aligned_and_never_steps_back_at_any_frame_rate_or_stall() {
    for ticks in [Ticks::PerFrame, Ticks::Fixed] {
        for fps in FRAME_RATES {
            let [(unstalled, slowest_tap), stalled @ ..] = [Stall::None, Stall::Frame, Stall::Vm].map(|stall| {
                let run = format!("{fps} FPS, {ticks:?} ticks, {stall:?} stall");
                let route = Route::new();
                let mut ride = Ride { route: &route, simulated: 0.0, samples: Vec::new(), taps: Taps::default() };
                let longest_gap = play_journey(fps, ticks, stall, &route, &mut ride, &run);
                (check(&ride.samples, stall, longest_gap, &run), check_taps(&ride.taps, stall, &run))
            });
            for (end, tap) in stalled {
                assert!((end - unstalled).abs() < 1.0 / 60.0, "{fps} FPS, {ticks:?} ticks: a stall leaves the delay at {end} s against {unstalled} s");
                assert!(tap > slowest_tap, "{fps} FPS, {ticks:?} ticks: the slowest tap shows after {tap:?} with a stall, {slowest_tap:?} without");
            }
        }
    }
}
