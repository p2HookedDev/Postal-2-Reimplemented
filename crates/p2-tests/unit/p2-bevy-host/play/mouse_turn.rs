use super::*;

const MOUSE_FRAME: Duration = Duration::from_millis(8);
const FRAMES_PER_REPORT: usize = 2;
const COUNTS_PER_FRAME: i32 = 10;
const TURN_PER_COUNT: i32 = 20;
const OWNER_KEY: &str = "Tab";
const YAW_ROUNDING: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum MouseOwner {
    Game,
    TabGrid,
    PauseMenu,
    PauseKey,
}

impl MouseOwner {
    const MENUS: [Self; 2] = [Self::TabGrid, Self::PauseMenu];
    const TAKERS: [Self; 3] = [Self::TabGrid, Self::PauseMenu, Self::PauseKey];

    fn pointer(self) -> Pointer {
        match self {
            Self::Game | Self::PauseKey => Pointer::Captured,
            Self::TabGrid => Pointer::Drawn,
            Self::PauseMenu => Pointer::System,
        }
    }
}

struct MouseTurn {
    world: World,
    jobs: Receiver<(Box<Simulation>, Job)>,
    done: Sender<(Box<Simulation>, VmFrame)>,
    away: Option<(Box<Simulation>, Job)>,
    frames: usize,
    taker: MouseOwner,
    owner: MouseOwner,
    yaw: i32,
    script_turn: i32,
    view_at: fn(i32) -> p2_unreal::PlayerView,
    view: p2_unreal::PlayerView,
    counts_sent: i32,
    counts_waiting: i32,
}

impl MouseTurn {
    fn learned(taker: MouseOwner) -> Self {
        let (jobs, inbox) = std::sync::mpsc::channel();
        let (outbox, done) = std::sync::mpsc::channel();
        let mut world = look_world();
        world.init_resource::<Time>();
        world.init_resource::<FrameTimes>();
        world.init_resource::<MoversSeen>();
        world.init_resource::<ShadowOnly>();
        world.init_resource::<sound::SoundSources>();
        let mut play = world.resource_mut::<Play>();
        let shown = play.world_mut().expect("a world plays");
        shown.worker = Some(Worker { jobs, done: Mutex::new(done) });
        shown.presented = true;
        let yaw = 65000;
        let mut mouse = Self {
            world,
            jobs: inbox,
            done: outbox,
            away: None,
            frames: 0,
            taker,
            owner: MouseOwner::Game,
            yaw,
            script_turn: 0,
            view_at: first_person_at,
            view: first_person_at(yaw),
            counts_sent: 0,
            counts_waiting: 0,
        };
        mouse.pass(4 * STEP_FRAMES);
        mouse.check_look_ahead();
        mouse
    }

    fn take(&mut self) {
        self.frame(Some(OWNER_KEY));
        self.pass(4 * FRAMES_PER_REPORT - 1);
        assert_eq!(self.owner, self.taker);
    }

    fn pass(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(None);
        }
    }

    fn frame(&mut self, key: Option<&'static str>) -> Transform {
        use bevy::ecs::system::RunSystemOnce;
        let due = self.frames.is_multiple_of(FRAMES_PER_REPORT);
        if let Some((sim, mut job)) = self.away.take_if(|_| due) {
            let mut report = std::mem::take(&mut job.frame).recycle(job.batch.step);
            self.answer(&job, &mut report);
            self.done.send((sim, report)).expect("the world waits for its report");
        }
        self.frames += 1;
        self.world.resource_mut::<Time>().advance_by(MOUSE_FRAME);
        let mut input = self.world.resource_mut::<PlayerInput>();
        input.mouse = [COUNTS_PER_FRAME as f32, 0.0];
        input.key_events.extend(key.into_iter().flat_map(|key| [(key, true), (key, false)]));
        self.world.run_system_once(gather_input).expect("the input is gathered");
        self.world.run_system_once(hand_off).expect("the job is handed off");
        self.world.run_system_once(look_ahead).expect("the camera is placed");
        self.counts_waiting += COUNTS_PER_FRAME;
        if let Ok(job) = self.jobs.try_recv() {
            self.counts_sent = std::mem::take(&mut self.counts_waiting);
            self.away = Some(job);
        }
        if self.frames > FRAMES_PER_REPORT {
            assert_eq!(self.world.resource::<OverlayLook>().0, Some(camera_at(self.view)), "the overlay keeps the game's newest view");
        }
        let camera = *self.world.query::<&SceneView>().single(&self.world).expect("one camera");
        Transform::from_translation(camera.position).with_rotation(camera.rotation)
    }

    fn answer(&mut self, job: &Job, report: &mut VmFrame) {
        for event in &job.key_events {
            self.turn(event.motion_before[0]);
            if event.change == KeyChange::Press {
                self.owner = if self.owner == MouseOwner::Game { self.taker } else { MouseOwner::Game };
            }
        }
        self.turn(job.mouse[0]);
        self.yaw += self.script_turn;
        self.view = (self.view_at)(self.yaw);
        report.view = Some(self.view);
        report.hud.pointer = self.owner.pointer();
        report.paused = matches!(self.owner, MouseOwner::PauseMenu | MouseOwner::PauseKey);
    }

    fn turn(&mut self, counts: f32) {
        if self.owner == MouseOwner::Game {
            self.yaw += counts as i32 * TURN_PER_COUNT;
        }
    }

    fn check_look_ahead(&mut self) {
        for _ in 0..4 * FRAMES_PER_REPORT {
            let camera = self.frame(None);
            let ahead = camera_at(first_person_at(self.yaw + (self.counts_sent + self.counts_waiting) * TURN_PER_COUNT));
            let off = turned(ahead, camera);
            assert!(off.abs() < YAW_ROUNDING, "{:?}: frame {} is {off} units off the turn sampled so far", self.taker, self.frames);
        }
    }

    fn check_taken(mut self) {
        let mut shown = self.frame(Some(OWNER_KEY));
        for _ in 0..4 * FRAMES_PER_REPORT {
            let camera = self.frame(None);
            if self.owner == self.taker {
                let [past_report, moved] = [camera_at(self.view), shown].map(|from| turned(from, camera));
                assert!(past_report > -YAW_ROUNDING, "{:?}: frame {} shows {past_report} units, behind the turn the game reported", self.taker, self.frames);
                assert!(moved < YAW_ROUNDING, "{:?}: frame {} turns {moved} units with counts the game does not take", self.taker, self.frames);
            }
            shown = camera;
        }
        assert_eq!(shown, camera_at(self.view), "{:?}: the camera rests on the reported view", self.taker);
    }

    fn check_script_turn(mut self) {
        self.take();
        self.script_turn = TURN_PER_TICK;
        let mut shown = camera_at(self.view);
        for _ in 0..4 * LOOK_SAMPLES * FRAMES_PER_REPORT {
            let camera = self.frame(None);
            let [past_report, moved] = [camera_at(self.view), shown].map(|from| turned(from, camera));
            assert!(past_report < YAW_ROUNDING, "{:?}: frame {} is {past_report} units past the script's turn", self.taker, self.frames);
            assert!(moved > -YAW_ROUNDING, "{:?}: frame {} steps back {moved} units in the script's turn", self.taker, self.frames);
            shown = camera;
        }
        self.script_turn = 0;
        self.pass(4 * FRAMES_PER_REPORT);
        assert_eq!(self.frame(None), camera_at(self.view), "{:?}: the camera rests where the script left it", self.taker);
    }
}

fn turned(from: Transform, to: Transform) -> f32 {
    let [from, to] = [from, to].map(|camera| camera.rotation * Vec3::NEG_Z);
    -from.cross(to).y.atan2(from.dot(to)) * 32768.0 / std::f32::consts::PI
}

#[test]
fn a_menu_that_takes_the_mouse_never_turns_the_camera_back_past_the_reported_view() {
    for taker in MouseOwner::MENUS {
        MouseTurn::learned(taker).check_taken();
    }
}

#[test]
fn a_reported_pause_stops_the_look_ahead_while_the_mouse_stays_captured() {
    MouseTurn::learned(MouseOwner::PauseKey).check_taken();
}

#[test]
fn a_closed_menu_or_pause_leaves_the_learned_look_ahead_as_it_was() {
    for taker in MouseOwner::TAKERS {
        let mut mouse = MouseTurn::learned(taker);
        mouse.take();
        mouse.pass(2 * LOOK_SAMPLES * FRAMES_PER_REPORT);
        mouse.frame(Some(OWNER_KEY));
        for _ in 0..2 * FRAMES_PER_REPORT {
            if mouse.owner == MouseOwner::Game {
                break;
            }
            mouse.frame(None);
        }
        assert_eq!(mouse.owner, MouseOwner::Game);
        mouse.pass(FRAMES_PER_REPORT - 1);
        mouse.check_look_ahead();
    }
}

#[test]
fn a_script_can_cut_and_orbit_the_camera_while_the_mouse_is_taken() {
    for taker in MouseOwner::TAKERS {
        let mut mouse = MouseTurn::learned(taker);
        mouse.take();
        (mouse.view_at, mouse.script_turn) = (behind_at, TURN_PER_TICK);
        let cut = mouse.frame(None);
        assert_eq!(cut, camera_at(mouse.view), "{taker:?}: the cut shows the script's view at once");
        for _ in 0..4 * LOOK_SAMPLES * FRAMES_PER_REPORT {
            let off = off_centre(mouse.frame(None));
            assert!(off < 0.25, "{taker:?}: the target is {off} units off centre");
        }
    }
}

#[test]
fn a_script_turns_the_first_person_view_behind_a_menu() {
    for taker in MouseOwner::MENUS {
        MouseTurn::learned(taker).check_script_turn();
    }
}

#[test]
fn a_script_turn_during_a_pause_is_not_taken_for_the_mouse() {
    MouseTurn::learned(MouseOwner::PauseKey).check_script_turn();
}
