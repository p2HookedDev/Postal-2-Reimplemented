use super::*;

const FORWARD: &str = "Up";
const EYE_HEIGHT: Vector = Vector::new(0.0, 0.0, 72.0);
const COUNTS_PER_SECOND: u64 = 600;
const TURN_PER_COUNT: i32 = 8;
const START_YAW: i32 = 55744;
const HUD_OFFSET: Vector = Vector::new(12.0, -30.0, 9.0);
const HUD_TURN: i32 = -3000;

fn facing(counts: i32, turned: i32) -> Rotator {
    Rotator::new(0, (START_YAW + TURN_PER_COUNT * counts + turned) & 0xffff, 0)
}

#[derive(Clone, Copy, Default)]
struct Stand {
    location: Vector,
    counts: i32,
}

impl Stand {
    fn world_view(self) -> (Vector, Rotator) {
        (self.location + EYE_HEIGHT, facing(self.counts, 0))
    }

    fn hud_view(self) -> (Vector, Rotator) {
        (self.location + EYE_HEIGHT + HUD_OFFSET, facing(self.counts, HUD_TURN))
    }
}

fn look((location, rotation): (Vector, Rotator)) -> SceneView {
    SceneView::look_from(location, rotation, Vec3::ZERO)
}

struct Walk<'a> {
    run: &'a str,
    walker: ObjectId,
    taps: Taps,
    sampled: i32,
    answered: Stand,
    returned: Stand,
    path: Vec<[f32; 3]>,
    wraps: usize,
    frames_checked: usize,
    worst_drift: f32,
    most_queued: i32,
    pending_motion: Vec<[f32; 2]>,
}

impl Journey for Walk<'_> {
    fn stage(&mut self, input: &mut PlayerInput, now: Duration) {
        self.taps.stage(input, now);
        input.held.clear();
        input.held.push(FORWARD);
        let counts = (now.as_nanos() as u64 * COUNTS_PER_SECOND / SECOND) as i32;
        input.mouse = [(counts - self.sampled) as f32, 0.0];
        self.pending_motion.push(input.mouse);
        let wrapped = facing(counts, 0).yaw < facing(self.sampled, 0).yaw;
        self.wraps += usize::from(wrapped && now.as_secs_f32() > WARM_UP);
        self.sampled = counts;
    }

    fn show(&mut self, app: &App, [camera, _]: [Entity; 2], moment: Moment) {
        let (run, now, fresh) = (self.run, moment.now, moment.report_cost.is_some());
        if fresh {
            self.returned = self.answered;
        }
        let worker_busy = !fresh && self.answered.counts > self.returned.counts;
        let held = app.world().resource::<OverlayLook>().0.expect("the returned view is held");
        let hud = look(self.returned.hud_view());
        assert_eq!((held.translation, held.rotation), (hud.position, hud.rotation), "{run}: the held look leaves the latest HUD view at {now:?}, worker busy: {worker_busy}");

        let camera = app.world().get::<SceneView>(camera).expect("the camera stays");
        let world = app.world().resource::<Play>().world().expect("the walk plays");
        let (location, _) = world.place(self.walker).expect("the walker is placed");
        let expected = look(Stand { location, counts: self.sampled }.world_view());
        let drift = camera.position.distance(expected.position);
        assert!(drift < ROUNDING, "{run}: the eye leaves the walker by {drift} at {now:?}");
        self.worst_drift = self.worst_drift.max(drift);
        self.path.push([now.as_secs_f32(), moment.delta.as_secs_f32(), camera.position.x]);
        if now.as_secs_f32() <= WARM_UP {
            return;
        }
        assert_eq!(camera.rotation, expected.rotation, "{run}: the camera misses motion sampled by {now:?}");
        assert_ne!(camera.rotation, held.rotation, "{run}: the camera takes the HUD view's heading at {now:?}");
        let lead = self.sampled - self.returned.counts;
        let unpredicted = look(self.returned.world_view()).rotation;
        assert!(lead > 0 && camera.rotation != unpredicted, "{run}: the camera leads the latest world view by {lead} counts at {now:?}");
        self.frames_checked += 1;
        if worker_busy {
            self.most_queued = self.most_queued.max(self.sampled - self.answered.counts);
        }
    }

    fn answer(&mut self, job: &Job, report: &mut VmFrame, now: Duration) {
        self.taps.hear(&job.key_events, now);
        let mut previous = [0.0; 2];
        assert_eq!(job.key_events.len(), 2 * self.pending_motion.len());
        for ([press, release], motion) in job.key_events.as_chunks::<2>().0.iter().zip(self.pending_motion.drain(..)) {
            assert_eq!([press.motion_before, release.motion_before], [previous, [0.0; 2]], "{}: motion around a tap at {now:?}", self.run);
            previous = motion;
        }
        assert_eq!(job.mouse, previous, "{}: motion after the last tap at {now:?}", self.run);
        let before_keys: f32 = job.key_events.iter().map(|event| event.motion_before[0]).sum();
        self.answered.counts += (before_keys + job.mouse[0]) as i32;
        assert_eq!(self.answered.counts, self.sampled, "{}: a job takes all waiting motion once, at {now:?}", self.run);
        assert_eq!(job.held, [FORWARD], "{}: a job carries the held key, at {now:?}", self.run);
        self.answered.location.x += SPEED * report.step;
        let [world, hud] = [self.answered.world_view(), self.answered.hud_view()].map(|(location, rotation)| p2_unreal::PlayerView {
            actor: Some(self.walker),
            location,
            rotation,
            behind: false,
            interpolating: false,
            cutscene: false,
            bob_time: 0.0,
        });
        (report.view, report.hud.view) = (Some(world), Some(hud));
        let walker = ActorSnapshot { rotation: world.rotation, ..ActorSnapshot::kept_at(self.answered.location.into(), None) };
        report.actor_changes.push((self.walker, walker));
    }
}

fn check_walk(walk: &Walk, fps: u64, stall: Stall) {
    let run = walk.run;
    eprintln!("{run}: {} frames checked after the warm-up; most counts queued behind a job {}; worst eye drift {:.4} uu", walk.frames_checked, walk.most_queued, walk.worst_drift);
    check_motion(&walk.path, stall, run);
    assert_eq!(walk.wraps, 1, "{run}: yaw wraps sampled after the warm-up");
    let job_outlasts_a_frame = VM_COST.as_nanos() as u64 * fps > SECOND;
    let queues = job_outlasts_a_frame || stall == Stall::Vm;
    assert_eq!(walk.most_queued > 0, queues, "{run}: {} counts wait behind a job", walk.most_queued);
    let half_a_stall = (STALL.as_nanos() as u64 * COUNTS_PER_SECOND / SECOND / 2) as i32;
    assert!(stall != Stall::Vm || walk.most_queued >= half_a_stall, "{run}: only {} counts wait behind the stalled job", walk.most_queued);
}

#[test]
fn a_walk_shows_each_mouse_turn_in_its_own_frame_and_never_steps_back_at_any_frame_rate_or_stall() {
    for ticks in [Ticks::PerFrame, Ticks::Fixed] {
        for fps in FRAME_RATES {
            for stall in [Stall::None, Stall::Frame, Stall::Vm] {
                let run = format!("walk at {fps} FPS, {ticks:?} ticks, {stall:?} stall");
                let route = Route::new();
                let mut walk = Walk {
                    run: &run,
                    walker: route.mover,
                    taps: Taps::default(),
                    sampled: 0,
                    answered: Stand::default(),
                    returned: Stand::default(),
                    path: Vec::new(),
                    wraps: 0,
                    frames_checked: 0,
                    worst_drift: 0.0,
                    most_queued: 0,
                    pending_motion: Vec::new(),
                };
                play_journey(fps, ticks, stall, &route, &mut walk, &run);
                check_walk(&walk, fps, stall);
            }
        }
    }
}
